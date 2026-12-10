//! MCP host: runs the user's MCP servers (stdio and streamable HTTP) and serves their tools to the model.
//!
//! Spawning and timers use `tokio::spawn`, so the async entry points must be called from a tokio runtime.
use std::collections::{BTreeMap, HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::process::{ExitStatus, Stdio};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::{Duration, Instant};
use std::{fs, io};

use anyhow::{Context, Result, anyhow, bail};
use reqwest::Url;
use reqwest::header::{HeaderName, HeaderValue};
use rmcp::model::{
    CallToolRequestParams, CallToolResult, ClientCapabilities, ClientConfig, ContentBlock,
    Implementation, JsonObject, ResourceContents,
};
use rmcp::service::{ClientInitializeError, NotificationContext, Peer, RoleClient, RunningService};
use rmcp::transport::streamable_http_client::StreamableHttpClientTransportConfig;
use rmcp::transport::{IntoTransport, StreamableHttpClientTransport};
use rmcp::{ClientHandler, ServiceError, ServiceExt};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Value, json};
use tokio::io::AsyncReadExt;
use tokio::process::{Child, ChildStderr, ChildStdin, ChildStdout, Command};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use crate::model::{
    ImagePart, ImportResult, McpServerConfig, McpServerView, McpToolView, ResolvedTool, ToolOutput,
};

/// Receives the full server list after every change of status, tools or config.
pub type Emit = Arc<dyn Fn(Vec<McpServerView>) + Send + Sync>;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(45);
const DEFAULT_CALL_TIMEOUT: Duration = Duration::from_secs(120);
const RECONNECT_DELAY: Duration = Duration::from_secs(2);
/// How long a server gets to exit by itself once its stdin is closed.
const EXIT_GRACE: Duration = Duration::from_secs(3);
const TEARDOWN_TIMEOUT: Duration = Duration::from_secs(10);
/// A reconnected server that stops again sooner than this is not retried a second time.
const STABLE_AFTER: Duration = Duration::from_secs(30);
const MAX_FN_NAME: usize = 64;
const MAX_DESCRIPTION_CHARS: usize = 1024;
const MAX_OUTPUT_CHARS: usize = 60_000;
const STDERR_TAIL_BYTES: usize = 4096;
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Tools whose names match any of these (case-insensitive substring) ask before they run.
const ASK_WORDS: &[&str] = &[
    "export",
    "delete",
    "remove",
    "trash",
    "kill",
    "exec",
    "execute",
    "run_python",
    "run_code",
    "shell",
    "write",
    "send",
    "publish",
    "upload",
    "save",
];

/// Extensions CreateProcess can launch (`.bat`/`.cmd` through cmd.exe).
const LAUNCHABLE: [&str; 4] = ["com", "exe", "bat", "cmd"];

// ---------- host ----------

pub struct McpHost {
    config_path: PathBuf,
    emit: Emit,
    /// Held while a snapshot is taken and delivered, so listeners never see an older list after a newer one.
    emit_lock: Mutex<()>,
    state: Mutex<State>,
}

struct State {
    servers: BTreeMap<String, Entry>,
    closed: bool,
}

struct Entry {
    config: McpServerConfig,
    status: Status,
    error: Option<String>,
    tools: Vec<RawTool>,
    tail: Arc<Tail>,
    /// Bumped whenever the connection is replaced or dropped; stale tasks compare it and stand down.
    generation: u64,
    /// Cancels the connect task and the connection of the current generation.
    token: CancellationToken,
    task: Option<JoinHandle<()>>,
    conn: Option<Conn>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Status {
    Off,
    Connecting,
    Ready,
    Error,
}

impl Status {
    fn as_str(self) -> &'static str {
        match self {
            Status::Off => "off",
            Status::Connecting => "connecting",
            Status::Ready => "ready",
            Status::Error => "error",
        }
    }
}

struct RawTool {
    name: String,
    description: String,
    input_schema: Value,
}

struct Conn {
    peer: Peer<RoleClient>,
    watcher: JoinHandle<()>,
}

/// What a replaced or removed entry leaves behind; `finish` waits until it is really gone.
struct Teardown {
    task: Option<JoinHandle<()>>,
    conn: Option<Conn>,
}

impl Teardown {
    async fn finish(self) {
        if let Some(task) = self.task {
            let _ = tokio::time::timeout(TEARDOWN_TIMEOUT, task).await;
        }
        if let Some(conn) = self.conn {
            let _ = tokio::time::timeout(TEARDOWN_TIMEOUT, conn.watcher).await;
        }
    }
}

struct Attempt {
    generation: u64,
    token: CancellationToken,
    /// True when this attempt replaces a connection that died.
    reconnect: bool,
}

impl Entry {
    fn new(config: McpServerConfig) -> Self {
        Entry {
            config,
            status: Status::Off,
            error: None,
            tools: Vec::new(),
            tail: Arc::default(),
            generation: 0,
            token: CancellationToken::new(),
            task: None,
            conn: None,
        }
    }

    /// Cancels everything running for this entry and leaves it switched off.
    fn teardown(&mut self) -> Teardown {
        self.token.cancel();
        self.generation += 1;
        self.status = Status::Off;
        self.error = None;
        self.tools.clear();
        Teardown {
            task: self.task.take(),
            conn: self.conn.take(),
        }
    }

    fn view(&self, name: &str) -> McpServerView {
        let on = self.config.enabled;
        McpServerView {
            name: name.to_owned(),
            config: self.config.clone(),
            status: if on { self.status } else { Status::Off }
                .as_str()
                .to_owned(),
            error: if on { self.error.clone() } else { None },
            tools: self
                .tools
                .iter()
                .map(|t| McpToolView {
                    name: t.name.clone(),
                    description: t.description.clone(),
                    input_schema: t.input_schema.clone(),
                    policy: policy_for(&self.config, &t.name),
                })
                .collect(),
            stderr_tail: self.tail.text(),
        }
    }
}

struct ToolRef<'a> {
    fn_name: String,
    server: &'a str,
    entry: &'a Entry,
    tool: &'a RawTool,
}

impl State {
    fn views(&self) -> Vec<McpServerView> {
        self.servers.iter().map(|(n, e)| e.view(n)).collect()
    }

    /// Every tool of every server with its model-facing function name.
    fn tool_table(&self) -> Vec<ToolRef<'_>> {
        let flat: Vec<(&str, &Entry, &RawTool)> = self
            .servers
            .iter()
            .flat_map(|(n, e)| e.tools.iter().map(move |t| (n.as_str(), e, t)))
            .collect();
        let pairs: Vec<(&str, &str)> = flat.iter().map(|(s, _, t)| (*s, t.name.as_str())).collect();
        fn_names(&pairs)
            .into_iter()
            .zip(flat)
            .map(|(fn_name, (server, entry, tool))| ToolRef {
                fn_name,
                server,
                entry,
                tool,
            })
            .collect()
    }

    /// Starts a fresh connection attempt for `name`, first dropping whatever it had.
    /// `lost` is set when the previous connection died: the attempt waits, then retries once.
    fn launch(&mut self, host: &Arc<McpHost>, name: &str, lost: Option<String>) {
        if self.closed {
            return;
        }
        let Some(entry) = self.servers.get_mut(name) else {
            return;
        };
        let old = entry.teardown();
        entry.token = CancellationToken::new();
        entry.status = Status::Connecting;
        if lost.is_none() {
            entry.tail.clear();
        }
        let attempt = Attempt {
            generation: entry.generation,
            token: entry.token.clone(),
            reconnect: lost.is_some(),
        };
        entry.task = Some(tokio::spawn(Arc::clone(host).run_attempt(
            name.to_owned(),
            attempt,
            old,
            lost,
        )));
    }
}

impl McpHost {
    /// Loads the config (a missing file means no servers); nothing is connected until `start`.
    pub fn new(config_path: PathBuf, emit: Emit) -> Arc<Self> {
        let servers = load_config(&config_path)
            .into_iter()
            .map(|(name, cfg)| (name, Entry::new(cfg)))
            .collect();
        Arc::new(McpHost {
            config_path,
            emit,
            emit_lock: Mutex::new(()),
            state: Mutex::new(State {
                servers,
                closed: false,
            }),
        })
    }

    /// Connects every enabled server in the background and returns at once.
    pub async fn start(self: &Arc<Self>) {
        {
            let mut st = lock(&self.state);
            let names: Vec<String> = st
                .servers
                .iter()
                .filter(|(_, e)| e.config.enabled)
                .map(|(n, _)| n.clone())
                .collect();
            for name in names {
                st.launch(self, &name, None);
            }
        }
        self.emit();
    }

    pub fn list(&self) -> Vec<McpServerView> {
        lock(&self.state).views()
    }

    /// OpenAI-style tool definitions for ready, enabled servers (minus `exclude_servers`), skipping tools set to "off".
    pub fn tools_for_model(&self, exclude_servers: &[String]) -> Vec<Value> {
        let st = lock(&self.state);
        st.tool_table()
            .into_iter()
            .filter(|t| {
                t.entry.config.enabled
                    && t.entry.status == Status::Ready
                    && !exclude_servers.iter().any(|s| s == t.server)
                    && policy_for(&t.entry.config, &t.tool.name) != "off"
            })
            .map(|t| {
                json!({
                    "type": "function",
                    "function": {
                        "name": t.fn_name,
                        "description": t.tool.description,
                        "parameters": t.tool.input_schema,
                    }
                })
            })
            .collect()
    }

    /// Maps a function name sent to the model back to its server and tool.
    pub fn resolve(&self, fn_name: &str) -> Option<ResolvedTool> {
        let st = lock(&self.state);
        st.tool_table()
            .into_iter()
            .find(|t| t.fn_name == fn_name)
            .map(|t| ResolvedTool {
                server: t.server.to_owned(),
                tool: t.tool.name.clone(),
                policy: policy_for(&t.entry.config, &t.tool.name),
            })
    }

    pub async fn call_tool(
        &self,
        fn_name: &str,
        args: Value,
        cancel: CancellationToken,
    ) -> Result<ToolOutput> {
        let (peer, server, tool, timeout) = {
            let st = lock(&self.state);
            let target = st
                .tool_table()
                .into_iter()
                .find(|t| t.fn_name == fn_name)
                .ok_or_else(|| anyhow!("unknown tool '{fn_name}'"))?;
            let entry = target.entry;
            if policy_for(&entry.config, &target.tool.name) == "off" {
                bail!("tool '{}' is switched off", target.tool.name);
            }
            let peer = match &entry.conn {
                Some(conn) if entry.config.enabled && entry.status == Status::Ready => {
                    conn.peer.clone()
                }
                _ => bail!(
                    "MCP server '{}' is not connected ({})",
                    target.server,
                    entry.status.as_str()
                ),
            };
            let timeout = entry
                .config
                .timeout_ms
                .filter(|ms| *ms > 0)
                .map_or(DEFAULT_CALL_TIMEOUT, Duration::from_millis);
            (
                peer,
                target.server.to_owned(),
                target.tool.name.clone(),
                timeout,
            )
        };

        let mut params = CallToolRequestParams::new(tool.clone());
        match args {
            Value::Object(map) => params = params.with_arguments(map),
            Value::Null => {}
            _ => bail!("tool arguments must be a JSON object"),
        }

        let started = Instant::now();
        // Dropping the request future makes rmcp send notifications/cancelled to the server.
        let outcome = tokio::select! {
            biased;
            _ = cancel.cancelled() => bail!("cancelled"),
            r = tokio::time::timeout(timeout, peer.call_tool(params)) => r,
        };
        let result = match outcome {
            Err(_) => bail!(
                "'{tool}' on '{server}' timed out after {}",
                seconds_text(timeout)
            ),
            Ok(Ok(result)) => result,
            // The server answered with a protocol error: report it to the model like a failed tool.
            Ok(Err(ServiceError::McpError(e))) => {
                return Ok(ToolOutput {
                    text: e.message.to_string(),
                    images: Vec::new(),
                    is_error: true,
                    ms: millis(started.elapsed()),
                });
            }
            Ok(Err(ServiceError::TransportClosed)) => {
                bail!("MCP server '{server}' closed the connection during '{tool}'")
            }
            Ok(Err(ServiceError::TransportSend(e))) => {
                bail!(
                    "'{tool}' on '{server}' failed: {}",
                    cause_text(e.error.as_ref())
                )
            }
            Ok(Err(e)) => bail!("'{tool}' on '{server}' failed: {e}"),
        };
        Ok(tool_output(result, started.elapsed()))
    }

    pub async fn add(self: &Arc<Self>, name: &str, cfg: McpServerConfig) -> Result<()> {
        check_name(name)?;
        let cfg = normalize(cfg)?;
        let saved = {
            let mut st = lock(&self.state);
            if st.servers.contains_key(name) {
                bail!("a server named '{name}' already exists");
            }
            let enabled = cfg.enabled;
            st.servers.insert(name.to_owned(), Entry::new(cfg));
            if enabled {
                st.launch(self, name, None);
            }
            self.save(&st)
        };
        self.emit();
        saved
    }

    /// Replaces the config; reconnects only when a launch field changed or the server was switched on.
    pub async fn update(self: &Arc<Self>, name: &str, cfg: McpServerConfig) -> Result<()> {
        let cfg = normalize(cfg)?;
        let (teardown, saved) = {
            let mut st = lock(&self.state);
            let entry = st
                .servers
                .get_mut(name)
                .ok_or_else(|| unknown_server(name))?;
            let relaunch = cfg.enabled
                && (!entry.config.enabled || launch_fields(&entry.config) != launch_fields(&cfg));
            let stop = !cfg.enabled && entry.config.enabled;
            entry.config = cfg;
            let teardown = if stop { Some(entry.teardown()) } else { None };
            if relaunch {
                st.launch(self, name, None);
            }
            (teardown, self.save(&st))
        };
        self.emit();
        if let Some(teardown) = teardown {
            teardown.finish().await;
        }
        saved
    }

    pub async fn remove(&self, name: &str) -> Result<()> {
        let (teardown, saved) = {
            let mut st = lock(&self.state);
            let mut entry = st
                .servers
                .remove(name)
                .ok_or_else(|| unknown_server(name))?;
            (entry.teardown(), self.save(&st))
        };
        self.emit();
        teardown.finish().await;
        saved
    }

    pub async fn set_enabled(self: &Arc<Self>, name: &str, enabled: bool) -> Result<()> {
        let (teardown, saved) = {
            let mut st = lock(&self.state);
            let entry = st
                .servers
                .get_mut(name)
                .ok_or_else(|| unknown_server(name))?;
            entry.config.enabled = enabled;
            let idle = matches!(entry.status, Status::Off | Status::Error);
            let teardown = if enabled {
                None
            } else {
                Some(entry.teardown())
            };
            if enabled && idle {
                st.launch(self, name, None);
            }
            (teardown, self.save(&st))
        };
        self.emit();
        if let Some(teardown) = teardown {
            teardown.finish().await;
        }
        saved
    }

    /// `policy` is "auto", "ask" or "off"; only values that differ from the tool's default are stored.
    pub fn set_tool_policy(&self, server: &str, tool: &str, policy: &str) -> Result<()> {
        check_policy(policy)?;
        let saved = {
            let mut st = lock(&self.state);
            let entry = st
                .servers
                .get_mut(server)
                .ok_or_else(|| unknown_server(server))?;
            if policy == default_policy(tool) {
                entry.config.tool_policies.remove(tool);
            } else {
                entry
                    .config
                    .tool_policies
                    .insert(tool.to_owned(), policy.to_owned());
            }
            self.save(&st)
        };
        self.emit();
        saved
    }

    pub async fn restart(self: &Arc<Self>, name: &str) -> Result<()> {
        {
            let mut st = lock(&self.state);
            let entry = st.servers.get(name).ok_or_else(|| unknown_server(name))?;
            if !entry.config.enabled {
                bail!("server '{name}' is switched off");
            }
            st.launch(self, name, None);
        }
        self.emit();
        Ok(())
    }

    /// Adds the servers of "claude-code" (`~/.claude.json`) or "claude-desktop" to the list, switched off.
    pub async fn import_from(self: &Arc<Self>, source: &str) -> Result<ImportResult> {
        let path = match source {
            "claude-code" => dirs::home_dir().map(|home| home.join(".claude.json")),
            "claude-desktop" => {
                dirs::config_dir().map(|dir| dir.join("Claude").join("claude_desktop_config.json"))
            }
            other => {
                bail!("unknown import source '{other}' (expected claude-code or claude-desktop)")
            }
        }
        .ok_or_else(|| anyhow!("could not locate the {source} configuration folder"))?;
        self.import_file(&path).await
    }

    async fn import_file(self: &Arc<Self>, path: &Path) -> Result<ImportResult> {
        let text = tokio::fs::read_to_string(path)
            .await
            .with_context(|| format!("could not read {}", path.display()))?;
        let root: Value = serde_json::from_str(&text)
            .with_context(|| format!("{} is not valid JSON", path.display()))?;
        let found = root
            .get("mcpServers")
            .and_then(Value::as_object)
            .into_iter()
            .flatten();

        let mut result = ImportResult::default();
        let saved = {
            let mut st = lock(&self.state);
            for (name, value) in found {
                let parsed = check_name(name)
                    .and_then(|()| server_config(value, false))
                    .map(|cfg| McpServerConfig {
                        enabled: false,
                        ..cfg
                    });
                match parsed {
                    Ok(cfg) if !st.servers.contains_key(name) => {
                        st.servers.insert(name.clone(), Entry::new(cfg));
                        result.added.push(name.clone());
                    }
                    _ => result.skipped.push(name.clone()),
                }
            }
            if result.added.is_empty() {
                Ok(())
            } else {
                self.save(&st)
            }
        };
        if !result.added.is_empty() {
            self.emit();
        }
        saved.map(|()| result)
    }

    /// Parses what the user pasted: an `mcpServers` object, a name -> server map, one server object, or a command line.
    pub fn parse_pasted(text: &str) -> Result<BTreeMap<String, McpServerConfig>> {
        let text = text.trim();
        if text.is_empty() {
            bail!("nothing to parse");
        }
        if text.starts_with('{') {
            let value = serde_json::from_str(text).context("not valid JSON")?;
            return servers_from_json(&value);
        }
        if text.starts_with('[') {
            bail!("expected a JSON object, not a list");
        }
        // README snippets often show `"mcpServers": {...}` without the outer braces.
        if text.starts_with('"')
            && let Ok(value) = serde_json::from_str(&format!("{{{text}}}"))
        {
            return servers_from_json(&value);
        }
        servers_from_command_line(text)
    }

    /// Closes every connection and kills the child processes; no server is started afterwards.
    pub async fn shutdown(&self) {
        let teardowns: Vec<Teardown> = {
            let mut st = lock(&self.state);
            st.closed = true;
            st.servers.values_mut().map(Entry::teardown).collect()
        };
        futures_util::future::join_all(teardowns.into_iter().map(Teardown::finish)).await;
    }

    // ---------- connection lifecycle ----------

    fn emit(&self) {
        let _turn = lock(&self.emit_lock);
        let views = lock(&self.state).views();
        (self.emit)(views);
    }

    fn save(&self, st: &State) -> Result<()> {
        let file = ConfigFile {
            servers: st
                .servers
                .iter()
                .map(|(n, e)| (n.clone(), e.config.clone()))
                .collect(),
        };
        let json = serde_json::to_string_pretty(&file)?;
        write_atomic(&self.config_path, json.as_bytes())
    }

    /// Waits out the old connection, then connects once and records the outcome.
    async fn run_attempt(
        self: Arc<Self>,
        name: String,
        attempt: Attempt,
        old: Teardown,
        lost: Option<String>,
    ) {
        old.finish().await;
        if lost.is_some() {
            tokio::select! {
                _ = attempt.token.cancelled() => return,
                _ = tokio::time::sleep(RECONNECT_DELAY) => {}
            }
        }
        let (cfg, tail) = {
            let st = lock(&self.state);
            match st.servers.get(&name) {
                Some(e) if e.generation == attempt.generation => {
                    (e.config.clone(), Arc::clone(&e.tail))
                }
                _ => return,
            }
        };
        match connect_once(&self, &name, &cfg, &attempt, &tail).await {
            Ok(connected) => self.install(&name, &attempt, connected).await,
            Err(ConnectError::Cancelled) => {}
            Err(ConnectError::Failed(reason)) => {
                let message = match lost {
                    Some(lost) => format!("{lost}; reconnecting failed: {reason}"),
                    None => reason,
                };
                self.fail(&name, attempt.generation, message);
            }
        }
    }

    async fn install(self: &Arc<Self>, name: &str, attempt: &Attempt, connected: Connected) {
        match self.try_install(name, attempt, connected) {
            None => self.emit(),
            Some(unwanted) => unwanted.discard().await,
        }
    }

    /// Hands the connection to the entry; gives it back when the entry moved on in the meantime.
    fn try_install(
        self: &Arc<Self>,
        name: &str,
        attempt: &Attempt,
        connected: Connected,
    ) -> Option<Connected> {
        let mut st = lock(&self.state);
        let Some(entry) = st
            .servers
            .get_mut(name)
            .filter(|e| e.generation == attempt.generation)
        else {
            return Some(connected);
        };
        let Connected {
            running,
            proc,
            tools,
        } = connected;
        let peer = running.peer().clone();
        let watcher = tokio::spawn(Arc::clone(self).watch(
            name.to_owned(),
            attempt.generation,
            attempt.reconnect,
            running,
            proc,
        ));
        entry.tools = tools;
        entry.status = Status::Ready;
        entry.error = None;
        entry.conn = Some(Conn { peer, watcher });
        None
    }

    fn fail(&self, name: &str, generation: u64, message: String) {
        {
            let mut st = lock(&self.state);
            match st.servers.get_mut(name) {
                Some(e) if e.generation == generation => {
                    e.status = Status::Error;
                    e.error = Some(message);
                    e.tools.clear();
                    e.conn = None;
                }
                _ => return,
            }
        }
        self.emit();
    }

    /// Owns a live connection: when it ends and nobody asked for that, reconnects once.
    async fn watch(
        self: Arc<Self>,
        name: String,
        generation: u64,
        reconnected: bool,
        running: RunningService<RoleClient, Handler>,
        proc: Option<Proc>,
    ) {
        let started = Instant::now();
        let _ = running.waiting().await;
        let lost = match proc {
            Some(proc) => match proc.reap(EXIT_GRACE).await {
                Some(status) => format!("The server process exited ({})", exit_text(status)),
                None => "The server process kept running after closing the connection".to_owned(),
            },
            None => "The connection to the server closed".to_owned(),
        };
        if reconnected && started.elapsed() < STABLE_AFTER {
            self.fail(
                &name,
                generation,
                format!("{lost} again right after reconnecting"),
            );
            return;
        }
        {
            let mut st = lock(&self.state);
            if st
                .servers
                .get(&name)
                .is_none_or(|e| e.generation != generation)
            {
                return;
            }
            st.launch(&self, &name, Some(lost));
        }
        self.emit();
    }

    /// Re-reads the tool list after the server announced a change.
    async fn refresh_tools(&self, name: &str, generation: u64) {
        let peer = {
            let st = lock(&self.state);
            match st.servers.get(name) {
                Some(e) if e.generation == generation => e.conn.as_ref().map(|c| c.peer.clone()),
                _ => None,
            }
        };
        let Some(peer) = peer else { return };
        let Ok(Ok(tools)) = tokio::time::timeout(CONNECT_TIMEOUT, fetch_tools(&peer)).await else {
            return;
        };
        {
            let mut st = lock(&self.state);
            match st.servers.get_mut(name) {
                Some(e) if e.generation == generation && e.status == Status::Ready => {
                    e.tools = tools;
                }
                _ => return,
            }
        }
        self.emit();
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn millis(d: Duration) -> u64 {
    u64::try_from(d.as_millis()).unwrap_or(u64::MAX)
}

fn seconds_text(d: Duration) -> String {
    if d.subsec_millis() == 0 {
        format!("{} s", d.as_secs())
    } else {
        format!("{:.1} s", d.as_secs_f64())
    }
}

fn unknown_server(name: &str) -> anyhow::Error {
    anyhow!("no MCP server named '{name}'")
}

fn check_name(name: &str) -> Result<()> {
    if name.is_empty() || name.trim() != name {
        bail!("a server name must not be empty or start or end with spaces");
    }
    Ok(())
}

// ---------- connecting ----------

struct Connected {
    running: RunningService<RoleClient, Handler>,
    proc: Option<Proc>,
    tools: Vec<RawTool>,
}

impl Connected {
    /// Closes a connection nobody wants any more.
    async fn discard(self) {
        let Connected {
            mut running, proc, ..
        } = self;
        let _ = running.close_with_timeout(EXIT_GRACE).await;
        if let Some(proc) = proc {
            proc.reap(EXIT_GRACE).await;
        }
    }
}

enum ConnectError {
    Cancelled,
    Failed(String),
}

impl From<anyhow::Error> for ConnectError {
    fn from(e: anyhow::Error) -> Self {
        ConnectError::Failed(format!("{e:#}"))
    }
}

async fn connect_once(
    host: &Arc<McpHost>,
    name: &str,
    cfg: &McpServerConfig,
    attempt: &Attempt,
    tail: &Arc<Tail>,
) -> Result<Connected, ConnectError> {
    let handler = Handler {
        host: Arc::downgrade(host),
        name: name.to_owned(),
        generation: attempt.generation,
    };
    match transport_kind(cfg)? {
        TransportKind::Http => {
            let transport = http_transport(cfg)?;
            let (running, tools) = handshake(handler, transport, &attempt.token).await?;
            Ok(Connected {
                running,
                proc: None,
                tools,
            })
        }
        TransportKind::Stdio => {
            let (proc, stdout, stdin) = spawn_stdio(cfg, tail)?;
            match handshake(handler, (stdout, stdin), &attempt.token).await {
                Ok((running, tools)) => Ok(Connected {
                    running,
                    proc: Some(proc),
                    tools,
                }),
                Err(ConnectError::Failed(reason)) => {
                    let exit = proc.reap(Duration::from_millis(500)).await;
                    Err(ConnectError::Failed(match exit {
                        Some(status) => format!("{reason} (process exited, {})", exit_text(status)),
                        None => reason,
                    }))
                }
                Err(cancelled) => {
                    proc.reap(Duration::from_millis(500)).await;
                    Err(cancelled)
                }
            }
        }
    }
}

/// Initialize and the first tools/list, bounded by one timeout.
async fn handshake<T, E, A>(
    handler: Handler,
    transport: T,
    token: &CancellationToken,
) -> Result<(RunningService<RoleClient, Handler>, Vec<RawTool>), ConnectError>
where
    T: IntoTransport<RoleClient, E, A>,
    E: std::error::Error + Send + Sync + 'static,
{
    let work = async {
        let running = handler
            .serve_with_ct(transport, token.child_token())
            .await
            .map_err(|e| match e {
                ClientInitializeError::Cancelled => ConnectError::Cancelled,
                other => ConnectError::Failed(initialize_error_text(&other)),
            })?;
        let serves_tools = running
            .peer()
            .peer_info()
            .is_none_or(|info| info.capabilities.tools.is_some());
        let tools = if serves_tools {
            fetch_tools(running.peer())
                .await
                .map_err(|e| ConnectError::Failed(format!("could not list tools: {e}")))?
        } else {
            Vec::new()
        };
        Ok((running, tools))
    };
    tokio::select! {
        _ = token.cancelled() => Err(ConnectError::Cancelled),
        r = tokio::time::timeout(CONNECT_TIMEOUT, work) => r.unwrap_or_else(|_| {
            Err(ConnectError::Failed(format!(
                "no response within {} s",
                CONNECT_TIMEOUT.as_secs()
            )))
        }),
    }
}

fn initialize_error_text(e: &ClientInitializeError) -> String {
    if e.is_authorization_required() {
        return "the server asks for authorization; add an Authorization header".to_owned();
    }
    match e {
        ClientInitializeError::ConnectionClosed(_) => {
            "the server closed the connection during start-up".to_owned()
        }
        ClientInitializeError::TransportError { error, .. } => {
            format!(
                "could not talk to the server: {}",
                cause_text(error.error.as_ref())
            )
        }
        other => other.to_string(),
    }
}

/// "outer: root cause": rmcp's own wrapper text names internal types, the root cause says what happened.
fn cause_text(error: &(dyn std::error::Error + 'static)) -> String {
    let outer = error.to_string();
    let mut root = error;
    while let Some(next) = root.source() {
        root = next;
    }
    let inner = root.to_string();
    if outer.contains(&inner) {
        outer
    } else {
        format!("{outer}: {inner}")
    }
}

async fn fetch_tools(peer: &Peer<RoleClient>) -> Result<Vec<RawTool>, ServiceError> {
    let tools = peer.list_all_tools().await?;
    Ok(tools
        .into_iter()
        .map(|t| RawTool {
            name: t.name.into_owned(),
            description: t
                .description
                .as_deref()
                .unwrap_or_default()
                .trim()
                .chars()
                .take(MAX_DESCRIPTION_CHARS)
                .collect(),
            input_schema: schema_value(&t.input_schema),
        })
        .collect())
}

/// Servers sometimes send `{}` or leave out `type`/`properties`; the model API needs both.
fn schema_value(schema: &JsonObject) -> Value {
    let mut schema = schema.clone();
    schema
        .entry("type")
        .or_insert_with(|| Value::String("object".to_owned()));
    if schema.get("type").and_then(Value::as_str) == Some("object") {
        schema.entry("properties").or_insert_with(|| json!({}));
    }
    Value::Object(schema)
}

/// Lets the server tell us its tool list changed.
struct Handler {
    host: Weak<McpHost>,
    name: String,
    generation: u64,
}

impl ClientHandler for Handler {
    fn get_info(&self) -> ClientConfig {
        ClientConfig::new(
            ClientCapabilities::default(),
            Implementation::new("lumen", env!("CARGO_PKG_VERSION")),
        )
    }

    async fn on_tool_list_changed(&self, _context: NotificationContext<RoleClient>) {
        let Some(host) = self.host.upgrade() else {
            return;
        };
        let name = self.name.clone();
        let generation = self.generation;
        // Requesting the list from inside the notification handler would stall the service loop.
        tokio::spawn(async move { host.refresh_tools(&name, generation).await });
    }
}

// ---------- transports ----------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum TransportKind {
    Stdio,
    Http,
}

fn transport_kind(cfg: &McpServerConfig) -> Result<TransportKind> {
    let kind = match cfg.kind.as_deref().map(str::to_ascii_lowercase).as_deref() {
        Some("stdio") => TransportKind::Stdio,
        Some("http" | "streamable-http") => TransportKind::Http,
        Some("sse") => bail!(
            "the legacy SSE transport is not supported; use a streamable HTTP url or a stdio command"
        ),
        Some(other) => bail!("unknown server type '{other}' (expected stdio or http)"),
        None if cfg.command.is_some() => TransportKind::Stdio,
        None if cfg.url.is_some() => TransportKind::Http,
        None => bail!("a server needs a command (stdio) or a url (http)"),
    };
    match kind {
        TransportKind::Stdio if cfg.command.is_none() => bail!("a stdio server needs a command"),
        TransportKind::Http => {
            let url = cfg
                .url
                .as_deref()
                .ok_or_else(|| anyhow!("an http server needs a url"))?;
            let parsed = Url::parse(url).map_err(|e| anyhow!("invalid url '{url}': {e}"))?;
            if !matches!(parsed.scheme(), "http" | "https") {
                bail!("the url must start with http:// or https://");
            }
        }
        TransportKind::Stdio => {}
    }
    Ok(kind)
}

fn http_transport(cfg: &McpServerConfig) -> Result<StreamableHttpClientTransport<reqwest::Client>> {
    let url = cfg
        .url
        .as_deref()
        .ok_or_else(|| anyhow!("an http server needs a url"))?;
    let mut headers = HashMap::new();
    for (name, value) in &cfg.headers {
        let header = HeaderName::from_bytes(name.as_bytes())
            .map_err(|_| anyhow!("'{name}' is not a valid header name"))?;
        let value = HeaderValue::from_str(value)
            .map_err(|_| anyhow!("the value of header '{name}' is not valid"))?;
        headers.insert(header, value);
    }
    Ok(StreamableHttpClientTransport::from_config(
        StreamableHttpClientTransportConfig::with_uri(url).custom_headers(headers),
    ))
}

/// A running stdio server: the child plus the task draining its stderr.
struct Proc {
    child: Child,
    stderr: JoinHandle<()>,
}

impl Proc {
    /// Waits up to `grace` for the process to exit, otherwise kills it and everything it started.
    /// Returns its exit status when it left by itself.
    async fn reap(mut self, grace: Duration) -> Option<ExitStatus> {
        let exited = match tokio::time::timeout(grace, self.child.wait()).await {
            Ok(status) => status.ok(),
            Err(_) => {
                // Holding the child handle keeps the pid from being reused, so this cannot hit a stranger.
                if let Some(pid) = self.child.id() {
                    kill_tree(pid).await;
                }
                let _ = self.child.start_kill();
                let _ = tokio::time::timeout(Duration::from_secs(2), self.child.wait()).await;
                None
            }
        };
        // A surviving grandchild can keep the pipe open; do not wait for it.
        let _ = tokio::time::timeout(Duration::from_millis(500), &mut self.stderr).await;
        self.stderr.abort();
        exited
    }
}

/// `taskkill /T` also ends the grandchildren that `cmd /c npx ...` or `uvx` leave behind.
async fn kill_tree(pid: u32) {
    let system_root =
        std::env::var_os("SystemRoot").unwrap_or_else(|| OsString::from(r"C:\Windows"));
    let taskkill = Path::new(&system_root)
        .join("System32")
        .join("taskkill.exe");
    let status = Command::new(taskkill)
        .args(["/PID", &pid.to_string(), "/T", "/F"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .status();
    let _ = tokio::time::timeout(Duration::from_secs(5), status).await;
}

fn spawn_stdio(cfg: &McpServerConfig, tail: &Arc<Tail>) -> Result<(Proc, ChildStdout, ChildStdin)> {
    let mut command = build_command(cfg)?;
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let mut child = command.spawn().with_context(|| {
        format!(
            "could not start '{}'",
            cfg.command.as_deref().unwrap_or_default()
        )
    })?;
    let (Some(stdout), Some(stdin), Some(stderr)) =
        (child.stdout.take(), child.stdin.take(), child.stderr.take())
    else {
        bail!("the process did not provide its stdio pipes");
    };
    let stderr = drain_stderr(stderr, Arc::clone(tail));
    Ok((Proc { child, stderr }, stdout, stdin))
}

/// Reads stderr until the pipe closes so a chatty server never blocks on a full pipe.
fn drain_stderr(mut stderr: ChildStderr, tail: Arc<Tail>) -> JoinHandle<()> {
    tokio::spawn(async move {
        let mut buf = [0u8; 2048];
        while let Ok(n) = stderr.read(&mut buf).await {
            if n == 0 {
                break;
            }
            tail.push(&buf[..n]);
        }
    })
}

/// The last few KB of a server's stderr.
#[derive(Default)]
struct Tail(Mutex<Vec<u8>>);

impl Tail {
    fn push(&self, chunk: &[u8]) {
        let mut buf = lock(&self.0);
        buf.extend_from_slice(chunk);
        if buf.len() > STDERR_TAIL_BYTES {
            let excess = buf.len() - STDERR_TAIL_BYTES;
            buf.drain(..excess);
        }
    }

    fn text(&self) -> String {
        let buf = lock(&self.0);
        // The cut may have split a character; start at the next whole one.
        let start = buf
            .iter()
            .position(|b| b & 0xC0 != 0x80)
            .unwrap_or(buf.len());
        String::from_utf8_lossy(&buf[start..]).into_owned()
    }

    fn clear(&self) {
        lock(&self.0).clear();
    }
}

fn exit_text(status: ExitStatus) -> String {
    match status.code() {
        Some(code) => format!("exit code {code}"),
        None => "terminated".to_owned(),
    }
}

// ---------- Windows command line ----------

/// Builds the child process: shell-like command lookup, no console window, a clean environment.
/// `.cmd`/`.bat` targets (npx and friends) go through cmd.exe, which std quotes safely.
fn build_command(cfg: &McpServerConfig) -> Result<Command> {
    let command = cfg
        .command
        .as_deref()
        .ok_or_else(|| anyhow!("a stdio server needs a command"))?;
    let cwd = cfg
        .cwd
        .as_deref()
        .map(str::trim)
        .filter(|dir| !dir.is_empty())
        .map(PathBuf::from);
    if let Some(dir) = &cwd
        && !dir.is_dir()
    {
        bail!("the working directory '{}' does not exist", dir.display());
    }
    // The child sees cfg.env on top of our environment, so that is where its PATH comes from.
    let path_var = cfg
        .env
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case("PATH"))
        .map(|(_, value)| OsString::from(value))
        .or_else(|| std::env::var_os("PATH"));
    let program = resolve_program(
        command,
        cwd.as_deref(),
        path_var.as_deref(),
        std::env::var_os("PATHEXT").as_deref(),
    )?;

    let mut cmd = Command::new(program);
    cmd.args(&cfg.args);
    if let Some(dir) = cwd {
        cmd.current_dir(dir);
    }
    for (key, _) in std::env::vars_os() {
        if is_claude_env(&key) {
            cmd.env_remove(key);
        }
    }
    cmd.env_remove("NO_COLOR").envs(&cfg.env);
    cmd.creation_flags(CREATE_NO_WINDOW);
    Ok(cmd)
}

/// Variables of the Claude Code session that would turn a child's output grey or make it misbehave.
fn is_claude_env(key: &OsStr) -> bool {
    key.to_string_lossy()
        .to_ascii_uppercase()
        .starts_with("CLAUDE_CODE_")
}

/// Finds the file a shell would run for `command`: an absolute or relative path as given,
/// otherwise the first match on PATH, trying each launchable PATHEXT extension.
fn resolve_program(
    command: &str,
    cwd: Option<&Path>,
    path_var: Option<&OsStr>,
    pathext: Option<&OsStr>,
) -> Result<PathBuf> {
    let name = command.trim().trim_matches('"');
    let exts = launchable_extensions(pathext);
    let given = Path::new(name);
    let bases: Vec<PathBuf> = if given.is_absolute() {
        vec![given.to_path_buf()]
    } else if name.contains(['/', '\\']) {
        vec![cwd.unwrap_or(Path::new(".")).join(given)]
    } else {
        std::env::split_paths(path_var.unwrap_or_default())
            .map(|dir| dir.join(name))
            .collect()
    };
    bases
        .iter()
        .flat_map(|base| candidates(base, &exts))
        .find(|candidate| candidate.is_file())
        .map(|found| std::path::absolute(&found).unwrap_or(found))
        .ok_or_else(|| {
            let hint = if name.contains(char::is_whitespace) && !name.contains(['/', '\\']) {
                " (arguments belong in the Arguments field, not in Command)"
            } else {
                ""
            };
            anyhow!("command '{name}' was not found{hint}")
        })
}

fn launchable_extensions(pathext: Option<&OsStr>) -> Vec<String> {
    let listed: Vec<String> = pathext
        .map(|list| {
            list.to_string_lossy()
                .split(';')
                .map(|ext| ext.trim().trim_start_matches('.').to_ascii_lowercase())
                .filter(|ext| LAUNCHABLE.contains(&ext.as_str()))
                .collect()
        })
        .unwrap_or_default();
    if listed.is_empty() {
        LAUNCHABLE.iter().map(|ext| (*ext).to_owned()).collect()
    } else {
        listed
    }
}

/// `base` itself when it already ends in a launchable extension, else `base` plus each extension.
/// A bare `npx` (the POSIX shim next to `npx.cmd`) is never a candidate.
fn candidates(base: &Path, exts: &[String]) -> Vec<PathBuf> {
    let launchable = base
        .extension()
        .and_then(OsStr::to_str)
        .is_some_and(|ext| LAUNCHABLE.contains(&ext.to_ascii_lowercase().as_str()));
    if launchable {
        return vec![base.to_path_buf()];
    }
    exts.iter()
        .map(|ext| {
            let mut full = base.as_os_str().to_owned();
            full.push(".");
            full.push(ext);
            PathBuf::from(full)
        })
        .collect()
}

// ---------- tool names and policies ----------

/// Unique function names (`server__tool`, only `[A-Za-z0-9_-]`, at most 64 chars) in the order of `pairs`.
/// Names that were cut or collide after sanitising get a short hash of the original pair.
fn fn_names(pairs: &[(&str, &str)]) -> Vec<String> {
    let bases: Vec<String> = pairs
        .iter()
        .map(|(server, tool)| format!("{}__{}", sanitize(server), sanitize(tool)))
        .collect();
    let mut count: HashMap<&str, usize> = HashMap::new();
    for base in &bases {
        *count.entry(base).or_default() += 1;
    }
    let mut used = HashSet::new();
    pairs
        .iter()
        .zip(&bases)
        .map(|((server, tool), base)| {
            let mut name = base.clone();
            if base.len() > MAX_FN_NAME || count[base.as_str()] > 1 {
                name = hashed(base, server, tool, 0);
            }
            let mut salt = 0;
            while !used.insert(name.clone()) {
                salt += 1;
                name = hashed(base, server, tool, salt);
            }
            name
        })
        .collect()
}

fn sanitize(s: &str) -> String {
    s.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

/// `base` cut to leave room for `_` and eight hex digits.
fn hashed(base: &str, server: &str, tool: &str, salt: u32) -> String {
    // FNV-1a: stable across runs and Rust versions, unlike `DefaultHasher`.
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in format!("{server}\0{tool}\0{salt}").bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    let keep = base.len().min(MAX_FN_NAME - 9);
    format!("{}_{:08x}", &base[..keep], hash as u32)
}

fn default_policy(tool: &str) -> &'static str {
    let lower = tool.to_lowercase();
    if ASK_WORDS.iter().any(|word| lower.contains(word)) {
        "ask"
    } else {
        "auto"
    }
}

fn policy_for(cfg: &McpServerConfig, tool: &str) -> String {
    cfg.tool_policies
        .get(tool)
        .cloned()
        .unwrap_or_else(|| default_policy(tool).to_owned())
}

fn check_policy(policy: &str) -> Result<()> {
    if matches!(policy, "auto" | "ask" | "off") {
        Ok(())
    } else {
        bail!("a tool policy must be auto, ask or off, not '{policy}'")
    }
}

// ---------- tool results ----------

fn tool_output(result: CallToolResult, elapsed: Duration) -> ToolOutput {
    let mut parts: Vec<String> = Vec::new();
    let mut images = Vec::new();
    for block in result.content {
        match block {
            ContentBlock::Text(t) => parts.push(t.text),
            ContentBlock::Image(i) => images.push(ImagePart {
                mime: i.mime_type,
                data: i.data,
            }),
            ContentBlock::Audio(a) => parts.push(format!("[audio {} not shown]", a.mime_type)),
            ContentBlock::Resource(r) => parts.push(match r.resource {
                ResourceContents::TextResourceContents { text, .. } => text,
                ResourceContents::BlobResourceContents { uri, .. } => format!("[resource {uri}]"),
                _ => "[resource]".to_owned(),
            }),
            ContentBlock::ResourceLink(link) => parts.push(format!("[resource {}]", link.uri)),
            _ => {}
        }
    }
    let mut text = parts.join("\n");
    if text.is_empty() {
        if !images.is_empty() {
            text = format!("[{} image(s) returned]", images.len());
        } else if let Some(structured) = &result.structured_content {
            text = structured.to_string();
        }
    }
    ToolOutput {
        text: cap_text(text),
        images,
        is_error: result.is_error.unwrap_or(false),
        ms: millis(elapsed),
    }
}

/// The local model's context is small: keep the first `MAX_OUTPUT_CHARS` chars and say how many were cut.
fn cap_text(text: String) -> String {
    match text.char_indices().nth(MAX_OUTPUT_CHARS) {
        None => text,
        Some((cut, _)) => {
            let dropped = text[cut..].chars().count();
            format!("{}\n[... truncated {dropped} chars]", &text[..cut])
        }
    }
}

// ---------- config file ----------

#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
struct ConfigFile {
    // Accept the usual Claude-style key too, so a hand-written file is read rather than overwritten.
    #[serde(alias = "mcpServers")]
    servers: BTreeMap<String, McpServerConfig>,
}

/// Reads the config; an unreadable or invalid file is set aside as `<name>.bad` so the next save cannot destroy it.
fn load_config(path: &Path) -> BTreeMap<String, McpServerConfig> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return BTreeMap::new(),
        Err(_) => {
            set_aside(path);
            return BTreeMap::new();
        }
    };
    if text.trim().is_empty() {
        return BTreeMap::new();
    }
    match serde_json::from_str::<ConfigFile>(&text) {
        Ok(file) => file.servers,
        Err(_) => {
            set_aside(path);
            BTreeMap::new()
        }
    }
}

fn set_aside(path: &Path) {
    let mut bad = path.as_os_str().to_owned();
    bad.push(".bad");
    let _ = fs::rename(path, bad);
}

fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).with_context(|| format!("could not create {}", dir.display()))?;
    }
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    fs::write(&tmp, bytes).with_context(|| format!("could not write {}", tmp.display()))?;
    fs::rename(&tmp, path).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        anyhow!("could not replace {}: {e}", path.display())
    })
}

/// Trims text fields, checks the transport and the policies, and drops overrides equal to the default.
fn normalize(mut cfg: McpServerConfig) -> Result<McpServerConfig> {
    for field in [&mut cfg.command, &mut cfg.cwd, &mut cfg.url, &mut cfg.kind] {
        *field = field
            .take()
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty());
    }
    if cfg.kind.as_deref() == Some("streamable-http") {
        cfg.kind = Some("http".to_owned());
    }
    transport_kind(&cfg)?;
    for policy in cfg.tool_policies.values() {
        check_policy(policy)?;
    }
    cfg.tool_policies
        .retain(|tool, policy| policy != default_policy(tool));
    Ok(cfg)
}

/// The fields that decide how a server is started; changing any of them means a reconnect.
fn launch_fields(cfg: &McpServerConfig) -> McpServerConfig {
    McpServerConfig {
        enabled: false,
        timeout_ms: None,
        tool_policies: BTreeMap::new(),
        ..cfg.clone()
    }
}

// ---------- pasted and imported configs ----------

/// A server entry as people write it: numbers where text is expected, extra keys, no `enabled`.
#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct LooseServer {
    command: Option<String>,
    #[serde(deserialize_with = "loose_list")]
    args: Vec<String>,
    #[serde(deserialize_with = "loose_map")]
    env: BTreeMap<String, String>,
    cwd: Option<String>,
    #[serde(rename = "type")]
    kind: Option<String>,
    url: Option<String>,
    #[serde(deserialize_with = "loose_map")]
    headers: BTreeMap<String, String>,
    enabled: Option<bool>,
    timeout_ms: Option<u64>,
    tool_policies: BTreeMap<String, String>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Scalar {
    Text(String),
    Number(serde_json::Number),
    Bool(bool),
}

impl Scalar {
    fn into_text(self) -> String {
        match self {
            Scalar::Text(s) => s,
            Scalar::Number(n) => n.to_string(),
            Scalar::Bool(b) => b.to_string(),
        }
    }
}

fn loose_list<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<String>, D::Error> {
    let items = Vec::<Scalar>::deserialize(d)?;
    Ok(items.into_iter().map(Scalar::into_text).collect())
}

fn loose_map<'de, D: Deserializer<'de>>(d: D) -> Result<BTreeMap<String, String>, D::Error> {
    let items = BTreeMap::<String, Scalar>::deserialize(d)?;
    Ok(items.into_iter().map(|(k, v)| (k, v.into_text())).collect())
}

/// One server entry; `enabled` applies when the entry does not say.
fn server_config(value: &Value, enabled: bool) -> Result<McpServerConfig> {
    let loose = LooseServer::deserialize(value)?;
    normalize(McpServerConfig {
        command: loose.command,
        args: loose.args,
        env: loose.env,
        cwd: loose.cwd,
        kind: loose.kind,
        url: loose.url,
        headers: loose.headers,
        enabled: loose.enabled.unwrap_or(enabled),
        timeout_ms: loose.timeout_ms,
        tool_policies: loose.tool_policies,
    })
}

fn servers_from_json(value: &Value) -> Result<BTreeMap<String, McpServerConfig>> {
    let Some(top) = value.as_object() else {
        bail!("expected a JSON object");
    };
    let is_text = |key: &str| top.get(key).is_some_and(Value::is_string);
    if is_text("command") || is_text("url") {
        let cfg = server_config(value, true)?;
        let name = match (&cfg.command, &cfg.url) {
            (Some(command), _) => name_from_command(command, &cfg.args),
            (None, Some(url)) => name_from_url(url),
            (None, None) => "server".to_owned(),
        };
        return Ok(BTreeMap::from([(name, cfg)]));
    }
    let map = ["mcpServers", "servers"]
        .iter()
        .find_map(|key| top.get(*key).and_then(Value::as_object))
        .unwrap_or(top);
    if map.is_empty() || !map.values().all(Value::is_object) {
        bail!(
            "expected {{\"mcpServers\": {{...}}}}, a map of servers, or one server with a command or url"
        );
    }
    map.iter()
        .map(|(name, server)| {
            check_name(name)?;
            let cfg = server_config(server, true).map_err(|e| anyhow!("server '{name}': {e}"))?;
            Ok((name.clone(), cfg))
        })
        .collect()
}

fn servers_from_command_line(text: &str) -> Result<BTreeMap<String, McpServerConfig>> {
    if !text.contains(char::is_whitespace)
        && let Ok(url) = Url::parse(text)
        && matches!(url.scheme(), "http" | "https")
    {
        let cfg = normalize(McpServerConfig {
            url: Some(text.to_owned()),
            enabled: true,
            ..McpServerConfig::default()
        })?;
        return Ok(BTreeMap::from([(name_from_url(text), cfg)]));
    }
    let mut words = split_command_line(text)?.into_iter();
    let command = words.next().ok_or_else(|| anyhow!("nothing to parse"))?;
    let args: Vec<String> = words.collect();
    let name = name_from_command(&command, &args);
    let cfg = normalize(McpServerConfig {
        command: Some(command),
        args,
        enabled: true,
        ..McpServerConfig::default()
    })?;
    Ok(BTreeMap::from([(name, cfg)]))
}

/// Splits on spaces; double quotes group words and are removed, backslashes stay as they are.
fn split_command_line(text: &str) -> Result<Vec<String>> {
    let mut words = Vec::new();
    let mut word = String::new();
    let mut in_word = false;
    let mut quoted = false;
    for c in text.chars() {
        match c {
            '"' => {
                quoted = !quoted;
                in_word = true;
            }
            c if c.is_whitespace() && !quoted => {
                if in_word {
                    words.push(std::mem::take(&mut word));
                    in_word = false;
                }
            }
            c => {
                word.push(c);
                in_word = true;
            }
        }
    }
    if quoted {
        bail!("the command line has an opening quote without a closing one");
    }
    if in_word {
        words.push(word);
    }
    Ok(words)
}

/// Options of launchers that take a value, so the value is not mistaken for the package.
const VALUE_FLAGS: &[&str] = &[
    "--with",
    "--from",
    "-w",
    "-p",
    "--package",
    "--python",
    "--directory",
    "--env-file",
    "--index",
];

/// Launchers run a package or script; that target names the server better than the launcher does.
fn name_from_command(command: &str, args: &[String]) -> String {
    let stem = |s: &str| {
        Path::new(s)
            .file_stem()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
    };
    let program = stem(command);
    let launcher = matches!(
        program.to_ascii_lowercase().as_str(),
        "uvx" | "npx" | "pnpx" | "bunx" | "node" | "bun" | "deno" | "python" | "python3" | "py"
    );
    let target = launcher
        .then(|| {
            let mut rest = args.iter();
            while let Some(arg) = rest.next() {
                if VALUE_FLAGS.contains(&arg.as_str()) {
                    rest.next();
                } else if !arg.starts_with('-') {
                    return Some(arg);
                }
            }
            None
        })
        .flatten();
    let name = match target {
        Some(arg) => {
            // `pkg==1.2`, `pkg>=1`, `pkg[extra]`, `pkg@1.2`; `@scope/pkg` keeps its leading @.
            let end = arg
                .char_indices()
                .find(|(i, c)| matches!(c, '=' | '>' | '<' | '[') || (*c == '@' && *i > 0))
                .map_or(arg.len(), |(i, _)| i);
            let last = arg[..end].rsplit(['/', '\\']).next().unwrap_or_default();
            stem(last)
        }
        None => program,
    };
    if name.is_empty() {
        "server".to_owned()
    } else {
        name
    }
}

fn name_from_url(url: &str) -> String {
    Url::parse(url)
        .ok()
        .and_then(|u| {
            u.host_str()
                .map(|h| h.trim_start_matches("www.").to_owned())
        })
        .filter(|host| !host.is_empty())
        .unwrap_or_else(|| "server".to_owned())
}

// ---------- tests ----------

#[cfg(test)]
mod tests {
    use super::*;

    /// A scratch folder removed on drop.
    struct TempDir(PathBuf);

    impl TempDir {
        fn new() -> Self {
            let dir = std::env::temp_dir().join(format!("lumen-mcp-{}", crate::model::new_id()));
            fs::create_dir_all(&dir).expect("create temp dir");
            TempDir(dir)
        }

        fn file(&self, name: &str, content: &str) -> PathBuf {
            let path = self.0.join(name);
            fs::write(&path, content).expect("write temp file");
            path
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn silent() -> Emit {
        Arc::new(|_| {})
    }

    fn stdio(command: &str, args: &[&str]) -> McpServerConfig {
        McpServerConfig {
            command: Some(command.to_owned()),
            args: args.iter().map(|a| (*a).to_owned()).collect(),
            ..McpServerConfig::default()
        }
    }

    fn only(map: BTreeMap<String, McpServerConfig>) -> (String, McpServerConfig) {
        assert_eq!(map.len(), 1, "{map:?}");
        map.into_iter().next().expect("one entry")
    }

    // ----- names -----

    #[test]
    fn names_are_sanitised_and_joined() {
        assert_eq!(
            fn_names(&[
                ("blender 4.5", "get object/info"),
                ("obscura", "browser_navigate")
            ]),
            ["blender_4_5__get_object_info", "obscura__browser_navigate"]
        );
        assert_eq!(fn_names(&[("é", "ü-x")]), ["____-x"]);
    }

    #[test]
    fn colliding_names_are_made_unique_whatever_the_order() {
        let a = fn_names(&[("a b", "t"), ("a_b", "t"), ("x", "y")]);
        let b = fn_names(&[("x", "y"), ("a_b", "t"), ("a b", "t")]);
        assert_eq!(a.iter().collect::<HashSet<_>>().len(), 3);
        assert_eq!(a[0], b[2]);
        assert_eq!(a[1], b[1]);
        assert_eq!(a[2], "x__y");
        assert!(a[0].starts_with("a_b__t_") && a[0].len() == "a_b__t_".len() + 8);
    }

    #[test]
    fn long_names_are_cut_to_64_with_a_hash() {
        let long = "t".repeat(100);
        let other = format!("{}u", "t".repeat(99));
        let names = fn_names(&[("srv", &long), ("srv", &other)]);
        for name in &names {
            assert_eq!(name.len(), MAX_FN_NAME);
            assert!(
                name.chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
            );
        }
        assert_ne!(names[0], names[1]);
        assert_eq!(names, fn_names(&[("srv", &long), ("srv", &other)]));
    }

    #[test]
    fn exactly_64_chars_stay_untouched() {
        let tool = "t".repeat(MAX_FN_NAME - "srv__".len());
        assert_eq!(fn_names(&[("srv", &tool)])[0], format!("srv__{tool}"));
    }

    // ----- policies -----

    #[test]
    fn default_policy_asks_for_risky_names() {
        for tool in [
            "export_scene",
            "DeleteLayer",
            "browser_kill",
            "execute_blender_code",
            "run_python",
            "write_file",
            "send_message",
            "sp_save_project",
            "upload",
            "Shell",
        ] {
            assert_eq!(default_policy(tool), "ask", "{tool}");
        }
        for tool in [
            "browser_navigate",
            "get_scene_info",
            "list_tools",
            "read_file",
        ] {
            assert_eq!(default_policy(tool), "auto", "{tool}");
        }
    }

    #[tokio::test]
    async fn tool_policy_overrides_are_stored_only_when_they_differ() {
        let dir = TempDir::new();
        let host = McpHost::new(dir.0.join("mcp.json"), silent());
        host.add("s", stdio("x", &[])).await.expect("add");

        host.set_tool_policy("s", "read_file", "off").expect("off");
        host.set_tool_policy("s", "write_file", "auto")
            .expect("auto");
        host.set_tool_policy("s", "run_python", "ask")
            .expect("same as default");
        let policies = host.list()[0].config.tool_policies.clone();
        assert_eq!(
            policies,
            BTreeMap::from([
                ("read_file".to_owned(), "off".to_owned()),
                ("write_file".to_owned(), "auto".to_owned()),
            ])
        );

        host.set_tool_policy("s", "read_file", "auto")
            .expect("back to default");
        assert!(
            !host.list()[0]
                .config
                .tool_policies
                .contains_key("read_file")
        );
        assert!(host.set_tool_policy("s", "t", "maybe").is_err());
        assert!(host.set_tool_policy("nope", "t", "off").is_err());
    }

    // ----- parse_pasted -----

    #[test]
    fn pasted_mcp_servers_object() {
        let servers = McpHost::parse_pasted(
            r#"{"mcpServers": {
                "blender": {"command": "uvx", "args": ["blender-mcp"], "env": {"PORT": 9876}},
                "remote": {"type": "http", "url": "https://example.com/mcp", "headers": {"Authorization": "Bearer x"}}
            }}"#,
        )
        .expect("parse");
        assert_eq!(servers.len(), 2);
        let blender = &servers["blender"];
        assert_eq!(blender.command.as_deref(), Some("uvx"));
        assert_eq!(blender.args, ["blender-mcp"]);
        assert_eq!(blender.env["PORT"], "9876");
        assert!(blender.enabled);
        let remote = &servers["remote"];
        assert_eq!(remote.kind.as_deref(), Some("http"));
        assert_eq!(remote.headers["Authorization"], "Bearer x");
    }

    #[test]
    fn pasted_name_map_and_lumens_own_format() {
        let servers = McpHost::parse_pasted(r#"{"a": {"command": "node", "args": ["a.js"]}, "b": {"url": "http://localhost:3000/mcp"}}"#)
            .expect("parse");
        assert_eq!(servers.keys().collect::<Vec<_>>(), ["a", "b"]);
        let servers =
            McpHost::parse_pasted(r#"{"servers": {"c": {"command": "x", "enabled": false}}}"#)
                .expect("parse");
        assert!(!servers["c"].enabled);
    }

    #[test]
    fn pasted_single_server_gets_a_derived_name() {
        let (name, cfg) = only(
            McpHost::parse_pasted(
                r#"{"command": "C:\\Tools\\Obscura\\obscura.exe", "args": ["mcp"]}"#,
            )
            .expect("parse"),
        );
        assert_eq!(name, "obscura");
        assert_eq!(cfg.args, ["mcp"]);
        let (name, cfg) = only(
            McpHost::parse_pasted(r#"{"url": "https://www.example.com/mcp"}"#).expect("parse"),
        );
        assert_eq!(name, "example.com");
        assert_eq!(cfg.url.as_deref(), Some("https://www.example.com/mcp"));
        let (name, _) = only(McpHost::parse_pasted(r#"{"command": "npx", "args": ["-y", "@modelcontextprotocol/server-filesystem", "C:\\data"]}"#).expect("parse"));
        assert_eq!(name, "server-filesystem");
    }

    #[test]
    fn pasted_command_lines() {
        let (name, cfg) =
            only(McpHost::parse_pasted("uvx --with mcp==1.* blender-mcp").expect("parse"));
        assert_eq!(name, "blender-mcp");
        assert_eq!(cfg.command.as_deref(), Some("uvx"));
        assert_eq!(cfg.args, ["--with", "mcp==1.*", "blender-mcp"]);
        assert!(cfg.enabled);

        let (name, cfg) = only(
            McpHost::parse_pasted(r#""C:\Path With Spaces\x.exe" mcp --flag "a b""#)
                .expect("parse"),
        );
        assert_eq!(name, "x");
        assert_eq!(cfg.command.as_deref(), Some(r"C:\Path With Spaces\x.exe"));
        assert_eq!(cfg.args, ["mcp", "--flag", "a b"]);

        let (name, _) =
            only(McpHost::parse_pasted("npx -y mcp-server-fetch@1.2.3 --port 80").expect("parse"));
        assert_eq!(name, "mcp-server-fetch");
        let (name, _) = only(McpHost::parse_pasted("python -m my_server").expect("parse"));
        assert_eq!(name, "my_server");
    }

    #[test]
    fn pasted_snippet_without_outer_braces_and_bare_url() {
        let (name, cfg) = only(
            McpHost::parse_pasted(r#""blender": {"command": "uvx", "args": ["blender-mcp"]}"#)
                .expect("parse"),
        );
        assert_eq!(name, "blender");
        assert_eq!(cfg.command.as_deref(), Some("uvx"));
        let (name, cfg) =
            only(McpHost::parse_pasted("https://mcp.example.com/mcp").expect("parse"));
        assert_eq!(name, "mcp.example.com");
        assert!(cfg.url.is_some());
    }

    #[test]
    fn pasted_garbage_is_refused_with_a_reason() {
        for (text, needle) in [
            ("", "nothing"),
            ("   ", "nothing"),
            ("{not json", "JSON"),
            ("[1, 2]", "not a list"),
            (r#"{"mcpServers": {}}"#, "expected"),
            (r#"{"a": 1}"#, "expected"),
            (r#"{"x": {"args": ["a"]}}"#, "command"),
            (r#"{"x": {"type": "sse", "url": "http://h/sse"}}"#, "SSE"),
            (r#"{"x": {"url": "ftp://h"}}"#, "http"),
            (r#"{"x": {"command": "a", "args": [[1]]}}"#, "server 'x'"),
            ("\"unclosed quote", "quote"),
        ] {
            let err = McpHost::parse_pasted(text).expect_err(text);
            assert!(format!("{err:#}").contains(needle), "{text:?} -> {err:#}");
        }
    }

    // ----- config file -----

    #[tokio::test]
    async fn config_round_trips_through_the_file() {
        let dir = TempDir::new();
        let path = dir.0.join("data").join("mcp.json");
        let host = McpHost::new(path.clone(), silent());
        assert!(host.list().is_empty());

        let mut cfg = stdio("C:\\Tools\\Obscura\\obscura.exe", &["mcp"]);
        cfg.env.insert("A".to_owned(), "1".to_owned());
        cfg.timeout_ms = Some(5000);
        host.add("obscura", cfg.clone()).await.expect("add");
        host.add(
            "remote",
            McpServerConfig {
                url: Some("https://example.com/mcp".to_owned()),
                headers: BTreeMap::from([("X-Key".to_owned(), "k".to_owned())]),
                ..McpServerConfig::default()
            },
        )
        .await
        .expect("add http");
        host.set_tool_policy("obscura", "browser_navigate", "ask")
            .expect("policy");
        assert!(
            host.add("obscura", cfg.clone()).await.is_err(),
            "duplicate name"
        );

        let raw = fs::read_to_string(&path).expect("file written");
        let json: Value = serde_json::from_str(&raw).expect("valid json");
        assert_eq!(
            json["servers"]["obscura"]["command"],
            "C:\\Tools\\Obscura\\obscura.exe"
        );
        assert_eq!(json["servers"]["obscura"]["timeoutMs"], 5000);
        assert_eq!(
            json["servers"]["obscura"]["toolPolicies"]["browser_navigate"],
            "ask"
        );
        assert!(raw.contains("\n  "), "pretty printed");
        assert!(
            !path.with_extension("json.tmp").exists(),
            "no temp file left"
        );

        let again = McpHost::new(path.clone(), silent());
        let (a, b) = (host.list(), again.list());
        assert_eq!(a.len(), 2);
        for (x, y) in a.iter().zip(&b) {
            assert_eq!(x.name, y.name);
            assert_eq!(x.config, y.config);
            assert_eq!(y.status, "off");
        }

        again.remove("remote").await.expect("remove");
        assert!(again.remove("remote").await.is_err());
        assert_eq!(McpHost::new(path, silent()).list().len(), 1);
    }

    #[tokio::test]
    async fn add_and_update_validate_the_config() {
        let dir = TempDir::new();
        let host = McpHost::new(dir.0.join("mcp.json"), silent());
        assert!(host.add("", stdio("x", &[])).await.is_err());
        assert!(host.add(" x", stdio("x", &[])).await.is_err());
        assert!(host.add("x", McpServerConfig::default()).await.is_err());
        let mut sse = stdio("x", &[]);
        sse.kind = Some("sse".to_owned());
        assert!(host.add("x", sse).await.is_err());
        assert!(host.list().is_empty());

        host.add("x", stdio("x", &[])).await.expect("add");
        let mut changed = stdio("y", &["a"]);
        changed
            .tool_policies
            .insert("read_file".to_owned(), "auto".to_owned());
        changed
            .tool_policies
            .insert("write_file".to_owned(), "off".to_owned());
        host.update("x", changed).await.expect("update");
        let view = &host.list()[0];
        assert_eq!(view.config.command.as_deref(), Some("y"));
        assert_eq!(
            view.config.tool_policies.len(),
            1,
            "default-equal override dropped"
        );
        assert!(host.update("missing", stdio("y", &[])).await.is_err());
    }

    #[test]
    fn a_broken_config_file_is_kept_aside_not_overwritten() {
        let dir = TempDir::new();
        let path = dir.file("mcp.json", "{ this is not json");
        let host = McpHost::new(path.clone(), silent());
        assert!(host.list().is_empty());
        assert!(!path.exists());
        assert_eq!(
            fs::read_to_string(dir.0.join("mcp.json.bad")).expect("backup"),
            "{ this is not json"
        );
    }

    #[test]
    fn launch_fields_ignore_enabled_timeout_and_policies() {
        let a = stdio("x", &["1"]);
        let mut b = a.clone();
        b.enabled = true;
        b.timeout_ms = Some(1);
        b.tool_policies.insert("t".to_owned(), "off".to_owned());
        assert_eq!(launch_fields(&a), launch_fields(&b));
        b.args.push("2".to_owned());
        assert_ne!(launch_fields(&a), launch_fields(&b));
    }

    #[test]
    fn transport_kind_rules() {
        let mut cfg = stdio("x", &[]);
        assert_eq!(transport_kind(&cfg).expect("stdio"), TransportKind::Stdio);
        cfg.kind = Some("STDIO".to_owned());
        assert_eq!(transport_kind(&cfg).expect("stdio"), TransportKind::Stdio);
        let http = McpServerConfig {
            url: Some("http://localhost:1/mcp".to_owned()),
            ..McpServerConfig::default()
        };
        assert_eq!(transport_kind(&http).expect("http"), TransportKind::Http);
        let both = McpServerConfig {
            command: Some("x".to_owned()),
            ..http.clone()
        };
        assert_eq!(
            transport_kind(&both).expect("command wins"),
            TransportKind::Stdio
        );
        let forced = McpServerConfig {
            kind: Some("http".to_owned()),
            ..both
        };
        assert_eq!(
            transport_kind(&forced).expect("explicit type wins"),
            TransportKind::Http
        );
        let no_url = McpServerConfig {
            kind: Some("http".to_owned()),
            ..stdio("x", &[])
        };
        assert!(transport_kind(&no_url).is_err());
    }

    // ----- Windows command resolution -----

    fn resolve_in(dir: &TempDir, command: &str, pathext: Option<&str>) -> Result<PathBuf> {
        let path = OsString::from(dir.0.as_os_str());
        resolve_program(command, None, Some(&path), pathext.map(OsStr::new))
    }

    fn file_name(path: &Path) -> String {
        path.file_name()
            .expect("file name")
            .to_string_lossy()
            .to_ascii_lowercase()
    }

    #[test]
    fn resolve_follows_pathext_order_and_skips_extensionless_shims() {
        let dir = TempDir::new();
        for name in [
            "tool.exe", "tool.cmd", "shim.cmd", "shim", "old.bat", "plain",
        ] {
            dir.file(name, "");
        }
        let default = Some(".COM;.EXE;.BAT;.CMD");
        assert_eq!(
            file_name(&resolve_in(&dir, "tool", default).expect("tool")),
            "tool.exe"
        );
        assert_eq!(
            file_name(&resolve_in(&dir, "shim", default).expect("shim")),
            "shim.cmd"
        );
        assert_eq!(
            file_name(&resolve_in(&dir, "old", default).expect("old")),
            "old.bat"
        );
        assert_eq!(
            file_name(&resolve_in(&dir, "tool", Some(".CMD;.EXE")).expect("tool")),
            "tool.cmd"
        );
        assert_eq!(
            file_name(&resolve_in(&dir, "tool", None).expect("no PATHEXT")),
            "tool.exe"
        );
        assert_eq!(
            file_name(&resolve_in(&dir, "SHIM.CMD", default).expect("explicit")),
            "shim.cmd"
        );
        assert!(
            resolve_in(&dir, "plain", default).is_err(),
            "a file without a launchable extension is not a command"
        );
        assert!(resolve_in(&dir, "ghost", default).is_err());
    }

    #[test]
    fn resolve_handles_paths_and_cwd() {
        let dir = TempDir::new();
        let exe = dir.file("srv.exe", "");
        let without_ext = dir.0.join("srv");
        assert_eq!(
            resolve_program(without_ext.to_str().expect("utf8"), None, None, None).expect("abs"),
            exe
        );
        let quoted = format!("\"{}\"", exe.display());
        assert_eq!(
            resolve_program(&quoted, None, None, None).expect("quoted"),
            exe
        );
        assert_eq!(
            resolve_program(r".\srv", Some(&dir.0), None, None).expect("relative"),
            exe
        );
        assert!(resolve_program(r".\srv", None, None, None).is_err());
    }

    #[test]
    fn resolve_not_found_message_points_at_the_arguments_field() {
        let err = resolve_program("uvx --with x pkg", None, Some(OsStr::new("")), None)
            .expect_err("not found");
        assert!(err.to_string().contains("Arguments field"), "{err}");
        let err = resolve_program("nope", None, Some(OsStr::new("")), None).expect_err("not found");
        assert_eq!(err.to_string(), "command 'nope' was not found");
    }

    #[test]
    fn cmd_exe_resolves_from_the_real_path() {
        let path = std::env::var_os("PATH");
        let found = resolve_program(
            "cmd",
            None,
            path.as_deref(),
            std::env::var_os("PATHEXT").as_deref(),
        )
        .expect("cmd");
        assert_eq!(file_name(&found), "cmd.exe");
        assert!(found.is_absolute());
    }

    #[test]
    fn build_command_sets_environment_and_cwd() {
        let dir = TempDir::new();
        let exe = dir.file("srv.exe", "");
        let mut cfg = stdio(exe.to_str().expect("utf8"), &["a b", "c"]);
        cfg.env.insert("MY_VAR".to_owned(), "1".to_owned());
        cfg.cwd = Some(dir.0.to_string_lossy().into_owned());
        let cmd = build_command(&cfg).expect("command");
        let std_cmd = cmd.as_std();
        assert_eq!(std_cmd.get_program(), exe.as_os_str());
        assert_eq!(std_cmd.get_args().collect::<Vec<_>>(), ["a b", "c"]);
        assert_eq!(std_cmd.get_current_dir(), Some(dir.0.as_path()));
        let envs: HashMap<_, _> = std_cmd.get_envs().collect();
        assert_eq!(envs[OsStr::new("MY_VAR")], Some(OsStr::new("1")));
        assert_eq!(envs[OsStr::new("NO_COLOR")], None, "NO_COLOR removed");

        cfg.cwd = Some(dir.0.join("missing").to_string_lossy().into_owned());
        assert!(
            build_command(&cfg)
                .expect_err("bad cwd")
                .to_string()
                .contains("does not exist")
        );
    }

    #[test]
    fn claude_code_variables_are_recognised() {
        assert!(is_claude_env(OsStr::new("CLAUDE_CODE_ENTRYPOINT")));
        assert!(is_claude_env(OsStr::new("claude_code_session")));
        assert!(!is_claude_env(OsStr::new("CLAUDE_API_KEY")));
        assert!(!is_claude_env(OsStr::new("PATH")));
    }

    /// Runs a `.cmd` that echoes its raw argument text, to see what cmd.exe makes of the quoting.
    async fn run_batch(args: &[&str]) -> (String, String) {
        let dir = TempDir::new();
        let script = dir.file("echo args.cmd", "@echo off\r\necho %*\r\n");
        let output = build_command(&stdio(script.to_str().expect("utf8"), args))
            .expect("command")
            .output()
            .await
            .expect("run");
        (
            String::from_utf8_lossy(&output.stdout)
                .trim_end()
                .to_owned(),
            String::from_utf8_lossy(&output.stderr).trim().to_owned(),
        )
    }

    #[tokio::test]
    async fn batch_files_get_their_arguments_quoted_for_cmd() {
        let (out, err) = run_batch(&["plain", "with space", "a&b", "x|y", "(z)", "q^r"]).await;
        assert_eq!(out, r#"plain "with space" "a&b" "x|y" "(z)" "q^r""#);
        assert_eq!(err, "", "nothing was executed as a command");

        let (out, _) = run_batch(&["C:\\Program Files\\My App", ""]).await;
        assert_eq!(out, r#""C:\Program Files\My App" """#);

        let (out, err) = run_batch(&["%USERNAME%"]).await;
        assert!(
            out.contains("USERNAME") && err.is_empty(),
            "no variable expansion: {out}"
        );
    }

    #[tokio::test]
    async fn batch_files_refuse_arguments_that_cannot_be_quoted() {
        let dir = TempDir::new();
        let script = dir.file("a.cmd", "@echo off\r\n");
        let mut cmd = build_command(&stdio(script.to_str().expect("utf8"), &["line1\nline2"]))
            .expect("command");
        let err = cmd.spawn().expect_err("refused");
        assert_eq!(err.kind(), io::ErrorKind::InvalidInput);
    }

    // ----- results -----

    fn result(json: Value) -> CallToolResult {
        serde_json::from_value(json).expect("tool result")
    }

    #[test]
    fn tool_output_joins_text_and_collects_images() {
        let out = tool_output(
            result(json!({"content": [
                {"type": "text", "text": "one"},
                {"type": "image", "data": "QUJD", "mimeType": "image/png"},
                {"type": "text", "text": "two"},
                {"type": "resource", "resource": {"uri": "file:///a.txt", "text": "from a resource"}},
                {"type": "resource", "resource": {"uri": "file:///b.bin", "blob": "AAAA"}},
                {"type": "resource_link", "uri": "file:///c", "name": "c"},
            ], "isError": true})),
            Duration::from_millis(1234),
        );
        assert_eq!(
            out.text,
            "one\ntwo\nfrom a resource\n[resource file:///b.bin]\n[resource file:///c]"
        );
        assert_eq!(out.images.len(), 1);
        assert_eq!(
            (out.images[0].mime.as_str(), out.images[0].data.as_str()),
            ("image/png", "QUJD")
        );
        assert!(out.is_error);
        assert_eq!(out.ms, 1234);
    }

    #[test]
    fn tool_output_falls_back_to_images_then_structured_content() {
        let out = tool_output(
            result(
                json!({"content": [{"type": "image", "data": "QQ==", "mimeType": "image/jpeg"}, {"type": "image", "data": "Qg==", "mimeType": "image/jpeg"}]}),
            ),
            Duration::ZERO,
        );
        assert_eq!(out.text, "[2 image(s) returned]");
        assert!(!out.is_error);

        let out = tool_output(
            result(json!({"content": [], "structuredContent": {"a": 1}})),
            Duration::ZERO,
        );
        assert_eq!(out.text, r#"{"a":1}"#);

        let out = tool_output(
            result(
                json!({"content": [{"type": "text", "text": "t"}], "structuredContent": {"a": 1}}),
            ),
            Duration::ZERO,
        );
        assert_eq!(out.text, "t");
    }

    #[test]
    fn long_output_is_cut_on_a_char_boundary_with_a_note() {
        let short = "é".repeat(MAX_OUTPUT_CHARS);
        assert_eq!(cap_text(short.clone()), short);
        let long = format!("{short}abc");
        let capped = cap_text(long);
        assert_eq!(capped, format!("{short}\n[... truncated 3 chars]"));
    }

    // ----- stderr tail -----

    #[test]
    fn stderr_tail_keeps_the_last_4k_and_whole_characters() {
        let tail = Tail::default();
        tail.push(b"hello ");
        tail.push(b"world");
        assert_eq!(tail.text(), "hello world");

        tail.push("é".repeat(3000).as_bytes());
        let text = tail.text();
        assert!(text.len() <= STDERR_TAIL_BYTES);
        assert!(
            text.chars().all(|c| c == 'é'),
            "no replacement character at the cut"
        );
        assert!(text.len() >= STDERR_TAIL_BYTES - 1);
        tail.clear();
        assert_eq!(tail.text(), "");
    }

    // ----- tool table -----

    fn entry_with_tools(names: &[&str]) -> Entry {
        let mut entry = Entry::new(McpServerConfig {
            enabled: true,
            ..stdio("x", &[])
        });
        entry.status = Status::Ready;
        entry.tools = names
            .iter()
            .map(|name| RawTool {
                name: (*name).to_owned(),
                description: String::new(),
                input_schema: json!({"type": "object", "properties": {}}),
            })
            .collect();
        entry
    }

    #[test]
    fn model_tools_respect_status_exclusion_and_policy_and_resolve_back() {
        let host = McpHost::new(PathBuf::from("unused.json"), silent());
        {
            let mut st = lock(&host.state);
            let mut a = entry_with_tools(&["read", "write_file", "hidden"]);
            a.config
                .tool_policies
                .insert("hidden".to_owned(), "off".to_owned());
            st.servers.insert("a b".to_owned(), a);
            st.servers
                .insert("c".to_owned(), entry_with_tools(&["ping"]));
            let mut stopped = entry_with_tools(&["nope"]);
            stopped.status = Status::Error;
            st.servers.insert("d".to_owned(), stopped);
        }
        let names = |exclude: &[String]| -> Vec<String> {
            host.tools_for_model(exclude)
                .iter()
                .map(|t| t["function"]["name"].as_str().expect("name").to_owned())
                .collect()
        };
        assert_eq!(names(&[]), ["a_b__read", "a_b__write_file", "c__ping"]);
        assert_eq!(names(&["a b".to_owned()]), ["c__ping"]);

        let tools = host.tools_for_model(&[]);
        assert_eq!(tools[0]["type"], "function");
        assert_eq!(tools[0]["function"]["parameters"]["type"], "object");

        let resolved = host.resolve("a_b__write_file").expect("resolves");
        assert_eq!(
            (
                resolved.server.as_str(),
                resolved.tool.as_str(),
                resolved.policy.as_str()
            ),
            ("a b", "write_file", "ask")
        );
        assert_eq!(
            host.resolve("a_b__hidden")
                .expect("off tools still resolve")
                .policy,
            "off"
        );
        assert!(host.resolve("a_b__missing").is_none());
        assert!(host.resolve("a b__read").is_none());
    }

    #[test]
    fn schemas_and_descriptions_are_made_safe_for_the_model() {
        let empty = JsonObject::new();
        assert_eq!(
            schema_value(&empty),
            json!({"type": "object", "properties": {}})
        );
        let mut typed = JsonObject::new();
        typed.insert("type".to_owned(), json!("object"));
        assert_eq!(
            schema_value(&typed),
            json!({"type": "object", "properties": {}})
        );
        let full: JsonObject = serde_json::from_value(
            json!({"type": "object", "properties": {"a": {"type": "string"}}, "required": ["a"]}),
        )
        .expect("schema");
        assert_eq!(schema_value(&full), Value::Object(full.clone()));
    }

    #[tokio::test]
    async fn calls_to_unknown_or_disconnected_tools_fail_clearly() {
        let host = McpHost::new(PathBuf::from("unused.json"), silent());
        {
            let mut st = lock(&host.state);
            let mut off = entry_with_tools(&["read"]);
            off.status = Status::Connecting;
            st.servers.insert("s".to_owned(), off);
        }
        let token = CancellationToken::new();
        let err = host
            .call_tool("s__nothing", json!({}), token.clone())
            .await
            .expect_err("unknown");
        assert!(err.to_string().contains("unknown tool"), "{err}");
        let err = host
            .call_tool("s__read", json!({}), token)
            .await
            .expect_err("not connected");
        assert!(
            err.to_string().contains("not connected (connecting)"),
            "{err}"
        );
    }

    // ----- import -----

    #[tokio::test]
    async fn import_adds_servers_switched_off_and_skips_what_it_cannot_use() {
        let dir = TempDir::new();
        let source = dir.file(
            "claude.json",
            r#"{"numStartups": 3, "mcpServers": {
                "obscura": {"type": "stdio", "command": "C:\\Tools\\Obscura\\obscura.exe", "args": ["mcp"], "env": {}},
                "remote": {"type": "http", "url": "https://example.com/mcp", "headers": {"A": "b"}, "enabled": true},
                "legacy": {"type": "sse", "url": "https://example.com/sse"},
                "have": {"command": "x"},
                "broken": {"args": ["a"]}
            }}"#,
        );
        let host = McpHost::new(dir.0.join("mcp.json"), silent());
        host.add("have", stdio("kept", &[])).await.expect("add");

        let result = host.import_file(&source).await.expect("import");
        assert_eq!(result.added, ["obscura", "remote"]);
        assert_eq!(result.skipped, ["broken", "have", "legacy"]);
        let views = host.list();
        assert_eq!(views.len(), 3);
        for view in &views {
            assert!(
                !view.config.enabled,
                "{} must start switched off",
                view.name
            );
            assert_eq!(view.status, "off");
        }
        let have = views.iter().find(|v| v.name == "have").expect("have");
        assert_eq!(
            have.config.command.as_deref(),
            Some("kept"),
            "existing server untouched"
        );
        assert_eq!(
            McpHost::new(dir.0.join("mcp.json"), silent()).list().len(),
            3,
            "saved"
        );
        assert!(host.import_file(&dir.0.join("missing.json")).await.is_err());
        assert!(host.import_from("firefox").await.is_err());
    }
}
