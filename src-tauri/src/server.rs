//! Control of the local llama-server (http://127.0.0.1:8080): model catalog, start and stop through
//! the model's `.bat` file, status polling, log tailing with live stats, and the idle stop.
//!
//! Everything reports through the [`Emit`] callback. [`ServerControl::spawn_tasks`] and every
//! `async` method need a running tokio runtime.
use crate::model::{DetectedEndpoint, DetectedEnvironment, DetectedFolder, LogStats, ModelInfo, ProviderProfile, ServerEvent, ServerStatus, now_ms};
use anyhow::{Context, Result, anyhow, bail};
use regex::{Captures, Regex};
use serde_json::Value;
use std::collections::HashSet;
use std::ffi::{OsStr, c_void};
use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom};
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

const LLAMA_EXE: &str = "llama-server.exe";

const POLL_IDLE: Duration = Duration::from_secs(2);
const POLL_STOPPED: Duration = Duration::from_secs(5);
const POLL_HIDDEN_STOPPED: Duration = Duration::from_secs(15);
const POLL_HIDDEN_READY: Duration = Duration::from_secs(5);
const POLL_BUSY: Duration = Duration::from_millis(500);
const LOG_INTERVAL: Duration = Duration::from_millis(500);
const LOG_IDLE_INTERVAL: Duration = Duration::from_secs(3);
const LOG_HIDDEN_IDLE_INTERVAL: Duration = Duration::from_secs(10);
const IDLE_CHECK_INTERVAL: Duration = Duration::from_secs(15);
const READY_POLL: Duration = Duration::from_millis(500);
const HTTP_TIMEOUT: Duration = Duration::from_millis(1500);
const STOP_TIMEOUT: Duration = Duration::from_secs(30);
const STOP_POLL: Duration = Duration::from_millis(250);
const IDLE_WARNING: Duration = Duration::from_secs(5 * 60);
/// Most log bytes read or sent at once; a longer backlog is cut to its newest part.
const MAX_LOG_CHUNK: u64 = 200_000;

const FULL_ID: &str = "full";
const LITE_ID: &str = "4gb";
const ADMIN_MESSAGE: &str =
    "The server was started as administrator; stop it from an admin terminal";

#[derive(Clone, Debug)]
pub struct ServerConfig {
    pub base_url: String,
    pub api_key: String,
    pub llama_server_path: String,
    pub llama_extra_args: String,
    pub log_path: PathBuf,
    pub stop_on_quit: bool,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            base_url: "http://127.0.0.1:8080".into(),
            api_key: String::new(),
            llama_server_path: String::new(),
            llama_extra_args: "-ngl 99 -c 32768 --jinja".into(),
            log_path: PathBuf::new(),
            stop_on_quit: true,
        }
    }
}

/// Normalizes an OpenAI-compatible base URL so appending `/v1/...` never doubles `/v1`.
pub fn normalize_base_url(url: &str) -> String {
    let trimmed = url.trim().trim_end_matches('/');
    trimmed.strip_suffix("/v1").unwrap_or(trimmed).to_owned()
}

/// Builds an OpenAI-compatible API URL (`/models` or `/chat/completions`), handling providers
/// like Google Gemini whose OpenAI endpoint already ends in `/v1beta/openai`.
pub fn endpoint_url(base_url: &str, path: &str) -> String {
    let trimmed = base_url.trim().trim_end_matches('/');
    if trimmed.ends_with("/v1beta/openai") {
        format!("{trimmed}{path}")
    } else {
        let root = trimmed.strip_suffix("/v1").unwrap_or(trimmed);
        format!("{root}/v1{path}")
    }
}

/// Receives every status change and log chunk. It is called outside the internal locks, but
/// status events are delivered one at a time and in order, so it must not call the mutating
/// methods of [`ServerControl`].
pub type Emit = Arc<dyn Fn(ServerEvent) + Send + Sync>;

pub struct ServerControl {
    cfg: Mutex<ServerConfig>,
    emit: Emit,
    catalog: Mutex<Vec<ModelInfo>>,
    http: reqwest::Client,
    job: Option<JobObject>,
    app_hidden: AtomicBool,
    state: Mutex<State>,
    tail: Mutex<LogTail>,
    /// Held while a status event is built and delivered, so events never overtake each other.
    emit_order: Mutex<()>,
    /// One poll at a time, so an older observation never overwrites a newer one.
    poll_gate: tokio::sync::Mutex<()>,
    /// One start or stop at a time.
    op_gate: tokio::sync::Mutex<()>,
}

impl ServerControl {
    pub fn new(cfg: ServerConfig, catalog: Vec<ModelInfo>, emit: Emit) -> Arc<Self> {
        let http = reqwest::Client::builder()
            .timeout(HTTP_TIMEOUT)
            .no_proxy()
            .build()
            .expect("HTTP client");
        let log_path = cfg.log_path.clone();
        Arc::new(ServerControl {
            tail: Mutex::new(LogTail::new(log_path)),
            cfg: Mutex::new(cfg),
            emit,
            catalog: Mutex::new(catalog),
            http,
            job: JobObject::new(),
            app_hidden: AtomicBool::new(false),
            state: Mutex::new(State::new()),
            emit_order: Mutex::new(()),
            poll_gate: tokio::sync::Mutex::new(()),
            op_gate: tokio::sync::Mutex::new(()),
        })
    }

    /// Updates runtime configuration (backend mode, base URL, API key, paths) without restart.
    pub fn configure(&self, cfg: ServerConfig) {
        let log_changed = {
            let mut slot = lock(&self.cfg);
            let changed = slot.log_path != cfg.log_path;
            *slot = cfg.clone();
            changed
        };
        if log_changed {
            *lock(&self.tail) = LogTail::new(cfg.log_path);
        }
    }

    pub fn set_catalog(&self, models: Vec<ModelInfo>) {
        *lock(&self.catalog) = models;
    }

    /// Tells the background loops whether the UI is hidden in the tray so idle polling backs off.
    pub fn set_app_hidden(&self, hidden: bool) {
        self.app_hidden.store(hidden, Ordering::Relaxed);
    }

    /// Starts the background loops: status polling, log tailing and the idle stop. They end when
    /// the last `Arc<ServerControl>` is dropped.
    pub fn spawn_tasks(self: &Arc<Self>) {
        self.spawn_loop(|this| async move {
            this.refresh().await;
            this.poll_interval()
        });
        self.spawn_loop(|this| async move {
            if this.process_present() || lock(&this.state).log_reset {
                this.tail_log();
                LOG_INTERVAL
            } else if this.app_hidden.load(Ordering::Relaxed) {
                LOG_HIDDEN_IDLE_INTERVAL
            } else {
                LOG_IDLE_INTERVAL
            }
        });
        self.spawn_loop(|this| async move {
            this.stop_if_idle().await;
            IDLE_CHECK_INTERVAL
        });
    }

    fn spawn_loop<F, Fut>(self: &Arc<Self>, tick: F)
    where
        F: Fn(Arc<Self>) -> Fut + Send + 'static,
        Fut: Future<Output = Duration> + Send + 'static,
    {
        let weak = Arc::downgrade(self);
        tokio::spawn(async move {
            while let Some(this) = weak.upgrade() {
                let pause = tick(this).await;
                tokio::time::sleep(pause).await;
            }
        });
    }

    pub fn local_catalog(&self) -> Vec<ModelInfo> {
        lock(&self.catalog)
            .iter()
            .cloned()
            .map(|mut m| {
                if m.provider_id.is_empty() {
                    m.provider_id = "local".into();
                }
                m
            })
            .collect()
    }

    pub fn catalog(&self) -> Vec<ModelInfo> {
        self.local_catalog()
    }

    /// Fetches `/v1/models` from a saved external provider profile.
    pub async fn fetch_provider_models(&self, profile: &ProviderProfile) -> Result<Vec<ModelInfo>> {
        let base = normalize_base_url(&profile.base_url);
        if base.is_empty() {
            bail!("Enter a provider URL first.");
        }
        let url = endpoint_url(&profile.base_url, "/models");
        let mut req = self.http.get(&url).timeout(Duration::from_secs(8));
        let key = profile.api_key.trim();
        if crate::providers::is_anthropic(&profile.kind, &profile.base_url) {
            req = req.header("anthropic-version", "2023-06-01");
            if !key.is_empty() {
                req = req.header("x-api-key", key);
            }
        } else if !key.is_empty() {
            req = req.bearer_auth(key);
        }
        let resp = req
            .send()
            .await
            .with_context(|| format!("Could not reach {url}"))?;
        if !resp.status().is_success() {
            let code = resp.status();
            let text = resp.text().await.unwrap_or_default();
            let msg = serde_json::from_str::<Value>(&text)
                .ok()
                .and_then(|v| v.pointer("/error/message").and_then(Value::as_str).map(str::to_string))
                .unwrap_or_else(|| format!("HTTP {code}"));
            bail!("{url} returned {msg}");
        }
        let json: Value = resp.json().await.context("Invalid /v1/models JSON")?;
        let mut models = parse_remote_models_for(&profile.id, &profile.name, &json, &base);
        models.sort_by(|a, b| a.id.cmp(&b.id));
        Ok(models)
    }

    /// Fetches `/v1/models` from the configured external endpoint and updates the remote catalog.
    pub async fn refresh_remote_models(&self) -> Result<Vec<ModelInfo>> {
        let cfg = lock(&self.cfg).clone();
        let (id, name, kind) = crate::providers::infer_provider_identity(&cfg.base_url);
        let profile = ProviderProfile {
            id: id.into(),
            name,
            kind: kind.into(),
            mode: "external".into(),
            base_url: cfg.base_url,
            api_key: cfg.api_key,
            enabled: true,
            models: Vec::new(),
        };
        self.fetch_provider_models(&profile).await
    }

    /// Probes common local AI runtimes (Ollama, LM Studio, llama-server) and standard GGUF folders
    /// so non-technical users can connect in one click without typing URLs or paths.
    pub async fn detect_environment(&self) -> DetectedEnvironment {
        let probe_url = |id: &'static str, name: &'static str, url: &'static str| {
            let http = self.http.clone();
            async move {
                let resp = http
                    .get(format!("{url}/v1/models"))
                    .timeout(Duration::from_millis(750))
                    .send()
                    .await
                    .ok()?
                    .error_for_status()
                    .ok()?;
                let json: Value = resp.json().await.ok()?;
                let models = parse_remote_models(&json, url)
                    .into_iter()
                    .map(|m| m.id)
                    .collect::<Vec<_>>();
                Some(DetectedEndpoint {
                    id: id.into(),
                    name: name.into(),
                    url: url.into(),
                    models,
                })
            }
        };

        let configured_llama = lock(&self.cfg).llama_server_path.clone();
        let fs_scan = tokio::task::spawn_blocking(move || {
            let llama_server_path = resolve_llama_server(&configured_llama)
                .or_else(find_common_llama_server)
                .map(|p| p.to_string_lossy().into_owned());
            let gguf_folders = find_common_gguf_folders();
            let has_npx = find_on_path(&["npx.cmd", "npx.exe", "npx"]).is_some();
            let has_uvx = find_on_path(&["uvx.exe", "uvx.cmd", "uvx"]).is_some();
            (llama_server_path, gguf_folders, has_npx, has_uvx)
        });

        let (ollama, lmstudio, llama_http, fs_res) = tokio::join!(
            probe_url("ollama", "Ollama", "http://127.0.0.1:11434"),
            probe_url("lmstudio", "LM Studio", "http://127.0.0.1:1234"),
            probe_url("llamacpp", "llama.cpp", "http://127.0.0.1:8080"),
            fs_scan,
        );

        let endpoints = [ollama, lmstudio, llama_http].into_iter().flatten().collect();
        let (llama_server_path, gguf_folders, has_npx, has_uvx) = fs_res.unwrap_or_default();
        DetectedEnvironment {
            endpoints,
            gguf_folders,
            llama_server_path,
            has_npx,
            has_uvx,
        }
    }

    pub fn status(&self) -> ServerStatus {
        lock(&self.state).status.clone()
    }

    /// Starts `model_id`. A different running model is stopped first (up to 30 s); the model that
    /// is already running or starting is left alone. Returns once the server is launched, in
    /// state "starting".
    pub async fn start(&self, model_id: &str) -> Result<ServerStatus> {
        let _op = self.op_gate.lock().await;
        self.refresh().await;
        self.start_locked(model_id).await?;
        Ok(self.status())
    }

    /// Kills the server and waits up to 30 s for it to exit.
    pub async fn stop(&self) -> Result<ServerStatus> {
        let _op = self.op_gate.lock().await;
        self.update(|s| s.error = None);
        self.refresh().await;
        if self.process_present() {
            self.stop_locked().await?;
        }
        Ok(self.status())
    }

    /// Returns at once when `model_id` is ready; otherwise starts it and waits for `/health` to
    /// say ok. Fails on timeout, or when the server process dies first.
    pub async fn ensure_running(&self, model_id: &str, timeout: Duration) -> Result<ServerStatus> {
        let deadline = Instant::now() + timeout;
        {
            let _op = self.op_gate.lock().await;
            // A new request supersedes an old error message.
            self.update(|s| s.error = None);
            self.refresh().await;
            let status = self.status();
            if status.state == "ready" && status.model_id.as_deref() == Some(model_id) {
                return Ok(status);
            }
            self.start_locked(model_id).await?;
        }
        loop {
            self.refresh().await;
            let status = self.status();
            match status.state.as_str() {
                "ready" if status.model_id.as_deref() == Some(model_id) => return Ok(status),
                "ready" => bail!(
                    "the server is running {} instead of {model_id}",
                    status
                        .model_id
                        .or(status.alias)
                        .unwrap_or_else(|| "another model".into())
                ),
                "error" => bail!(status.error.unwrap_or_else(|| "The server failed".into())),
                "stopped" => bail!("The server stopped before it was ready"),
                _ => {}
            }
            if Instant::now() >= deadline {
                bail!(
                    "Timed out after {}s waiting for the server to be ready",
                    timeout.as_secs()
                );
            }
            tokio::time::sleep(READY_POLL).await;
        }
    }

    /// Marks activity, which postpones the idle stop.
    pub fn touch(&self) {
        self.update(|s| s.last_activity = Instant::now());
    }

    /// While a chat turn is running the server is never stopped for idleness.
    pub fn set_busy(&self, busy: bool) {
        self.update(|s| {
            s.busy = busy;
            s.last_activity = Instant::now();
        });
    }

    /// Minutes without activity before the server is stopped; 0 = never.
    pub fn set_idle_minutes(&self, minutes: u32) {
        self.update(|s| s.idle_minutes = minutes);
    }

    /// The last `max_bytes` of the server log (whole lines), or "" when there is no log.
    pub fn log_tail(&self, max_bytes: usize) -> String {
        let path = lock(&self.cfg).log_path.clone();
        read_log_tail(&path, max_bytes as u64)
    }

    // ---------- state ----------

    /// Changes the state, then publishes the new status if it differs from the last one.
    fn update<R>(&self, change: impl FnOnce(&mut State) -> R) -> R {
        let _in_order = lock(&self.emit_order);
        let catalog = self.catalog();
        let (result, changed) = {
            let mut state = lock(&self.state);
            let result = change(&mut state);
            (result, state.publish(&catalog))
        };
        if let Some(status) = changed {
            (self.emit)(ServerEvent::Status(status));
        }
        result
    }

    fn process_present(&self) -> bool {
        let state = lock(&self.state);
        state.pid.is_some() || state.launch.is_some()
    }

    fn poll_interval(&self) -> Duration {
        let hidden = self.app_hidden.load(Ordering::Relaxed);
        match lock(&self.state).status.state.as_str() {
            "starting" | "stopping" => POLL_BUSY,
            "stopped" if hidden => POLL_HIDDEN_STOPPED,
            "stopped" => POLL_STOPPED,
            _ if hidden => POLL_HIDDEN_READY,
            _ => POLL_IDLE,
        }
    }

    fn fail<T>(&self, message: String) -> Result<T> {
        self.update(|s| s.error = Some(message.clone()));
        Err(anyhow!(message))
    }

    // ---------- observing ----------

    /// Looks at the process list and the HTTP endpoints once and updates the status from it.
    pub async fn refresh(&self) {
        let _turn = self.poll_gate.lock().await;
        let Ok(scan) = tokio::task::spawn_blocking(|| scan_processes(LLAMA_EXE)).await else {
            return;
        };
        let probe = match scan.pid {
            None => Probe::default(),
            Some(pid) => {
                let (want_alias, want_props) = {
                    let state = lock(&self.state);
                    match state.pid == Some(pid) {
                        true => (state.alias.is_none(), state.props.is_none()),
                        false => (true, true),
                    }
                };
                self.probe(want_alias, want_props).await
            }
        };
        self.update(|s| s.observe(scan, probe));
    }

    /// `/health`, and while ready the identity (`/v1/models`) and properties (`/props`) that are
    /// still unknown for this server process.
    async fn probe(&self, want_alias: bool, want_props: bool) -> Probe {
        let ready = self
            .get_json("/health")
            .await
            .is_some_and(|v| v["status"] == "ok");
        let mut probe = Probe {
            ready,
            ..Probe::default()
        };
        if ready && want_alias {
            let models = self.get_json("/v1/models").await;
            probe.alias = models
                .as_ref()
                .and_then(|v| v.pointer("/data/0/id"))
                .and_then(Value::as_str)
                .map(str::to_owned);
        }
        if ready && want_props {
            probe.props = self.get_json("/props").await.as_ref().map(parse_props);
        }
        probe
    }

    async fn get_json(&self, path: &str) -> Option<Value> {
        let cfg = lock(&self.cfg).clone();
        let base = normalize_base_url(&cfg.base_url);
        self.get_json_url(&format!("{base}{path}")).await
    }

    async fn get_json_url(&self, url: &str) -> Option<Value> {
        let cfg = lock(&self.cfg).clone();
        let mut req = self.http.get(url);
        if !cfg.api_key.trim().is_empty() {
            req = req.bearer_auth(cfg.api_key.trim());
        }
        let response = req
            .send()
            .await
            .ok()?
            .error_for_status()
            .ok()?;
        response.json().await.ok()
    }

    // ---------- starting and stopping (callers hold `op_gate`) ----------

    async fn start_locked(&self, model_id: &str) -> Result<()> {
        let catalog = self.local_catalog();
        let model = catalog
            .iter()
            .find(|m| m.id == model_id)
            .cloned()
            .ok_or_else(|| anyhow!("unknown model id: {model_id}"))?;
        self.update(|s| s.error = None);
        let status = self.status();
        if status.model_id.as_deref() == Some(model_id)
            && matches!(status.state.as_str(), "starting" | "ready")
        {
            return Ok(());
        }
        let cfg = lock(&self.cfg).clone();
        let is_gguf = model.kind == "gguf" || (model.bat.is_empty() && !model.gguf_path.is_empty());
        if is_gguf {
            let gguf = Path::new(&model.gguf_path);
            if !gguf.is_file() {
                return self.fail(format!("The model file is missing: {}", model.gguf_path));
            }
            let Some(llama_exe) = resolve_llama_server(&cfg.llama_server_path) else {
                return self.fail(
                    "llama-server.exe not found. Set its path in Settings → Models & server (or add it to PATH).".into(),
                );
            };
            if self.process_present() {
                self.stop_locked().await?;
            }
            match spawn_gguf(&llama_exe, &model, &cfg) {
                Ok(launcher) => {
                    if cfg.stop_on_quit && let Some(job) = &self.job {
                        job.assign(launcher.handle);
                    }
                    self.update(|s| {
                        s.launch = Some(Launch {
                            model_id: model.id.clone(),
                            launcher,
                            pid: None,
                            ready_seen: false,
                        });
                    });
                    self.refresh().await;
                    return Ok(());
                }
                Err(e) => return self.fail(format!("Could not start {}: {e}", model.name)),
            }
        }
        let bat = Path::new(&model.bat);
        if !bat.is_file() {
            return self.fail(format!("The start script is missing: {}", model.bat));
        }
        if self.process_present() {
            self.stop_locked().await?;
        }
        match spawn_launcher(bat, &model.bat_args) {
            Ok(launcher) => {
                if cfg.stop_on_quit && let Some(job) = &self.job {
                    job.assign(launcher.handle);
                }
                self.update(|s| {
                    s.launch = Some(Launch {
                        model_id: model.id.clone(),
                        launcher,
                        pid: None,
                        ready_seen: false,
                    });
                });
                self.refresh().await;
                Ok(())
            }
            Err(e) => self.fail(format!("Could not start {}: {e}", model.name)),
        }
    }

    async fn stop_locked(&self) -> Result<()> {
        let launcher = self.update(|s| {
            s.error = None;
            s.stopping = true;
            s.launch.as_ref().map(|l| l.launcher.id())
        });
        // Also clears `stopping` if this future is dropped half way.
        let finished = StopGuard(self);
        let result = self.kill_until_gone(launcher).await;
        if let Err(e) = &result {
            self.update(|s| s.error = Some(e.to_string()));
        }
        // Refresh before clearing `stopping`, so the status goes straight from stopping to stopped.
        self.refresh().await;
        drop(finished);
        result
    }

    async fn kill_until_gone(&self, launcher: Option<u32>) -> Result<()> {
        let deadline = Instant::now() + STOP_TIMEOUT;
        let mut killed = HashSet::new();
        loop {
            let (pass, seen) = tokio::task::spawn_blocking(move || {
                let pass = kill_pass(LLAMA_EXE, launcher, &mut killed);
                (pass, killed)
            })
            .await
            .context("process kill task failed")?;
            killed = seen;
            if pass.denied {
                bail!(ADMIN_MESSAGE);
            }
            if pass.alive == 0 {
                return Ok(());
            }
            if Instant::now() >= deadline {
                bail!(
                    "The server did not exit within {} seconds",
                    STOP_TIMEOUT.as_secs()
                );
            }
            tokio::time::sleep(STOP_POLL).await;
        }
    }

    // ---------- idle stop ----------

    async fn stop_if_idle(&self) {
        if lock(&self.state).idle_expired(Instant::now()) {
            // A refusal is already visible in the status (state "error").
            let _ = self.stop().await;
        }
    }

    // ---------- log ----------

    fn tail_log(&self) {
        let forced = std::mem::take(&mut lock(&self.state).log_reset);
        let read = lock(&self.tail).poll(forced);
        if read.reset || !read.text.is_empty() {
            self.update(|s| s.absorb_log(&read));
        }
        if !read.text.is_empty() {
            (self.emit)(ServerEvent::Log { text: read.text });
        }
    }
}

/// Clears the stop flag (and the finished launcher) when a stop ends, however it ends.
struct StopGuard<'a>(&'a ServerControl);

impl Drop for StopGuard<'_> {
    fn drop(&mut self) {
        self.0.update(|s| {
            s.stopping = false;
            s.launch = None;
        });
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

// ---------- catalog, GGUF scanner & remote discovery ----------

fn parse_remote_models(json: &Value, base_url: &str) -> Vec<ModelInfo> {
    parse_remote_models_for("", "", json, base_url)
}

fn parse_remote_models_for(
    provider_id: &str,
    provider_name: &str,
    json: &Value,
    base_url: &str,
) -> Vec<ModelInfo> {
    let Some(arr) = json.get("data").and_then(Value::as_array) else {
        return Vec::new();
    };
    let host = base_url
        .trim_start_matches("http://")
        .trim_start_matches("https://")
        .split('/')
        .next()
        .unwrap_or(base_url);
    let cap = if provider_name.trim().is_empty() {
        format!("External · {host}")
    } else {
        format!("{provider_name} · {host}")
    };
    arr.iter()
        .filter_map(|item| {
            let id = item.get("id").and_then(Value::as_str)?;
            let name = item
                .get("display_name")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .unwrap_or(id);
            Some(ModelInfo {
                id: id.to_owned(),
                name: name.to_owned(),
                alias: id.to_owned(),
                caption: cap.clone(),
                provider_id: provider_id.to_owned(),
                kind: "remote".into(),
                effort_style: infer_effort_style(id),
                ..Default::default()
            })
        })
        .collect()
}

fn infer_effort_style(name: &str) -> String {
    let low = name.to_ascii_lowercase();
    if low.contains("qwen4") || low.contains("qwen-4") {
        "qwen4".into()
    } else if low.contains("qwen3")
        || low.contains("gemma")
        || low.contains("deepseek-r1")
        || low.contains("qwq")
        || low.contains("think")
    {
        "thinking".into()
    } else {
        "none".into()
    }
}

fn slugify(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut prev_dash = false;
    for ch in s.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
    }
    out.trim_end_matches('-').to_owned()
}

fn extract_quant(stem: &str) -> Option<String> {
    for part in stem.split(['-', '_', '.']) {
        let up = part.to_ascii_uppercase();
        if (up.starts_with("IQ") || up.starts_with('Q') || up.starts_with("BF") || up.starts_with("FP") || up == "F16" || up == "F32")
            && up.len() >= 2
            && up.len() <= 10
            && up.chars().any(|c| c.is_ascii_digit())
        {
            return Some(up);
        }
    }
    None
}

fn is_secondary_shard(name_low: &str) -> bool {
    if let Some(pos) = name_low.find("-of-")
        && pos >= 6
    {
        let digits = &name_low[pos - 5..pos];
        if digits.bytes().all(|b| b.is_ascii_digit()) && digits != "00001" {
            return true;
        }
    }
    false
}

/// Walks `dir` (up to 3 levels deep) for `.gguf` models and pairs any `mmproj*.gguf` in the same folder.
pub fn scan_gguf_folder(dir: &Path) -> Result<Vec<ModelInfo>> {
    if !dir.is_dir() {
        bail!("Folder does not exist: {}", dir.display());
    }
    let mut ggufs: Vec<PathBuf> = Vec::new();
    let mut mmprojs: Vec<PathBuf> = Vec::new();
    collect_ggufs(dir, 0, &mut ggufs, &mut mmprojs);
    ggufs.sort();

    let mut used_ids = HashSet::new();
    let mut out = Vec::new();
    for path in ggufs {
        let file_name = path.file_name().and_then(OsStr::to_str).unwrap_or_default();
        let low = file_name.to_ascii_lowercase();
        if is_secondary_shard(&low) {
            continue;
        }
        let stem = path.file_stem().and_then(OsStr::to_str).unwrap_or("model");
        let clean_stem = stem
            .split_once("-00001-of-")
            .map_or(stem, |(head, _)| head);
        let base_id = slugify(clean_stem);
        let mut id = if base_id.is_empty() { "model".into() } else { base_id };
        let mut n = 2;
        while !used_ids.insert(id.clone()) {
            id = format!("{}-{n}", slugify(clean_stem));
            n += 1;
        }

        let parent = path.parent();
        let mmproj = parent.and_then(|p| {
            mmprojs
                .iter()
                .find(|m| m.parent() == Some(p))
                .map(|m| m.to_string_lossy().into_owned())
        });
        let bytes = fs::metadata(&path).map_or(0, |m| m.len());
        let gb = bytes as f64 / (1024.0 * 1024.0 * 1024.0);
        let quant = extract_quant(clean_stem);
        let mut cap_parts = Vec::new();
        if let Some(q) = quant {
            cap_parts.push(q);
        }
        if mmproj.is_some() {
            cap_parts.push("Vision".into());
        }
        cap_parts.push("GGUF".into());

        out.push(ModelInfo {
            id: id.clone(),
            name: clean_stem.replace('_', " "),
            alias: id,
            caption: cap_parts.join(" · "),
            provider_id: "local".into(),
            kind: "gguf".into(),
            bat: String::new(),
            bat_args: Vec::new(),
            gguf_path: path.to_string_lossy().into_owned(),
            mmproj_path: mmproj.unwrap_or_default(),
            gen_tps: 0.0,
            prompt_tps: 0.0,
            vram: format!("~{gb:.1} GB file"),
            effort_style: infer_effort_style(clean_stem),
        });
    }
    Ok(out)
}

fn collect_ggufs(dir: &Path, depth: u8, ggufs: &mut Vec<PathBuf>, mmprojs: &mut Vec<PathBuf>) {
    if depth > 3 {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_ggufs(&path, depth + 1, ggufs, mmprojs);
        } else if path
            .extension()
            .and_then(OsStr::to_str)
            .is_some_and(|ext| ext.eq_ignore_ascii_case("gguf"))
        {
            let name = path
                .file_name()
                .and_then(OsStr::to_str)
                .unwrap_or_default()
                .to_ascii_lowercase();
            if name.contains("mmproj") || name.contains("projector") {
                mmprojs.push(path);
            } else {
                ggufs.push(path);
            }
        }
    }
}

fn find_on_path(names: &[&str]) -> Option<PathBuf> {
    let paths = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&paths) {
        for name in names {
            let candidate = dir.join(name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

fn find_common_llama_server() -> Option<PathBuf> {
    let mut candidates = Vec::new();
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        candidates.push(dir.join(LLAMA_EXE));
        candidates.push(dir.join("llama.cpp").join(LLAMA_EXE));
        candidates.push(dir.join("data").join("runtime").join(LLAMA_EXE));
    }
    if let Some(cfg_dir) = dirs::config_dir() {
        candidates.push(cfg_dir.join("Lumen").join("runtime").join(LLAMA_EXE));
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        let l = PathBuf::from(local);
        candidates.push(l.join("llama.cpp").join(LLAMA_EXE));
        candidates.push(l.join("Programs").join("llama.cpp").join(LLAMA_EXE));
    }
    if let Some(pf) = std::env::var_os("ProgramFiles") {
        candidates.push(PathBuf::from(pf).join("llama.cpp").join(LLAMA_EXE));
    }
    candidates.into_iter().find(|p| p.is_file())
}

fn find_common_gguf_folders() -> Vec<DetectedFolder> {
    let mut dirs_to_check = Vec::new();
    if let Some(home) = dirs::home_dir() {
        dirs_to_check.push(home.join(".lmstudio").join("models"));
        dirs_to_check.push(home.join("models"));
    }
    if let Some(dl) = dirs::download_dir() {
        dirs_to_check.push(dl);
    }
    if let Some(docs) = dirs::document_dir() {
        dirs_to_check.push(docs.join("Models"));
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        dirs_to_check.push(dir.join("models"));
    }
    let mut seen = HashSet::new();
    let mut found = Vec::new();
    for dir in dirs_to_check {
        if !dir.is_dir() {
            continue;
        }
        let key = dir.to_string_lossy().to_ascii_lowercase();
        if !seen.insert(key) {
            continue;
        }
        if let Ok(models) = scan_gguf_folder(&dir)
            && !models.is_empty()
        {
            found.push(DetectedFolder {
                path: dir.to_string_lossy().into_owned(),
                count: models.len(),
            });
        }
    }
    found
}

fn resolve_llama_server(configured: &str) -> Option<PathBuf> {
    let trimmed = configured.trim().trim_matches('"');
    if !trimmed.is_empty() {
        let p = PathBuf::from(trimmed);
        if p.is_file() {
            return Some(p);
        }
        let child = p.join(LLAMA_EXE);
        if child.is_file() {
            return Some(child);
        }
    }
    if let Some(paths) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&paths) {
            let candidate = dir.join(LLAMA_EXE);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    find_common_llama_server()
}

fn parse_host_port(base_url: &str) -> (String, u16) {
    let stripped = base_url
        .trim()
        .trim_start_matches("http://")
        .trim_start_matches("https://");
    let authority = stripped.split('/').next().unwrap_or("127.0.0.1:8080");
    if let Some((h, p)) = authority.rsplit_once(':')
        && let Ok(port) = p.parse::<u16>()
    {
        return (if h.is_empty() { "127.0.0.1".into() } else { h.into() }, port);
    }
    ("127.0.0.1".into(), 8080)
}

/// Maps the server's alias to a catalog entry. `full` and `4gb` share an alias: a readable command
/// line decides (`--n-cpu-moe 99` = 4gb); an unreadable one (elevated server) falls back to the
/// model this app started, then to `full`.
fn resolve_model<'a>(
    catalog: &'a [ModelInfo],
    alias: &str,
    cmd: &[String],
    remembered: Option<&str>,
) -> Option<&'a ModelInfo> {
    let candidates: Vec<&ModelInfo> = catalog.iter().filter(|m| m.alias == alias).collect();
    let by_id = |id: &str| candidates.iter().copied().find(|m| m.id == id);
    match candidates.as_slice() {
        [] => None,
        [only] => Some(only),
        [first, ..] if cmd.is_empty() => remembered.and_then(by_id).or(Some(first)),
        _ => {
            let lite = cmd
                .windows(2)
                .any(|w| w[0] == "--n-cpu-moe" && w[1] == "99");
            by_id(if lite { LITE_ID } else { FULL_ID })
        }
    }
}

// ---------- status ----------

/// What one poll saw of the llama-server process.
#[derive(Default)]
struct Scan {
    pid: Option<u32>,
    cmd: Vec<String>,
}

/// What the HTTP endpoints said; only fetched while the server is ready.
#[derive(Default)]
struct Probe {
    ready: bool,
    alias: Option<String>,
    props: Option<Props>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Props {
    n_ctx: Option<u64>,
    vision: bool,
}

fn parse_props(v: &Value) -> Props {
    let n_ctx = v
        .pointer("/default_generation_settings/n_ctx")
        .or_else(|| v.get("n_ctx"))
        .and_then(Value::as_u64);
    let vision = v
        .pointer("/modalities/vision")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    Props { n_ctx, vision }
}

/// A server this app launched: the `conhost`/`cmd` chain that runs the `.bat`.
struct Launch {
    model_id: String,
    launcher: Launcher,
    /// The llama-server process the chain started, once seen.
    pid: Option<u32>,
    ready_seen: bool,
}

struct State {
    /// The last status that was published.
    status: ServerStatus,
    // What the last poll saw.
    pid: Option<u32>,
    cmd: Vec<String>,
    ready: bool,
    alias: Option<String>,
    props: Option<Props>,
    scanned: bool,
    // Operations in progress or failed.
    launch: Option<Launch>,
    stopping: bool,
    error: Option<String>,
    // Log.
    stats: LogStats,
    log_n_ctx: Option<u64>,
    /// A new server process appeared: its log starts afresh.
    log_reset: bool,
    // Idle stop.
    idle_minutes: u32,
    busy: bool,
    last_activity: Instant,
}

impl State {
    fn new() -> Self {
        State {
            status: ServerStatus {
                state: "stopped".into(),
                since: now_ms(),
                ..Default::default()
            },
            pid: None,
            cmd: Vec::new(),
            ready: false,
            alias: None,
            props: None,
            scanned: false,
            launch: None,
            stopping: false,
            error: None,
            stats: LogStats::default(),
            log_n_ctx: None,
            log_reset: false,
            idle_minutes: 0,
            busy: false,
            last_activity: Instant::now(),
        }
    }

    fn observe(&mut self, scan: Scan, probe: Probe) {
        if scan.pid != self.pid {
            // Errors, identity and properties belong to the previous process.
            self.error = None;
            self.alias = None;
            self.props = None;
            // The first scan of a server that was already running continues the log from the
            // tail loop's own first read instead.
            self.log_reset |= self.scanned && scan.pid.is_some();
            self.pid = scan.pid;
        }
        self.scanned = true;
        self.cmd = scan.cmd;
        self.ready = self.pid.is_some() && probe.ready;
        if probe.alias.is_some() {
            self.alias = probe.alias;
        }
        if probe.props.is_some() {
            self.props = probe.props;
        }
        if let Some(launch) = self.launch.as_mut() {
            if launch.pid.is_none() {
                launch.pid = self.pid;
            }
            launch.ready_seen |= self.ready;
        }
        if self.pid.is_none() && !self.stopping {
            self.settle_launch();
        }
    }

    /// The server process is gone: a server this app started that never became ready failed;
    /// one that did is simply stopped. The launcher may still be about to start the server.
    fn settle_launch(&mut self) {
        let Some(launch) = self.launch.as_mut() else {
            return;
        };
        if launch.ready_seen {
            self.launch = None;
            return;
        }
        if !launch.launcher.has_exited() {
            return;
        }
        self.launch = None;
        self.error = Some("The server exited before it was ready. Check the log.".into());
    }

    fn absorb_log(&mut self, read: &LogRead) {
        if read.reset {
            self.stats = LogStats::default();
            self.log_n_ctx = None;
        }
        if !read.text.is_empty() {
            self.last_activity = Instant::now();
            parse_stats(&read.text, &mut self.stats, &mut self.log_n_ctx);
        }
    }

    fn derive_state(&self) -> &'static str {
        if self.error.is_some() {
            "error"
        } else if self.stopping {
            "stopping"
        } else if self.pid.is_some() {
            if self.ready { "ready" } else { "starting" }
        } else if self.launch.is_some() {
            "starting"
        } else {
            "stopped"
        }
    }

    /// Model id and alias: the server's own alias once known, else what this app launched.
    fn identity(&self, catalog: &[ModelInfo]) -> (Option<String>, Option<String>) {
        if let Some(alias) = &self.alias {
            let remembered = self
                .launch
                .as_ref()
                .filter(|l| l.pid == self.pid)
                .map(|l| l.model_id.as_str());
            let model = resolve_model(catalog, alias, &self.cmd, remembered);
            return (model.map(|m| m.id.clone()), Some(alias.clone()));
        }
        match &self.launch {
            Some(launch) => {
                let alias = catalog
                    .iter()
                    .find(|m| m.id == launch.model_id)
                    .map(|m| m.alias.clone());
                (Some(launch.model_id.clone()), alias)
            }
            None => (None, None),
        }
    }

    /// Time left before the idle stop; None when none is pending.
    fn idle_remaining(&self, ready: bool, now: Instant) -> Option<Duration> {
        if self.idle_minutes == 0 || self.busy || !ready {
            return None;
        }
        let limit = Duration::from_secs(u64::from(self.idle_minutes) * 60);
        let deadline = self.last_activity.checked_add(limit)?;
        Some(deadline.saturating_duration_since(now))
    }

    fn idle_expired(&self, now: Instant) -> bool {
        self.idle_remaining(self.status.state == "ready", now) == Some(Duration::ZERO)
    }

    fn build(&self, state: &'static str, catalog: &[ModelInfo], now: Instant) -> ServerStatus {
        let (model_id, alias) = self.identity(catalog);
        let up = self.pid.is_some();
        // Whole minutes, rounded up, once less than five remain.
        let idle_stop_in = self
            .idle_remaining(state == "ready", now)
            .filter(|left| *left < IDLE_WARNING)
            .map(|left| left.as_millis().div_ceil(60_000) as u32);
        ServerStatus {
            state: state.into(),
            model_id,
            alias,
            n_ctx: if up {
                self.props.and_then(|p| p.n_ctx).or(self.log_n_ctx)
            } else {
                None
            },
            vision: self.props.is_some_and(|p| p.vision),
            error: self.error.clone(),
            // The log outlives the server, so its numbers only count while one is running.
            stats: if up {
                self.stats.clone()
            } else {
                LogStats::default()
            },
            since: self.status.since,
            idle_stop_in,
        }
    }

    /// Rebuilds the status; returns it when it differs from the last published one.
    fn publish(&mut self, catalog: &[ModelInfo]) -> Option<ServerStatus> {
        let now = Instant::now();
        let state = self.derive_state();
        let changed_state = state != self.status.state;
        if changed_state {
            self.last_activity = now;
        }
        let mut status = self.build(state, catalog, now);
        if changed_state {
            status.since = now_ms();
        }
        (status != self.status).then(|| {
            self.status = status.clone();
            status
        })
    }
}

// ---------- log ----------

struct LogRead {
    /// The log was replaced by a newer one (or the caller said so): start stats over.
    reset: bool,
    text: String,
}

struct LogTail {
    path: PathBuf,
    pos: u64,
}

impl LogTail {
    fn new(path: PathBuf) -> Self {
        LogTail { path, pos: 0 }
    }

    /// Reads what was appended since the last call, as whole lines. A file shorter than the last
    /// position (the server overwrites the log at each start) or `force_reset` restarts from the
    /// top. A backlog longer than `MAX_LOG_CHUNK` is cut to its newest lines.
    fn poll(&mut self, force_reset: bool) -> LogRead {
        let len = fs::metadata(&self.path).map_or(0, |m| m.len());
        let reset = force_reset || len < self.pos;
        if reset {
            self.pos = 0;
        }
        let nothing = |reset| LogRead {
            reset,
            text: String::new(),
        };
        if len <= self.pos {
            return nothing(reset);
        }
        let start = self.pos.max(len.saturating_sub(MAX_LOG_CHUNK));
        let Ok(bytes) = read_from(&self.path, start, len - start) else {
            return nothing(reset);
        };
        let end = match bytes.iter().rposition(|&b| b == b'\n') {
            Some(newline) => newline + 1,
            // A line still being written: wait for its end, unless it is absurdly long.
            None if bytes.len() as u64 >= MAX_LOG_CHUNK => bytes.len(),
            None => return nothing(reset),
        };
        // Having skipped ahead, the first line is probably cut off.
        let skipped_ahead = start > self.pos;
        self.pos = start + end as u64;
        let body = &bytes[..end];
        let body = if skipped_ahead {
            after_first_line(body)
        } else {
            body
        };
        LogRead {
            reset,
            text: String::from_utf8_lossy(body).into_owned(),
        }
    }
}

fn read_from(path: &Path, start: u64, len: u64) -> io::Result<Vec<u8>> {
    let mut file = File::open(path)?;
    file.seek(SeekFrom::Start(start))?;
    let mut bytes = Vec::with_capacity(len as usize);
    file.take(len).read_to_end(&mut bytes)?;
    Ok(bytes)
}

/// Drops the first (probably cut-off) line.
fn after_first_line(bytes: &[u8]) -> &[u8] {
    bytes
        .iter()
        .position(|&b| b == b'\n')
        .map_or(bytes, |i| &bytes[i + 1..])
}

fn read_log_tail(path: &Path, max_bytes: u64) -> String {
    let Ok(len) = fs::metadata(path).map(|m| m.len()) else {
        return String::new();
    };
    let start = len.saturating_sub(max_bytes);
    let Ok(bytes) = read_from(path, start, len - start) else {
        return String::new();
    };
    let body = if start > 0 {
        after_first_line(&bytes)
    } else {
        &bytes[..]
    };
    String::from_utf8_lossy(body).into_owned()
}

struct Patterns {
    n_ctx: Regex,
    prompt_progress: Regex,
    prompt_done: Regex,
    gen_live: Regex,
    gen_done: Regex,
    draft: Regex,
    ctx_used: Regex,
}

static PATTERNS: LazyLock<Patterns> = LazyLock::new(|| {
    let re = |pattern: &str| Regex::new(pattern).expect("static pattern is valid");
    Patterns {
        n_ctx: re(r"n_ctx_slot = (\d+)"),
        prompt_progress: re(
            r"prompt processing, n_tokens =\s*(\d+), progress = ([\d.]+).*?/\s*([\d.]+) tokens per second",
        ),
        prompt_done: re(r"prompt eval time =.*?([\d.]+) tokens per second"),
        gen_live: re(r"\btg =\s*([\d.]+) t/s"),
        // Also matches the tail of "prompt eval time"; those are filtered out by the caller.
        gen_done: re(r"eval time =.*?([\d.]+) tokens per second"),
        draft: re(r"draft acceptance = ([\d.]+)"),
        ctx_used: re(r"stop processing: n_tokens = (\d+)"),
    }
});

/// A regex match and where it starts in the text.
struct Found<'t> {
    at: usize,
    caps: Captures<'t>,
}

impl Found<'_> {
    fn num<T: FromStr>(&self, group: usize) -> Option<T> {
        self.caps.get(group)?.as_str().parse().ok()
    }
}

fn last_match<'t>(re: &Regex, text: &'t str, keep: impl Fn(&str) -> bool) -> Option<Found<'t>> {
    re.captures_iter(text)
        .filter_map(|caps| {
            let at = caps.get(0)?.start();
            keep(&text[..at]).then_some(Found { at, caps })
        })
        .last()
}

/// Updates `stats` and `n_ctx` from a chunk of server log. Within the chunk the last match of
/// each kind wins, and for a pair that feeds one number (live and final speed, prompt progress
/// and final prompt timing) the later line wins.
fn parse_stats(text: &str, stats: &mut LogStats, n_ctx: &mut Option<u64>) {
    let p = &*PATTERNS;
    if let Some(slot) = last_match(&p.n_ctx, text, |_| true).and_then(|f| f.num(1)) {
        *n_ctx = Some(slot);
    }

    let progress = last_match(&p.prompt_progress, text, |_| true);
    let done = last_match(&p.prompt_done, text, |_| true);
    match (progress, done) {
        (Some(running), finished) if finished.as_ref().is_none_or(|d| running.at > d.at) => {
            if let Some(tps) = running.num(3) {
                stats.prompt = Some(tps);
            }
            // Progress at 1.0 means the prompt is read; the timing line follows.
            stats.prompt_progress = running.num::<f64>(2).filter(|p| *p < 1.0);
        }
        (_, Some(finished)) => {
            if let Some(tps) = finished.num(1) {
                stats.prompt = Some(tps);
            }
            stats.prompt_progress = None;
        }
        _ => {}
    }

    let live = last_match(&p.gen_live, text, |_| true);
    let done = last_match(&p.gen_done, text, |before| !before.ends_with("prompt "));
    let newest = match (live, done) {
        (Some(a), Some(b)) => Some(if a.at > b.at { a } else { b }),
        (a, b) => a.or(b),
    };
    if let Some(tps) = newest.and_then(|f| f.num(1)) {
        stats.r#gen = Some(tps);
    }

    if let Some(rate) = last_match(&p.draft, text, |_| true).and_then(|f| f.num(1)) {
        stats.draft = Some(rate);
    }
    if let Some(used) = last_match(&p.ctx_used, text, |_| true).and_then(|f| f.num(1)) {
        stats.ctx_used = Some(used);
    }
}

// ---------- processes (Win32 Toolhelp32 + PEB cmdline, zero persistent heap) ----------

struct ProcEntry {
    pid: u32,
    parent_pid: u32,
    name: String,
}

#[repr(C)]
struct ProcessEntry32W {
    dw_size: u32,
    cnt_usage: u32,
    th32_process_id: u32,
    th32_default_heap_id: usize,
    th32_module_id: u32,
    cnt_threads: u32,
    th32_parent_process_id: u32,
    pc_pri_class_base: i32,
    dw_flags: u32,
    sz_exe_file: [u16; 260],
}

#[repr(C)]
struct ProcessBasicInformation {
    exit_status: i32,
    peb_base_address: usize,
    affinity_mask: usize,
    base_priority: i32,
    unique_process_id: usize,
    inherited_from_unique_process_id: usize,
}

#[repr(C)]
struct UnicodeString {
    length: u16,
    maximum_length: u16,
    buffer: usize,
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn CreateToolhelp32Snapshot(flags: u32, process_id: u32) -> isize;
    fn Process32FirstW(snapshot: isize, entry: *mut ProcessEntry32W) -> i32;
    fn Process32NextW(snapshot: isize, entry: *mut ProcessEntry32W) -> i32;
    fn OpenProcess(desired_access: u32, inherit_handle: i32, process_id: u32) -> isize;
    fn TerminateProcess(process: isize, exit_code: u32) -> i32;
    fn ReadProcessMemory(
        process: isize,
        base_address: usize,
        buffer: *mut c_void,
        size: usize,
        bytes_read: *mut usize,
    ) -> i32;
    fn LocalFree(mem: *mut c_void) -> *mut c_void;
}

#[link(name = "ntdll")]
unsafe extern "system" {
    fn NtQueryInformationProcess(
        process: isize,
        info_class: u32,
        info: *mut c_void,
        info_length: u32,
        return_length: *mut u32,
    ) -> i32;
}

#[link(name = "shell32")]
unsafe extern "system" {
    fn CommandLineToArgvW(cmd_line: *const u16, num_args: *mut i32) -> *mut *mut u16;
}

fn snapshot_processes() -> Vec<ProcEntry> {
    const TH32CS_SNAPPROCESS: u32 = 0x0000_0002;
    const INVALID_HANDLE_VALUE: isize = -1;
    // SAFETY: standard Win32 Toolhelp32 process enumeration; handle is closed before returning.
    let snap = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if snap == 0 || snap == INVALID_HANDLE_VALUE {
        return Vec::new();
    }
    let mut entry: ProcessEntry32W = unsafe { std::mem::zeroed() };
    entry.dw_size = size_of::<ProcessEntry32W>() as u32;
    let mut out = Vec::new();
    if unsafe { Process32FirstW(snap, &mut entry) } != 0 {
        loop {
            let end = entry
                .sz_exe_file
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(entry.sz_exe_file.len());
            out.push(ProcEntry {
                pid: entry.th32_process_id,
                parent_pid: entry.th32_parent_process_id,
                name: String::from_utf16_lossy(&entry.sz_exe_file[..end]),
            });
            if unsafe { Process32NextW(snap, &mut entry) } == 0 {
                break;
            }
        }
    }
    unsafe { CloseHandle(snap) };
    out
}

fn read_process_cmdline(pid: u32) -> Vec<String> {
    const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
    const PROCESS_VM_READ: u32 = 0x0010;
    const PEB_PROCESS_PARAMETERS_OFFSET: usize = 0x20;
    const PARAMS_COMMAND_LINE_OFFSET: usize = 0x70;
    const MAX_CMDLINE_BYTES: usize = 65_536;

    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_VM_READ, 0, pid) };
    if handle == 0 {
        return Vec::new();
    }
    let result = (|| -> Option<Vec<String>> {
        let mut pbi: ProcessBasicInformation = unsafe { std::mem::zeroed() };
        let status = unsafe {
            NtQueryInformationProcess(
                handle,
                0,
                (&mut pbi as *mut ProcessBasicInformation).cast(),
                size_of::<ProcessBasicInformation>() as u32,
                std::ptr::null_mut(),
            )
        };
        if status != 0 || pbi.peb_base_address == 0 {
            return None;
        }
        let mut params_ptr: usize = 0;
        let mut read: usize = 0;
        if unsafe {
            ReadProcessMemory(
                handle,
                pbi.peb_base_address + PEB_PROCESS_PARAMETERS_OFFSET,
                (&mut params_ptr as *mut usize).cast(),
                size_of::<usize>(),
                &mut read,
            )
        } == 0
            || params_ptr == 0
        {
            return None;
        }
        let mut cmd_us: UnicodeString = unsafe { std::mem::zeroed() };
        if unsafe {
            ReadProcessMemory(
                handle,
                params_ptr + PARAMS_COMMAND_LINE_OFFSET,
                (&mut cmd_us as *mut UnicodeString).cast(),
                size_of::<UnicodeString>(),
                &mut read,
            )
        } == 0
            || cmd_us.length == 0
            || cmd_us.buffer == 0
        {
            return None;
        }
        let byte_len = (cmd_us.length as usize).min(MAX_CMDLINE_BYTES);
        let wchar_len = byte_len / 2;
        let mut buf = vec![0u16; wchar_len + 1];
        if unsafe {
            ReadProcessMemory(
                handle,
                cmd_us.buffer,
                buf.as_mut_ptr().cast(),
                wchar_len * 2,
                &mut read,
            )
        } == 0
        {
            return None;
        }
        buf[wchar_len] = 0;
        let mut argc: i32 = 0;
        let argv = unsafe { CommandLineToArgvW(buf.as_ptr(), &mut argc) };
        if argv.is_null() || argc <= 0 {
            return None;
        }
        let mut args = Vec::with_capacity(argc as usize);
        for i in 0..argc as isize {
            let p = unsafe { *argv.offset(i) };
            if p.is_null() {
                continue;
            }
            let mut len = 0usize;
            while unsafe { *p.add(len) } != 0 {
                len += 1;
            }
            let slice = unsafe { std::slice::from_raw_parts(p, len) };
            args.push(String::from_utf16_lossy(slice));
        }
        unsafe { LocalFree(argv.cast()) };
        Some(args)
    })();
    unsafe { CloseHandle(handle) };
    result.unwrap_or_default()
}

fn terminate_pid(pid: u32) -> bool {
    const PROCESS_TERMINATE: u32 = 0x0001;
    let handle = unsafe { OpenProcess(PROCESS_TERMINATE, 0, pid) };
    if handle == 0 {
        return false;
    }
    let ok = unsafe { TerminateProcess(handle, 1) } != 0;
    unsafe { CloseHandle(handle) };
    ok
}

fn matching_pids(procs: &[ProcEntry], name: &str) -> Vec<u32> {
    let mut pids: Vec<u32> = procs
        .iter()
        .filter(|p| p.name.eq_ignore_ascii_case(name))
        .map(|p| p.pid)
        .collect();
    pids.sort_unstable();
    pids
}

/// The lowest-numbered process called `name`, with its command line when that is readable (it is
/// not for an elevated process).
fn scan_processes(name: &str) -> Scan {
    let procs = snapshot_processes();
    let Some(&pid) = matching_pids(&procs, name).first() else {
        return Scan::default();
    };
    let cmd = read_process_cmdline(pid);
    Scan {
        pid: Some(pid),
        cmd,
    }
}

struct KillPass {
    /// Target processes still listed (including ones killed a moment ago and still exiting).
    alive: usize,
    /// A kill failed and the process is still there: access denied.
    denied: bool,
}

/// Kills every process called `name` and the launcher chain started by `launcher` (the process and
/// everything below it), skipping pids in `killed`, which it extends.
fn kill_pass(name: &str, launcher: Option<u32>, killed: &mut HashSet<u32>) -> KillPass {
    let procs = snapshot_processes();
    let mut targets = matching_pids(&procs, name);
    if let Some(root) = launcher {
        targets.extend(process_tree(&procs, root));
    }
    targets.sort_unstable();
    targets.dedup();
    let fresh: Vec<u32> = targets
        .iter()
        .copied()
        .filter(|pid| killed.insert(*pid))
        .collect();
    let mut denied = false;
    let mut failed_pids = Vec::new();
    for pid in fresh {
        if !terminate_pid(pid) {
            failed_pids.push(pid);
        }
    }
    if !failed_pids.is_empty() {
        // A failed kill is "access denied" unless the process just exited by itself.
        let after = snapshot_processes();
        for pid in failed_pids {
            if after.iter().any(|p| p.pid == pid) {
                denied = true;
                break;
            }
        }
    }
    KillPass {
        alive: targets.len(),
        denied,
    }
}

/// `root` (when it is running) and all of its descendants.
fn process_tree(procs: &[ProcEntry], root: u32) -> Vec<u32> {
    let mut tree = vec![root];
    let mut next = 0;
    while next < tree.len() {
        let parent = tree[next];
        let children: Vec<u32> = procs
            .iter()
            .filter(|p| p.parent_pid == parent && !tree.contains(&p.pid))
            .map(|p| p.pid)
            .collect();
        tree.extend(children);
        next += 1;
    }
    tree.retain(|pid| procs.iter().any(|p| p.pid == *pid));
    tree
}

/// Windows Job Object configured with KILL_ON_JOB_CLOSE so child `llama-server` processes are
/// guaranteed to exit (freeing VRAM) even if Lumen crashes or is force-killed.
struct JobObject {
    handle: isize,
}

impl JobObject {
    fn new() -> Option<Self> {
        const JOB_OBJECT_EXTENDED_LIMIT_INFORMATION: u32 = 9;
        const JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE: u32 = 0x2000;
        let handle = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
        if handle == 0 {
            return None;
        }
        let mut info: JobObjectExtendedLimitInfo = unsafe { std::mem::zeroed() };
        info.basic_limit_information.limit_flags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        let ok = unsafe {
            SetInformationJobObject(
                handle,
                JOB_OBJECT_EXTENDED_LIMIT_INFORMATION,
                (&info as *const JobObjectExtendedLimitInfo).cast(),
                size_of::<JobObjectExtendedLimitInfo>() as u32,
            )
        };
        if ok == 0 {
            unsafe { CloseHandle(handle) };
            return None;
        }
        Some(Self { handle })
    }

    fn assign(&self, process_handle: isize) {
        unsafe {
            AssignProcessToJobObject(self.handle, process_handle);
        }
    }
}

impl Drop for JobObject {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.handle) };
    }
}

#[repr(C)]
struct JobObjectBasicLimitInfo {
    per_process_user_time_limit: i64,
    per_job_user_time_limit: i64,
    limit_flags: u32,
    minimum_working_set_size: usize,
    maximum_working_set_size: usize,
    active_process_limit: u32,
    affinity: usize,
    priority_class: u32,
    scheduling_class: u32,
}

#[repr(C)]
struct IoCounters {
    read_operation_count: u64,
    write_operation_count: u64,
    other_operation_count: u64,
    read_transfer_count: u64,
    write_transfer_count: u64,
    other_transfer_count: u64,
}

#[repr(C)]
struct JobObjectExtendedLimitInfo {
    basic_limit_information: JobObjectBasicLimitInfo,
    io_info: IoCounters,
    process_memory_limit: usize,
    job_memory_limit: usize,
    peak_process_memory_used: usize,
    peak_job_memory_used: usize,
}

#[repr(C)]
struct SecurityAttributes {
    n_length: u32,
    lp_security_descriptor: *mut c_void,
    b_inherit_handle: i32,
}

/// The `conhost` or `llama-server` process that runs a model; closes its handle on drop.
struct Launcher {
    handle: isize,
    pid: u32,
}

impl Launcher {
    fn id(&self) -> u32 {
        self.pid
    }

    /// Whether the launcher has exited (conhost always exits with 0, whatever the script did).
    fn has_exited(&self) -> bool {
        const STILL_ACTIVE: u32 = 259;
        let mut code = 0;
        // SAFETY: `handle` is a process handle owned by `self`; `code` is a valid out pointer.
        let ok = unsafe { GetExitCodeProcess(self.handle, &mut code) };
        ok != 0 && code != STILL_ACTIVE
    }
}

impl Drop for Launcher {
    fn drop(&mut self) {
        // SAFETY: the handle is owned by `self` and closed only here.
        unsafe { CloseHandle(self.handle) };
    }
}

// The few Win32 calls needed to start a process the way `Start-Process` does.
#[repr(C)]
struct StartupInfoW {
    cb: u32,
    reserved: *mut u16,
    desktop: *mut u16,
    title: *mut u16,
    x: u32,
    y: u32,
    x_size: u32,
    y_size: u32,
    x_count_chars: u32,
    y_count_chars: u32,
    fill_attribute: u32,
    flags: u32,
    show_window: u16,
    reserved2_size: u16,
    reserved2: *mut u8,
    std_input: isize,
    std_output: isize,
    std_error: isize,
}

#[repr(C)]
struct ProcessInformation {
    process: isize,
    thread: isize,
    process_id: u32,
    thread_id: u32,
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn CreateProcessW(
        application_name: *const u16,
        command_line: *mut u16,
        process_attributes: *const c_void,
        thread_attributes: *const c_void,
        inherit_handles: i32,
        creation_flags: u32,
        environment: *const c_void,
        current_directory: *const u16,
        startup_info: *const StartupInfoW,
        process_information: *mut ProcessInformation,
    ) -> i32;
    fn GetExitCodeProcess(process: isize, exit_code: *mut u32) -> i32;
    fn CloseHandle(object: isize) -> i32;
    fn CreateJobObjectW(job_attributes: *const c_void, name: *const u16) -> isize;
    fn SetInformationJobObject(
        job: isize,
        info_class: u32,
        info: *const c_void,
        info_length: u32,
    ) -> i32;
    fn AssignProcessToJobObject(job: isize, process: isize) -> i32;
    fn CreateFileW(
        file_name: *const u16,
        desired_access: u32,
        share_mode: u32,
        security_attributes: *const SecurityAttributes,
        creation_disposition: u32,
        flags_and_attributes: u32,
        template_file: isize,
    ) -> isize;
}

/// Starts `llama-server.exe` directly for a `.gguf` file with no console window and redirects
/// stdout/stderr to `cfg.log_path` so live stats & logs work identically to `.bat` mode.
fn spawn_gguf(llama_exe: &Path, model: &ModelInfo, cfg: &ServerConfig) -> io::Result<Launcher> {
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const CREATE_UNICODE_ENVIRONMENT: u32 = 0x0000_0400;
    const STARTF_USESTDHANDLES: u32 = 0x0000_0100;
    const GENERIC_WRITE: u32 = 0x4000_0000;
    const FILE_SHARE_READ: u32 = 0x0000_0001;
    const FILE_SHARE_WRITE: u32 = 0x0000_0002;
    const CREATE_ALWAYS: u32 = 2;
    const FILE_ATTRIBUTE_NORMAL: u32 = 0x80;
    const INVALID_HANDLE_VALUE: isize = -1;

    let (host, port) = parse_host_port(&cfg.base_url);
    let alias = if model.alias.is_empty() { &model.id } else { &model.alias };
    let mut cmd = format!(
        "\"{}\" -m \"{}\" --alias \"{}\" --host {} --port {}",
        llama_exe.display(),
        model.gguf_path,
        alias,
        host,
        port
    );
    if !model.mmproj_path.trim().is_empty() && Path::new(&model.mmproj_path).is_file() {
        cmd.push_str(&format!(" --mmproj \"{}\"", model.mmproj_path));
    }
    if !cfg.llama_extra_args.trim().is_empty() {
        cmd.push(' ');
        cmd.push_str(cfg.llama_extra_args.trim());
    }

    let mut log_handle: isize = INVALID_HANDLE_VALUE;
    if !cfg.log_path.as_os_str().is_empty() {
        if let Some(parent) = cfg.log_path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let log_wide = wide(cfg.log_path.as_os_str());
        let sa = SecurityAttributes {
            n_length: size_of::<SecurityAttributes>() as u32,
            lp_security_descriptor: std::ptr::null_mut(),
            b_inherit_handle: 1,
        };
        log_handle = unsafe {
            CreateFileW(
                log_wide.as_ptr(),
                GENERIC_WRITE,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                &sa,
                CREATE_ALWAYS,
                FILE_ATTRIBUTE_NORMAL,
                0,
            )
        };
    }

    let mut command_line = wide(OsStr::new(&cmd));
    let application = wide(llama_exe.as_os_str());
    let directory = llama_exe.parent().map(|d| wide(d.as_os_str()));
    let environment = environment_block();

    let mut startup: StartupInfoW = unsafe { std::mem::zeroed() };
    startup.cb = size_of::<StartupInfoW>() as u32;
    let inherit = if log_handle != 0 && log_handle != INVALID_HANDLE_VALUE {
        startup.flags = STARTF_USESTDHANDLES;
        startup.std_output = log_handle;
        startup.std_error = log_handle;
        1
    } else {
        0
    };
    let mut process: ProcessInformation = unsafe { std::mem::zeroed() };
    let created = unsafe {
        CreateProcessW(
            application.as_ptr(),
            command_line.as_mut_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            inherit,
            CREATE_NO_WINDOW | CREATE_UNICODE_ENVIRONMENT,
            environment.as_ptr().cast(),
            directory.as_ref().map_or(std::ptr::null(), |d| d.as_ptr()),
            &startup,
            &mut process,
        )
    };
    if log_handle != 0 && log_handle != INVALID_HANDLE_VALUE {
        unsafe { CloseHandle(log_handle) };
    }
    if created == 0 {
        return Err(io::Error::last_os_error());
    }
    unsafe { CloseHandle(process.thread) };
    Ok(Launcher {
        handle: process.process,
        pid: process.process_id,
    })
}

/// Starts `<bat> <args>` through `conhost --headless`, so no console window ever appears, and does
/// not wait for it. `args` are plain words (no spaces).
///
/// This is `CreateProcessW` rather than `std::process::Command` on purpose: std always hands the
/// parent's standard handles to the child, and conhost quits when its input is at its end (a closed
/// pipe, NUL). With no handles inherited, conhost gets a console of its own however this app was
/// started (installed, from a terminal, under a test runner), as with `Start-Process` in the
/// launcher script.
fn spawn_launcher(bat: &Path, args: &[String]) -> io::Result<Launcher> {
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const CREATE_UNICODE_ENVIRONMENT: u32 = 0x0000_0400;

    let system_root = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
    let conhost = Path::new(&system_root).join(r"System32\conhost.exe");
    // conhost re-quotes what it passes to cmd, so the bat is quoted exactly once, here.
    let mut command_line = format!(
        "\"{}\" --headless cmd /c \"{}\"",
        conhost.display(),
        bat.display()
    );
    for arg in args {
        command_line.push(' ');
        command_line.push_str(arg);
    }
    let mut command_line = wide(OsStr::new(&command_line));
    let application = wide(conhost.as_os_str());
    let directory = bat.parent().map(|dir| wide(dir.as_os_str()));
    let environment = environment_block();

    // SAFETY: all-zero is a valid StartupInfoW (null pointers, zero flags); `cb` is set.
    let mut startup: StartupInfoW = unsafe { std::mem::zeroed() };
    startup.cb = size_of::<StartupInfoW>() as u32;
    // SAFETY: all-zero is a valid ProcessInformation; CreateProcessW fills it in.
    let mut process: ProcessInformation = unsafe { std::mem::zeroed() };
    // SAFETY: every pointer is valid and NUL-terminated for the duration of the call; the command
    // line buffer is writable as CreateProcessW requires; the environment block ends in two NULs.
    let created = unsafe {
        CreateProcessW(
            application.as_ptr(),
            command_line.as_mut_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            0,
            CREATE_NO_WINDOW | CREATE_UNICODE_ENVIRONMENT,
            environment.as_ptr().cast(),
            directory
                .as_ref()
                .map_or(std::ptr::null(), |dir| dir.as_ptr()),
            &startup,
            &mut process,
        )
    };
    if created == 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the thread handle is owned here and not used.
    unsafe { CloseHandle(process.thread) };
    Ok(Launcher {
        handle: process.process,
        pid: process.process_id,
    })
}

fn wide(text: &OsStr) -> Vec<u16> {
    text.encode_wide().chain(std::iter::once(0)).collect()
}

/// This process's environment as a `CreateProcessW` block, without the variables that make Claude
/// Code's shells differ from a normal desktop session (`NO_COLOR` greys the UI of anything that
/// runs `claude`).
fn environment_block() -> Vec<u16> {
    let mut block = Vec::new();
    for (name, value) in std::env::vars_os().filter(|(name, _)| !is_scrubbed(name)) {
        block.extend(name.encode_wide());
        block.push(u16::from(b'='));
        block.extend(value.encode_wide());
        block.push(0);
    }
    block.extend([0, 0]);
    block
}

fn is_scrubbed(name: &OsStr) -> bool {
    let upper = name.to_string_lossy().to_ascii_uppercase();
    upper == "NO_COLOR" || upper.starts_with("CLAUDE_CODE_")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::new_id;
    use std::io::Write;
    use std::process::{Child, Command, Stdio};
    use tempfile::TempDir;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    // Real lines from llama-server's log.
    const TG: &str = "0.20.380.380 I slot print_timing: id  0 | task 0 | n_gen =    558, tg =  61.57 t/s, tg_3s =  63.03 t/s";
    const PROMPT_DONE: &str = "0.22.285.303 I slot print_timing: id  0 | task 0 | prompt eval time =     582.84 ms /    35 tokens (   16.65 ms per token,    60.05 tokens per second)";
    const EVAL: &str = "0.22.285.308 I slot print_timing: id  0 | task 0 |        eval time =   10950.86 ms /   700 tokens (   15.67 ms per token,    63.83 tokens per second)";
    const DRAFT: &str = "0.22.285.316 I slot print_timing: id  0 | task 0 | draft acceptance = 0.51012 (  353 accepted /   692 generated), mean len =  2.02";
    const RELEASE: &str = "0.22.285.346 I slot      release: id  0 | task 0 | stop processing: n_tokens = 734, truncated = 0";
    const PROGRESS: &str = "1.37.599.936 I slot print_timing: id  0 | task 0 | prompt processing, n_tokens =    172, progress = 0.98, t =   4.88 s / 35.23 tokens per second";
    const PROGRESS_DONE: &str = "1.37.700.000 I slot print_timing: id  0 | task 0 | prompt processing, n_tokens =    176, progress = 1.00, t =   5.00 s / 35.20 tokens per second";
    const N_CTX: &str = "n_ctx_slot = 131072, kv_unified = 'false'";

    fn parsed(lines: &[&str]) -> (LogStats, Option<u64>) {
        let mut stats = LogStats::default();
        let mut n_ctx = None;
        parse_stats(&lines.join("\n"), &mut stats, &mut n_ctx);
        (stats, n_ctx)
    }

    #[test]
    fn stats_from_each_sample_line() {
        let (s, _) = parsed(&[TG]);
        assert_eq!(
            s,
            LogStats {
                r#gen: Some(61.57),
                ..Default::default()
            }
        );

        // "prompt eval time" must not be read as generation speed.
        let (s, _) = parsed(&[PROMPT_DONE]);
        assert_eq!(
            s,
            LogStats {
                prompt: Some(60.05),
                ..Default::default()
            }
        );

        let (s, _) = parsed(&[EVAL]);
        assert_eq!(
            s,
            LogStats {
                r#gen: Some(63.83),
                ..Default::default()
            }
        );

        let (s, _) = parsed(&[DRAFT]);
        assert_eq!(
            s,
            LogStats {
                draft: Some(0.51012),
                ..Default::default()
            }
        );

        let (s, _) = parsed(&[RELEASE]);
        assert_eq!(
            s,
            LogStats {
                ctx_used: Some(734),
                ..Default::default()
            }
        );

        let (s, n_ctx) = parsed(&[N_CTX]);
        assert_eq!((s, n_ctx), (LogStats::default(), Some(131_072)));

        let (s, _) = parsed(&[PROGRESS]);
        assert_eq!(
            s,
            LogStats {
                prompt: Some(35.23),
                prompt_progress: Some(0.98),
                ..Default::default()
            }
        );
    }

    #[test]
    fn stats_from_a_whole_request_chunk() {
        let (s, n_ctx) = parsed(&[N_CTX, PROGRESS, PROMPT_DONE, TG, EVAL, DRAFT, RELEASE]);
        assert_eq!(n_ctx, Some(131_072));
        assert_eq!(s.prompt, Some(60.05));
        assert_eq!(
            s.prompt_progress, None,
            "the final timing ends the progress"
        );
        assert_eq!(
            s.r#gen,
            Some(63.83),
            "the final speed is later than the live one"
        );
        assert_eq!((s.draft, s.ctx_used), (Some(0.51012), Some(734)));
    }

    #[test]
    fn later_lines_win_and_last_match_wins() {
        // A new request's live speed comes after the previous request's final speed.
        assert_eq!(parsed(&[EVAL, TG]).0.r#gen, Some(61.57));
        // A new prompt after a finished one is in progress again.
        assert_eq!(
            parsed(&[PROMPT_DONE, PROGRESS]).0.prompt_progress,
            Some(0.98)
        );
        assert_eq!(parsed(&[PROMPT_DONE, PROGRESS]).0.prompt, Some(35.23));
        // Progress 1.0 means "read", not "in progress".
        let (s, _) = parsed(&[PROGRESS, PROGRESS_DONE]);
        assert_eq!((s.prompt, s.prompt_progress), (Some(35.20), None));
        // Two matches of one kind: the last one.
        assert_eq!(
            parsed(&[RELEASE, "stop processing: n_tokens = 900, truncated = 0"])
                .0
                .ctx_used,
            Some(900)
        );
    }

    #[test]
    fn stats_persist_across_chunks_and_ignore_noise() {
        let mut stats = LogStats::default();
        let mut n_ctx = None;
        parse_stats(TG, &mut stats, &mut n_ctx);
        parse_stats(
            "srv  log_server_r: request: GET /health 127.0.0.1 200\ntg = nonsense t/s\n",
            &mut stats,
            &mut n_ctx,
        );
        parse_stats(RELEASE, &mut stats, &mut n_ctx);
        assert_eq!(
            (stats.r#gen, stats.ctx_used, n_ctx),
            (Some(61.57), Some(734), None)
        );
    }

    fn sample_catalog() -> Vec<ModelInfo> {
        vec![
            ModelInfo {
                id: "qwen4".into(),
                name: "Qwen4 35B".into(),
                alias: "qwen4-35b-a3b".into(),
                caption: "Best overall · MTP · 128K".into(),
                kind: "bat".into(),
                bat: r"C:\Models\Qwen4\Start-Qwen4.bat".into(),
                bat_args: vec![],
                gen_tps: 67.0,
                prompt_tps: 500.0,
                vram: "fits free VRAM".into(),
                effort_style: "qwen4".into(),
                ..Default::default()
            },
            ModelInfo {
                id: FULL_ID.into(),
                name: "Qwen3.6 35B".into(),
                alias: "qwen3.6-35b-uncensored".into(),
                caption: "Uncensored · 128K".into(),
                kind: "bat".into(),
                bat: r"C:\Models\Qwen36\Start-Qwen36.bat".into(),
                bat_args: vec!["full".into()],
                gen_tps: 49.0,
                prompt_tps: 340.0,
                vram: "8.6 GB".into(),
                effort_style: "thinking".into(),
                ..Default::default()
            },
            ModelInfo {
                id: LITE_ID.into(),
                name: "Qwen3.6 35B Lite".into(),
                alias: "qwen3.6-35b-uncensored".into(),
                caption: "Uses 4 GB VRAM · 128K".into(),
                kind: "bat".into(),
                bat: r"C:\Models\Qwen36\Start-Qwen36.bat".into(),
                bat_args: vec!["4gb".into()],
                gen_tps: 39.0,
                prompt_tps: 300.0,
                vram: "4.0 GB".into(),
                effort_style: "thinking".into(),
                ..Default::default()
            },
            ModelInfo {
                id: "gemma".into(),
                name: "Gemma 4 12B".into(),
                alias: "gemma4-12b-uncensored".into(),
                caption: "Fastest · 128K".into(),
                kind: "bat".into(),
                bat: r"C:\Models\Gemma4\Start-Gemma4.bat".into(),
                bat_args: vec![],
                gen_tps: 146.0,
                prompt_tps: 1500.0,
                vram: "9.8 GB".into(),
                effort_style: "thinking".into(),
                ..Default::default()
            },
        ]
    }

    #[test]
    fn gguf_scanner_finds_models_pairs_mmproj_and_skips_extra_shards() {
        let dir = TempDir::new().unwrap();
        let sub = dir.path().join("Qwen3-VL");
        fs::create_dir(&sub).unwrap();
        fs::write(sub.join("Qwen3-VL-8B-Q4_K_M.gguf"), vec![0u8; 1024]).unwrap();
        fs::write(sub.join("mmproj-Qwen3-VL-F16.gguf"), vec![0u8; 512]).unwrap();
        fs::write(dir.path().join("Llama-3-Q8_0-00001-of-00002.gguf"), vec![0u8; 2048]).unwrap();
        fs::write(dir.path().join("Llama-3-Q8_0-00002-of-00002.gguf"), vec![0u8; 2048]).unwrap();

        let models = scan_gguf_folder(dir.path()).unwrap();
        assert_eq!(models.len(), 2);
        let qwen = models.iter().find(|m| m.name.contains("Qwen3-VL")).unwrap();
        assert!(qwen.mmproj_path.ends_with("mmproj-Qwen3-VL-F16.gguf"));
        assert!(qwen.caption.contains("Vision"));
        assert_eq!(qwen.kind, "gguf");
        let llama = models.iter().find(|m| m.name.contains("Llama-3")).unwrap();
        assert!(llama.mmproj_path.is_empty());
        assert!(llama.caption.contains("Q8"));
    }

    #[test]
    fn catalog_has_the_four_models() {
        let catalog = sample_catalog();
        assert_eq!(catalog.len(), 4);
        assert_eq!(catalog[0].id, "qwen4");
        assert_eq!(catalog[1].bat, catalog[2].bat);
        assert_eq!(catalog[2].name, "Qwen3.6 35B Lite");
    }

    fn cmd(args: &str) -> Vec<String> {
        args.split_whitespace().map(str::to_owned).collect()
    }

    #[test]
    fn alias_maps_to_catalog_ids() {
        let catalog = sample_catalog();
        let id = |alias: &str, args: &str, remembered: Option<&str>| {
            resolve_model(&catalog, alias, &cmd(args), remembered).map(|m| m.id.as_str())
        };
        assert_eq!(id("qwen4-35b-a3b", "", None), Some("qwen4"));
        // Even though the qwen4 command line also has --n-cpu-moe 99.
        assert_eq!(
            id("qwen4-35b-a3b", "llama-server --n-cpu-moe 99", None),
            Some("qwen4")
        );
        assert_eq!(id("gemma4-12b-uncensored", "", None), Some("gemma"));

        let shared = "qwen3.6-35b-uncensored";
        assert_eq!(
            id(
                shared,
                "llama-server -ngl 99 --n-cpu-moe 99 -c 131072",
                None
            ),
            Some("4gb")
        );
        assert_eq!(
            id(
                shared,
                "llama-server -ngl 99 --n-cpu-moe 30 -c 131072",
                None
            ),
            Some("full")
        );
        assert_eq!(
            id(shared, "llama-server --n-cpu-moe 990", None),
            Some("full")
        );
        // Readable command line beats what this app remembers.
        assert_eq!(
            id(shared, "llama-server --n-cpu-moe 30", Some("4gb")),
            Some("full")
        );
        // Unreadable command line (elevated server): the remembered model, else full.
        assert_eq!(id(shared, "", Some("4gb")), Some("4gb"));
        assert_eq!(id(shared, "", Some("full")), Some("full"));
        assert_eq!(id(shared, "", None), Some("full"));
        assert_eq!(id(shared, "", Some("gemma")), Some("full"));
        // Unknown alias.
        assert_eq!(id("something-else", "", Some("qwen4")), None);
    }

    #[test]
    fn props_parsing() {
        let p = |json: &str| parse_props(&serde_json::from_str(json).unwrap());
        assert_eq!(
            p(
                r#"{"default_generation_settings":{"n_ctx":131072},"n_ctx":5,"modalities":{"vision":true}}"#
            ),
            Props {
                n_ctx: Some(131_072),
                vision: true
            }
        );
        assert_eq!(
            p(r#"{"n_ctx":8192}"#),
            Props {
                n_ctx: Some(8192),
                vision: false
            }
        );
        assert_eq!(
            p(r#"{"modalities":{"audio":true}}"#),
            Props {
                n_ctx: None,
                vision: false
            }
        );
        assert_eq!(
            p("{}"),
            Props {
                n_ctx: None,
                vision: false
            }
        );
    }

    #[test]
    fn scrubbed_variables() {
        let scrubbed = |name: &str| is_scrubbed(OsStr::new(name));
        for name in [
            "NO_COLOR",
            "no_color",
            "CLAUDE_CODE_ENTRYPOINT",
            "Claude_Code_X",
        ] {
            assert!(scrubbed(name), "{name}");
        }
        for name in ["PATH", "CLAUDE_CODEX", "CLAUDE", "MY_NO_COLOR"] {
            assert!(!scrubbed(name), "{name}");
        }
    }

    #[test]
    fn environment_block_is_double_nul_terminated_without_scrubbed_names() {
        let block = environment_block();
        assert_eq!(block[block.len() - 2..], [0, 0]);
        let text = String::from_utf16_lossy(&block);
        let entries: Vec<&str> = text.split('\0').filter(|e| !e.is_empty()).collect();
        assert!(
            entries
                .iter()
                .any(|e| e.to_ascii_uppercase().starts_with("PATH="))
        );
        assert!(entries.iter().all(|e| {
            let name = e.split('=').next().unwrap_or_default();
            !is_scrubbed(OsStr::new(name))
        }));
    }

    // ---------- status derivation ----------

    fn scan(pid: Option<u32>, args: &str) -> Scan {
        Scan {
            pid,
            cmd: cmd(args),
        }
    }

    fn ready_probe(alias: &str, n_ctx: Option<u64>, vision: bool) -> Probe {
        Probe {
            ready: true,
            alias: Some(alias.into()),
            props: Some(Props { n_ctx, vision }),
        }
    }

    /// Kills a launcher's whole process chain when dropped.
    struct Chain(u32);

    impl Drop for Chain {
        fn drop(&mut self) {
            kill_pass("no-such-process.exe", Some(self.0), &mut HashSet::new());
        }
    }

    /// A launcher whose script keeps running until the returned guard is dropped.
    fn running_launcher() -> (Chain, Launcher) {
        let (dir, bat) = script_dir("ping -n 60 127.0.0.1 >nul");
        let launcher = spawn_launcher(&bat, &[]).unwrap();
        // The script file stays in use for as long as the chain runs.
        std::mem::forget(dir);
        (Chain(launcher.id()), launcher)
    }

    /// A launcher whose script has already ended.
    fn exited_launcher() -> Launcher {
        let (_dir, bat) = script_dir("exit /b 3");
        let launcher = spawn_launcher(&bat, &[]).unwrap();
        wait_exit(&launcher);
        launcher
    }

    fn wait_exit(launcher: &Launcher) {
        let deadline = Instant::now() + Duration::from_secs(15);
        while !launcher.has_exited() {
            assert!(Instant::now() < deadline, "the launcher never exited");
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    fn launched(model_id: &str, launcher: Launcher) -> Launch {
        Launch {
            model_id: model_id.into(),
            launcher,
            pid: None,
            ready_seen: false,
        }
    }

    #[test]
    fn status_follows_the_polls() {
        let catalog = sample_catalog();
        let mut s = State::new();
        assert_eq!(s.publish(&catalog), None);
        let since = s.status.since;

        s.observe(scan(Some(10), ""), Probe::default());
        let loading = s.publish(&catalog).unwrap();
        assert_eq!(
            (loading.state.as_str(), loading.model_id.clone()),
            ("starting", None)
        );
        assert!(loading.since >= since);

        s.observe(
            scan(Some(10), ""),
            ready_probe("qwen4-35b-a3b", Some(131_072), true),
        );
        let ready = s.publish(&catalog).unwrap();
        assert_eq!(ready.state, "ready");
        assert_eq!(ready.model_id.as_deref(), Some("qwen4"));
        assert_eq!(ready.alias.as_deref(), Some("qwen4-35b-a3b"));
        assert_eq!((ready.n_ctx, ready.vision), (Some(131_072), true));

        // Nothing changed: nothing to announce, `since` untouched.
        s.observe(
            scan(Some(10), ""),
            Probe {
                ready: true,
                ..Probe::default()
            },
        );
        assert_eq!(s.publish(&catalog), None);
        assert_eq!(s.status.since, ready.since);

        s.stopping = true;
        assert_eq!(s.publish(&catalog).unwrap().state, "stopping");
        s.stopping = false;
        s.observe(scan(None, ""), Probe::default());
        let stopped = s.publish(&catalog).unwrap();
        assert_eq!(stopped.state, "stopped");
        assert_eq!(
            (
                stopped.model_id,
                stopped.alias,
                stopped.n_ctx,
                stopped.vision
            ),
            (None, None, None, false)
        );
    }

    #[test]
    fn unknown_alias_is_kept_without_a_model_id() {
        let catalog = sample_catalog();
        let mut s = State::new();
        s.observe(scan(Some(7), ""), ready_probe("mystery-model", None, false));
        let st = s.publish(&catalog).unwrap();
        assert_eq!(
            (st.state.as_str(), st.model_id, st.alias.as_deref()),
            ("ready", None, Some("mystery-model"))
        );
    }

    #[test]
    fn context_size_prefers_props_then_the_log() {
        let catalog = sample_catalog();
        let mut s = State::new();
        s.observe(scan(Some(7), ""), Probe::default());
        s.absorb_log(&LogRead {
            reset: false,
            text: format!("{N_CTX}\n"),
        });
        assert_eq!(s.publish(&catalog).unwrap().n_ctx, Some(131_072));
        s.observe(
            scan(Some(7), ""),
            ready_probe("qwen4-35b-a3b", Some(65_536), false),
        );
        assert_eq!(s.publish(&catalog).unwrap().n_ctx, Some(65_536));
        // Props that carry no size fall back to the log again.
        s.observe(scan(Some(8), ""), ready_probe("qwen4-35b-a3b", None, false));
        assert_eq!(s.publish(&catalog).unwrap().n_ctx, Some(131_072));
    }

    #[test]
    fn log_numbers_only_count_while_a_server_runs() {
        let catalog = sample_catalog();
        let mut s = State::new();
        s.absorb_log(&LogRead {
            reset: false,
            text: format!("{TG}\n{N_CTX}\n"),
        });
        assert_eq!(
            s.publish(&catalog),
            None,
            "an old log says nothing about a stopped server"
        );
        s.observe(
            scan(Some(3), ""),
            ready_probe("gemma4-12b-uncensored", None, false),
        );
        let st = s.publish(&catalog).unwrap();
        assert_eq!(st.stats.r#gen, Some(61.57));
        s.absorb_log(&LogRead {
            reset: true,
            text: String::new(),
        });
        assert_eq!(s.publish(&catalog).unwrap().stats, LogStats::default());
        assert_eq!(s.publish(&catalog), None);
    }

    #[test]
    fn a_new_server_process_restarts_the_log_but_the_first_one_does_not() {
        let mut s = State::new();
        s.observe(scan(Some(5), ""), Probe::default());
        assert!(!s.log_reset, "a server found running at app start");
        s.observe(scan(None, ""), Probe::default());
        assert!(!s.log_reset);
        s.observe(scan(Some(6), ""), Probe::default());
        assert!(s.log_reset);
    }

    #[test]
    fn error_sticks_until_the_process_changes_or_a_new_request() {
        let catalog = sample_catalog();
        let mut s = State::new();
        s.observe(scan(Some(4), ""), ready_probe("qwen4-35b-a3b", None, false));
        s.error = Some("stop refused".into());
        let st = s.publish(&catalog).unwrap();
        assert_eq!(
            (
                st.state.as_str(),
                st.error.as_deref(),
                st.model_id.as_deref()
            ),
            ("error", Some("stop refused"), Some("qwen4"))
        );
        s.observe(scan(Some(4), ""), ready_probe("qwen4-35b-a3b", None, false));
        assert_eq!(s.publish(&catalog), None);
        s.observe(scan(None, ""), Probe::default());
        let st = s.publish(&catalog).unwrap();
        assert_eq!((st.state.as_str(), st.error), ("stopped", None));
    }

    #[test]
    fn a_launched_server_is_starting_until_the_launcher_gives_up() {
        let catalog = sample_catalog();
        let (_chain, launcher) = running_launcher();
        let mut s = State::new();
        s.launch = Some(launched("gemma", launcher));

        // The batch file is still running but llama-server is not there yet.
        s.observe(scan(None, ""), Probe::default());
        let st = s.publish(&catalog).unwrap();
        assert_eq!(
            (
                st.state.as_str(),
                st.model_id.as_deref(),
                st.alias.as_deref()
            ),
            ("starting", Some("gemma"), Some("gemma4-12b-uncensored"))
        );

        // llama-server appears and loads.
        s.observe(scan(Some(21), ""), Probe::default());
        assert_eq!(s.publish(&catalog), None);
        assert_eq!(s.launch.as_ref().unwrap().pid, Some(21));

        // Ready: the server's own alias now drives the identity.
        s.observe(
            scan(Some(21), "--alias gemma4-12b-uncensored"),
            ready_probe("gemma4-12b-uncensored", Some(32_768), false),
        );
        assert_eq!(
            s.publish(&catalog).unwrap().model_id.as_deref(),
            Some("gemma")
        );
        assert!(s.launch.as_ref().unwrap().ready_seen);

        // It went away and the launcher is still winding down: stopped, not an error.
        s.observe(scan(None, ""), Probe::default());
        let st = s.publish(&catalog).unwrap();
        assert_eq!((st.state.as_str(), st.error), ("stopped", None));
        assert!(s.launch.is_none());
    }

    #[test]
    fn launcher_that_dies_before_the_server_is_ready_is_an_error() {
        let catalog = sample_catalog();
        let mut s = State::new();
        s.launch = Some(launched("qwen4", exited_launcher()));
        s.observe(scan(None, ""), Probe::default());
        let st = s.publish(&catalog).unwrap();
        assert_eq!(st.state, "error");
        assert!(
            st.error.as_deref().unwrap().contains("before it was ready"),
            "{st:?}"
        );
        assert!(s.launch.is_none());

        // The same, but llama-server started and loaded before it died.
        let mut s = State::new();
        s.launch = Some(launched("qwen4", exited_launcher()));
        s.observe(scan(Some(8), ""), Probe::default());
        s.observe(scan(None, ""), Probe::default());
        assert_eq!(s.publish(&catalog).unwrap().state, "error");

        // A stop in progress is not a failed launch.
        let mut s = State::new();
        s.launch = Some(launched("qwen4", exited_launcher()));
        s.stopping = true;
        s.observe(scan(None, ""), Probe::default());
        assert!(s.error.is_none() && s.launch.is_some());
    }

    #[test]
    fn this_apps_server_is_remembered_when_its_command_line_is_unreadable() {
        let catalog = sample_catalog();
        let shared = "qwen3.6-35b-uncensored";
        let (_chain, launcher) = running_launcher();
        let mut s = State::new();
        s.launch = Some(launched("4gb", launcher));
        s.observe(scan(Some(30), ""), ready_probe(shared, None, false));
        assert_eq!(
            s.publish(&catalog).unwrap().model_id.as_deref(),
            Some("4gb")
        );

        // The same alias under a different process is not the server this app started.
        s.observe(scan(Some(31), ""), ready_probe(shared, None, false));
        assert_eq!(
            s.publish(&catalog).unwrap().model_id.as_deref(),
            Some("full")
        );
    }

    #[test]
    fn idle_stop_countdown() {
        let catalog = sample_catalog();
        let mut s = State::new();
        s.idle_minutes = 15;
        s.observe(scan(Some(2), ""), ready_probe("qwen4-35b-a3b", None, false));
        assert_eq!(s.publish(&catalog).unwrap().state, "ready");
        let t0 = s.last_activity;
        let at = |secs: u64| t0 + Duration::from_secs(secs);
        let left = |s: &State, secs: u64| s.build("ready", &catalog, at(secs)).idle_stop_in;

        assert_eq!(left(&s, 0), None);
        assert_eq!(
            left(&s, 10 * 60),
            None,
            "5 minutes left is not yet 'under 5'"
        );
        assert_eq!(left(&s, 10 * 60 + 1), Some(5));
        assert_eq!(left(&s, 11 * 60 + 30), Some(4));
        assert_eq!(left(&s, 14 * 60), Some(1));
        assert_eq!(left(&s, 14 * 60 + 59), Some(1));
        assert_eq!(left(&s, 15 * 60), Some(0));
        assert!(!s.idle_expired(at(15 * 60 - 1)));
        assert!(s.idle_expired(at(15 * 60)));
        assert!(s.idle_expired(at(20 * 60)));

        s.busy = true;
        assert_eq!(
            (left(&s, 14 * 60), s.idle_expired(at(30 * 60))),
            (None, false)
        );
        s.busy = false;
        s.idle_minutes = 0;
        assert_eq!(
            (left(&s, 14 * 60), s.idle_expired(at(30 * 60))),
            (None, false)
        );
        s.idle_minutes = 15;
        // Only a ready server is stopped for idleness.
        assert_eq!(
            s.build("starting", &catalog, at(14 * 60)).idle_stop_in,
            None
        );
        s.stopping = true;
        s.publish(&catalog);
        assert!(!s.idle_expired(at(30 * 60)));
    }

    #[test]
    fn activity_resets_the_countdown() {
        let catalog = sample_catalog();
        let mut s = State::new();
        s.idle_minutes = 5;
        s.observe(scan(Some(2), ""), ready_probe("qwen4-35b-a3b", None, false));
        s.publish(&catalog);
        let before = s.last_activity;
        s.absorb_log(&LogRead {
            reset: false,
            text: "something happened\n".into(),
        });
        assert!(s.last_activity >= before);
        let after_log = s.last_activity;
        s.absorb_log(&LogRead {
            reset: false,
            text: String::new(),
        });
        assert_eq!(s.last_activity, after_log, "an empty read is not activity");
    }

    // ---------- log tail ----------

    fn append(path: &Path, text: &str) {
        let mut file = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .unwrap();
        file.write_all(text.as_bytes()).unwrap();
    }

    #[test]
    fn log_tail_reads_whole_new_lines_only() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("llama-server.log");
        let mut tail = LogTail::new(path.clone());

        let read = tail.poll(false);
        assert!(
            (read.reset, read.text.as_str()) == (false, ""),
            "no file yet"
        );

        append(&path, "first\nsecond\nthi");
        let read = tail.poll(false);
        assert_eq!((read.reset, read.text.as_str()), (false, "first\nsecond\n"));
        assert_eq!(tail.poll(false).text, "", "nothing new");

        append(&path, "rd\nfourth\n");
        assert_eq!(tail.poll(false).text, "third\nfourth\n");
        assert_eq!(tail.poll(false).text, "");
    }

    #[test]
    fn log_tail_restarts_when_the_file_is_overwritten_or_forced() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("llama-server.log");
        let mut tail = LogTail::new(path.clone());
        append(&path, "old server line one\nold server line two\n");
        assert_eq!(tail.poll(false).text.lines().count(), 2);

        fs::write(&path, "new\n").unwrap();
        let read = tail.poll(false);
        assert_eq!((read.reset, read.text.as_str()), (true, "new\n"));
        assert_eq!(tail.poll(false).text, "");

        // Same-size or longer replacement is only noticed when told.
        fs::write(&path, "new two\n").unwrap();
        let read = tail.poll(true);
        assert_eq!((read.reset, read.text.as_str()), (true, "new two\n"));

        // The file disappeared (and a shorter one may come back).
        fs::remove_file(&path).unwrap();
        let read = tail.poll(false);
        assert_eq!((read.reset, read.text.as_str()), (true, ""));
        append(&path, "back\n");
        assert_eq!(tail.poll(false).text, "back\n");
    }

    #[test]
    fn log_tail_starts_a_huge_log_at_its_last_200_kb() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("llama-server.log");
        let line = "0.00.000.000 I a log line of a fixed length, number ";
        let text: String = (0..20_000).map(|n| format!("{line}{n:06}\n")).collect();
        assert!(text.len() as u64 > 3 * MAX_LOG_CHUNK);
        fs::write(&path, &text).unwrap();

        let mut tail = LogTail::new(path.clone());
        let read = tail.poll(false);
        assert!(read.text.len() as u64 <= MAX_LOG_CHUNK);
        assert!(read.text.len() as u64 > MAX_LOG_CHUNK - 100);
        assert!(read.text.starts_with(line), "starts on a line boundary");
        assert!(read.text.ends_with("019999\n"));
        assert!(text.ends_with(&read.text));
        assert_eq!(tail.poll(false).text, "");

        // The same through the on-demand tail.
        let shown = read_log_tail(&path, 1000);
        assert!(shown.len() <= 1000 && shown.starts_with(line) && shown.ends_with("019999\n"));
        assert_eq!(read_log_tail(&path, 10 * text.len() as u64), text);
        assert_eq!(read_log_tail(&dir.path().join("missing.log"), 100), "");
    }

    #[test]
    fn log_tail_survives_multibyte_text_and_a_split_character() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("llama-server.log");
        let mut tail = LogTail::new(path.clone());
        let bytes = "héllo wörld ✓\n".as_bytes();
        // The writer is caught half way through a multi-byte character.
        fs::write(&path, &bytes[..2]).unwrap();
        assert_eq!(tail.poll(false).text, "");
        fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap()
            .write_all(&bytes[2..])
            .unwrap();
        assert_eq!(tail.poll(false).text, "héllo wörld ✓\n");
    }

    // ---------- processes ----------

    /// A harmless long-running process under a name no other process has.
    struct Decoy {
        child: Child,
        name: String,
        _dir: TempDir,
    }

    impl Decoy {
        fn start() -> Decoy {
            let dir = TempDir::new().unwrap();
            let name = format!("llamatest{}.exe", new_id());
            let ping = Path::new(&std::env::var("SystemRoot").unwrap()).join(r"System32\ping.exe");
            let exe = dir.path().join(&name);
            fs::copy(ping, &exe).unwrap();
            let child = Command::new(&exe)
                .args(["-n", "60", "127.0.0.1"])
                .stdout(Stdio::null())
                .spawn()
                .unwrap();
            Decoy {
                child,
                name,
                _dir: dir,
            }
        }
    }

    impl Drop for Decoy {
        fn drop(&mut self) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }

    #[test]
    fn scan_finds_a_process_by_name_with_its_command_line() {
        let decoy = Decoy::start();
        let scan = scan_processes(&decoy.name.to_uppercase());
        assert_eq!(scan.pid, Some(decoy.child.id()));
        assert_eq!(&scan.cmd[1..], ["-n", "60", "127.0.0.1"]);
        assert!(scan_processes("no-such-process.exe").pid.is_none());
    }

    #[test]
    fn kill_pass_kills_by_name_and_reports_when_gone() {
        let mut decoy = Decoy::start();
        let mut killed = HashSet::new();
        let pass = kill_pass(&decoy.name, None, &mut killed);
        assert_eq!((pass.alive, pass.denied), (1, false));
        assert_eq!(killed.len(), 1);
        decoy.child.wait().unwrap();

        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let pass = kill_pass(&decoy.name, None, &mut killed);
            assert!(!pass.denied);
            if pass.alive == 0 {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "process still listed after being killed"
            );
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    #[test]
    fn kill_pass_reports_access_denied() {
        // The "System" process (PID 4) cannot be terminated by anyone, administrators included.
        let mut killed = HashSet::new();
        let pass = kill_pass("System", None, &mut killed);
        assert_eq!((pass.alive, pass.denied), (1, true));
    }

    /// Writes a launcher script in a folder with a space in its name.
    fn script_dir(body: &str) -> (TempDir, PathBuf) {
        let dir = TempDir::new().unwrap();
        let folder = dir.path().join("with space");
        fs::create_dir(&folder).unwrap();
        let bat = folder.join("Start Test.bat");
        fs::write(&bat, format!("@echo off\r\n{body}\r\n")).unwrap();
        (dir, bat)
    }

    fn wait_for(path: &Path) -> String {
        let deadline = Instant::now() + Duration::from_secs(15);
        while Instant::now() < deadline {
            if let Ok(text) = fs::read_to_string(path)
                && !text.is_empty()
            {
                return text;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        panic!("{} was never written", path.display());
    }

    #[test]
    fn launcher_runs_the_bat_headless_with_its_arguments_in_its_folder() {
        let (_dir, bat) = script_dir(r#"echo %~1 %~2>"%~dp0args.txt"& cd>"%~dp0cwd.txt""#);
        let folder = bat.parent().unwrap().to_owned();
        let launcher = spawn_launcher(&bat, &["full".into(), "again".into()]).unwrap();
        assert_eq!(wait_for(&folder.join("args.txt")).trim(), "full again");
        assert_eq!(
            wait_for(&folder.join("cwd.txt")).trim(),
            folder.to_str().unwrap().trim_start_matches(r"\\?\")
        );
        wait_exit(&launcher);

        let (_dir, bat) = script_dir(r#"echo none>"%~dp0done.txt""#);
        let launcher = spawn_launcher(&bat, &[]).unwrap();
        assert_eq!(
            wait_for(&bat.parent().unwrap().join("done.txt")).trim(),
            "none"
        );
        wait_exit(&launcher);
    }

    #[test]
    fn kill_pass_takes_down_the_whole_launcher_chain() {
        let decoy = Decoy::start();
        let (_dir, bat) = script_dir(&format!(
            r#""{}" -n 60 127.0.0.1"#,
            decoy._dir.path().join(&decoy.name).display()
        ));
        let launcher = spawn_launcher(&bat, &[]).unwrap();
        // The chain's own copy of the decoy: wait until cmd has started it (two with that name).
        let deadline = Instant::now() + Duration::from_secs(10);
        let procs = loop {
            let procs = snapshot_processes();
            if matching_pids(&procs, &decoy.name).len() == 2 {
                break procs;
            }
            assert!(
                Instant::now() < deadline,
                "the launcher never started its program"
            );
            std::thread::sleep(Duration::from_millis(100));
        };
        let tree = process_tree(&procs, launcher.id());
        assert!(tree.len() >= 3, "conhost, cmd and the program: {tree:?}");

        // Kill only the chain (no name match): the loose decoy must survive.
        let mut killed = HashSet::new();
        kill_pass("no-such-process.exe", Some(launcher.id()), &mut killed);
        wait_exit(&launcher);
        let deadline = Instant::now() + Duration::from_secs(10);
        let procs = loop {
            let procs = snapshot_processes();
            if matching_pids(&procs, &decoy.name).len() == 1 {
                break procs;
            }
            assert!(Instant::now() < deadline, "the chain's program survived");
            std::thread::sleep(Duration::from_millis(100));
        };
        assert_eq!(matching_pids(&procs, &decoy.name), [decoy.child.id()]);
    }

    // ---------- HTTP and events ----------

    /// A tiny HTTP server answering fixed JSON per path (404 for the rest).
    async fn fake_server(routes: &'static [(&'static str, u16, &'static str)]) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 4096];
                    let n = socket.read(&mut buf).await.unwrap_or(0);
                    let request = String::from_utf8_lossy(&buf[..n]).into_owned();
                    let path = request.split_whitespace().nth(1).unwrap_or("");
                    let (code, body) = routes
                        .iter()
                        .find(|r| r.0 == path)
                        .map_or((404, "{}"), |r| (r.1, r.2));
                    let reply = format!(
                        "HTTP/1.1 {code} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = socket.write_all(reply.as_bytes()).await;
                    let _ = socket.shutdown().await;
                });
            }
        });
        format!("http://{addr}")
    }

    fn control(base_url: String) -> (Arc<ServerControl>, Arc<Mutex<Vec<ServerEvent>>>) {
        let events = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&events);
        let emit: Emit = Arc::new(move |event| lock(&sink).push(event));
        let cfg = ServerConfig {
            base_url,
            log_path: PathBuf::new(),
            ..Default::default()
        };
        (ServerControl::new(cfg, sample_catalog(), emit), events)
    }

    #[tokio::test]
    async fn probe_reads_health_models_and_props() {
        static READY: [(&str, u16, &str); 3] = [
            ("/health", 200, r#"{"status":"ok"}"#),
            (
                "/v1/models",
                200,
                r#"{"object":"list","data":[{"id":"qwen4-35b-a3b","object":"model"}]}"#,
            ),
            (
                "/props",
                200,
                r#"{"default_generation_settings":{"n_ctx":131072},"modalities":{"vision":false}}"#,
            ),
        ];
        let (ctl, _) = control(fake_server(&READY).await);
        let probe = ctl.probe(true, true).await;
        assert!(probe.ready);
        assert_eq!(probe.alias.as_deref(), Some("qwen4-35b-a3b"));
        assert_eq!(
            probe.props,
            Some(Props {
                n_ctx: Some(131_072),
                vision: false
            })
        );

        // Only what is asked for is fetched.
        let probe = ctl.probe(false, false).await;
        assert!(probe.ready && probe.alias.is_none() && probe.props.is_none());
    }

    #[tokio::test]
    async fn probe_treats_loading_and_unreachable_as_not_ready() {
        static LOADING: [(&str, u16, &str); 1] = [(
            "/health",
            503,
            r#"{"error":{"code":503,"message":"Loading model","type":"unavailable_error"}}"#,
        )];
        let (ctl, _) = control(fake_server(&LOADING).await);
        let probe = ctl.probe(true, true).await;
        assert!(!probe.ready && probe.alias.is_none() && probe.props.is_none());

        static NOT_OK: [(&str, u16, &str); 1] = [("/health", 200, r#"{"status":"loading"}"#)];
        let (ctl, _) = control(fake_server(&NOT_OK).await);
        assert!(!ctl.probe(false, false).await.ready);

        // Nothing listening (a port that was just closed).
        let closed = {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            format!("http://{}", listener.local_addr().unwrap())
        };
        let (ctl, _) = control(closed);
        assert!(!ctl.probe(true, true).await.ready);
    }

    #[tokio::test]
    async fn status_events_are_sent_only_when_the_status_changes() {
        let (ctl, events) = control("http://127.0.0.1:1".into());
        let statuses = || -> Vec<ServerStatus> {
            lock(&events)
                .iter()
                .filter_map(|e| match e {
                    ServerEvent::Status(s) => Some(s.clone()),
                    ServerEvent::Log { .. } => None,
                })
                .collect()
        };
        assert_eq!(ctl.status().state, "stopped");
        ctl.touch();
        ctl.set_busy(false);
        ctl.set_idle_minutes(15);
        assert!(statuses().is_empty());

        let failed = ctl.fail::<()>("The start script is missing: x".into());
        assert!(failed.is_err());
        let seen = statuses();
        assert_eq!(seen.len(), 1);
        assert_eq!(
            (seen[0].state.as_str(), seen[0].error.as_deref()),
            ("error", Some("The start script is missing: x"))
        );
        assert_eq!(ctl.status(), seen[0]);
        let _ = ctl.fail::<()>("The start script is missing: x".into());
        assert_eq!(statuses().len(), 1, "the same status twice is one event");
    }

    #[tokio::test]
    async fn unknown_model_is_rejected_without_side_effects() {
        let (ctl, events) = control("http://127.0.0.1:1".into());
        assert!(
            ctl.start("nope")
                .await
                .unwrap_err()
                .to_string()
                .contains("unknown model")
        );
        assert!(
            ctl.ensure_running("nope", Duration::from_secs(1))
                .await
                .is_err()
        );
        assert!(lock(&events).is_empty());
    }

    #[tokio::test]
    async fn the_log_loop_emits_chunks_and_stats() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("llama-server.log");
        let events = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&events);
        let emit: Emit = Arc::new(move |event| lock(&sink).push(event));
        let ctl = ServerControl::new(
            ServerConfig {
                base_url: "http://127.0.0.1:1".into(),
                log_path: path.clone(),
                ..Default::default()
            },
            sample_catalog(),
            emit,
        );
        // As if a server were running.
        ctl.update(|s| s.pid = Some(1));

        append(&path, &format!("{N_CTX}\n{TG}\n"));
        ctl.tail_log();
        let status = ctl.status();
        assert_eq!(
            (status.stats.r#gen, status.n_ctx),
            (Some(61.57), Some(131_072))
        );
        let chunks: Vec<String> = lock(&events)
            .iter()
            .filter_map(|e| match e {
                ServerEvent::Log { text } => Some(text.clone()),
                ServerEvent::Status(_) => None,
            })
            .collect();
        assert_eq!(chunks, [format!("{N_CTX}\n{TG}\n")]);
        assert_eq!(ctl.log_tail(10_000), format!("{N_CTX}\n{TG}\n"));
    }

    // ---------- the real server ----------

    /// Leaves the PC without a llama-server, even when the live test fails half way.
    struct KillLlamaOnDrop;

    impl Drop for KillLlamaOnDrop {
        fn drop(&mut self) {
            let mut killed = HashSet::new();
            for _ in 0..60 {
                if kill_pass(LLAMA_EXE, None, &mut killed).alive == 0 {
                    break;
                }
                std::thread::sleep(Duration::from_millis(500));
            }
        }
    }

    /// Starts the real Qwen4 server (about 12 GB of VRAM, up to two minutes), checks the status, and
    /// stops it again. Run with: cargo test live_ -- --ignored --nocapture
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    #[ignore = "starts the real llama-server"]
    async fn live_start_wait_ready_and_stop_qwen4() {
        let _cleanup = KillLlamaOnDrop;
        let log_path = std::env::var("LUMEN_LIVE_LOG")
            .map(PathBuf::from)
            .unwrap_or_else(|_| std::env::temp_dir().join("lumen-live.log"));
        let events = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&events);
        let emit: Emit = Arc::new(move |event| lock(&sink).push(event));
        let ctl = ServerControl::new(
            ServerConfig {
                base_url: "http://127.0.0.1:8080".into(),
                log_path: log_path.clone(),
                ..Default::default()
            },
            sample_catalog(),
            emit,
        );
        ctl.spawn_tasks();
        tokio::time::sleep(Duration::from_secs(3)).await;
        assert_eq!(
            ctl.status().state,
            "stopped",
            "a llama-server was already running"
        );

        let started = Instant::now();
        let status = ctl.start("qwen4").await.unwrap();
        println!("start returned after {:?}: {status:?}", started.elapsed());
        assert_eq!(status.state, "starting");
        assert_eq!(status.model_id.as_deref(), Some("qwen4"));

        let status = ctl
            .ensure_running("qwen4", Duration::from_secs(150))
            .await
            .unwrap();
        println!("ready after {:?}: {status:?}", started.elapsed());
        assert_eq!(status.state, "ready");
        assert_eq!(status.model_id.as_deref(), Some("qwen4"));
        assert_eq!(status.alias.as_deref(), Some("qwen4-35b-a3b"));
        assert_eq!(status.n_ctx, Some(131_072));

        // Already ready: returns at once, and a second start is a no-op.
        let again = Instant::now();
        ctl.ensure_running("qwen4", Duration::from_secs(5))
            .await
            .unwrap();
        assert_eq!(ctl.start("qwen4").await.unwrap().state, "ready");
        assert!(again.elapsed() < Duration::from_secs(5));

        // The log was followed, and polling an idle server does not write to it.
        let log = ctl.log_tail(100_000);
        assert!(log.contains("model loaded"), "{log}");
        let before = fs::metadata(&log_path).unwrap().len();
        tokio::time::sleep(Duration::from_secs(8)).await;
        assert_eq!(
            fs::metadata(&log_path).unwrap().len(),
            before,
            "our polling shows up in the log"
        );

        let stopped = ctl.stop().await.unwrap();
        println!("stopped after {:?}: {stopped:?}", started.elapsed());
        assert_eq!(stopped.state, "stopped");
        assert_eq!(stopped.model_id, None);
        assert!(scan_processes(LLAMA_EXE).pid.is_none());

        let states: Vec<String> = lock(&events)
            .iter()
            .filter_map(|e| match e {
                ServerEvent::Status(s) => Some(s.state.clone()),
                ServerEvent::Log { .. } => None,
            })
            .collect();
        println!("state sequence: {states:?}");
        let mut order = states.clone();
        order.dedup();
        assert_eq!(
            order,
            ["starting", "ready", "stopping", "stopped"],
            "{states:?}"
        );
        assert!(
            lock(&events)
                .iter()
                .any(|e| matches!(e, ServerEvent::Log { .. }))
        );
    }
}
