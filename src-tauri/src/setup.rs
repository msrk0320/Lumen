//! Zero-friction setup helpers for first-time users:
//! - Hardware detection (system RAM + optional NVIDIA GPU VRAM via nvml.dll)
//! - 1-click download & extraction of official `llama.cpp` Windows binaries (`vulkan` / `cuda` / `cpu`)
//! - 1-click starter GGUF model downloads from Hugging Face with resume & progress events.
use crate::model::ModelInfo;
use anyhow::{Context, Result, anyhow, bail};
use futures_util::StreamExt;
use serde::Serialize;
use serde_json::Value;
use std::ffi::c_void;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio_util::sync::CancellationToken;

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct HardwareInfo {
    pub ram_gb: f64,
    pub gpu_name: Option<String>,
    pub vram_gb: Option<f64>,
    /// "vulkan" (recommended default for NVIDIA/AMD/Intel) | "cpu"
    pub recommended_runtime: String,
    /// Recommended starter model id
    pub recommended_model: String,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct StarterModel {
    pub id: String,
    pub name: String,
    pub caption: String,
    pub size_gb: f64,
    pub min_vram_gb: f64,
    pub vision: bool,
    pub repo: String,
    pub file: String,
    pub mmproj: Option<String>,
    pub effort_style: String,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct SetupProgress {
    /// "runtime" | "model" | "extracting" | "done" | "error"
    pub stage: String,
    pub label: String,
    pub downloaded_bytes: u64,
    pub total_bytes: Option<u64>,
    pub percent: Option<f64>,
}

pub fn starter_models() -> Vec<StarterModel> {
    vec![
        StarterModel {
            id: "llama-3.2-3b".into(),
            name: "Llama 3.2 3B".into(),
            caption: "Fastest · Works on any PC (CPU or small GPU)".into(),
            size_gb: 1.9,
            min_vram_gb: 0.0,
            vision: false,
            repo: "bartowski/Llama-3.2-3B-Instruct-GGUF".into(),
            file: "Llama-3.2-3B-Instruct-Q4_K_M.gguf".into(),
            mmproj: None,
            effort_style: "none".into(),
        },
        StarterModel {
            id: "qwen3-4b".into(),
            name: "Qwen3 4B".into(),
            caption: "Smart & compact · Built-in thinking".into(),
            size_gb: 2.4,
            min_vram_gb: 4.0,
            vision: false,
            repo: "unsloth/Qwen3-4B-GGUF".into(),
            file: "Qwen3-4B-Q4_K_M.gguf".into(),
            mmproj: None,
            effort_style: "thinking".into(),
        },
        StarterModel {
            id: "gemma-3-4b".into(),
            name: "Gemma 3 4B Vision".into(),
            caption: "Understands images & text".into(),
            size_gb: 3.2,
            min_vram_gb: 6.0,
            vision: true,
            repo: "unsloth/gemma-3-4b-it-GGUF".into(),
            file: "gemma-3-4b-it-Q4_K_M.gguf".into(),
            mmproj: Some("mmproj-F16.gguf".into()),
            effort_style: "thinking".into(),
        },
        StarterModel {
            id: "qwen3-8b".into(),
            name: "Qwen3 8B".into(),
            caption: "Strongest reasoning · Best for 8 GB+ GPUs".into(),
            size_gb: 4.8,
            min_vram_gb: 7.5,
            vision: false,
            repo: "unsloth/Qwen3-8B-GGUF".into(),
            file: "Qwen3-8B-Q4_K_M.gguf".into(),
            mmproj: None,
            effort_style: "thinking".into(),
        },
    ]
}

// ---------- Hardware detection (Win32 RAM + optional nvml.dll GPU probe) ----------

#[repr(C)]
struct MemoryStatusEx {
    dw_length: u32,
    dw_memory_load: u32,
    ull_total_phys: u64,
    ull_avail_phys: u64,
    ull_total_page_file: u64,
    ull_avail_page_file: u64,
    ull_total_virtual: u64,
    ull_avail_virtual: u64,
    ull_avail_extended_virtual: u64,
}

#[repr(C)]
struct NvmlMemory {
    total: u64,
    free: u64,
    used: u64,
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GlobalMemoryStatusEx(buffer: *mut MemoryStatusEx) -> i32;
    fn LoadLibraryA(name: *const u8) -> isize;
    fn GetProcAddress(module: isize, name: *const u8) -> *const c_void;
    fn FreeLibrary(module: isize) -> i32;
}

fn system_ram_gb() -> f64 {
    let mut mem: MemoryStatusEx = unsafe { std::mem::zeroed() };
    mem.dw_length = size_of::<MemoryStatusEx>() as u32;
    if unsafe { GlobalMemoryStatusEx(&mut mem) } != 0 {
        mem.ull_total_phys as f64 / (1024.0 * 1024.0 * 1024.0)
    } else {
        0.0
    }
}

fn probe_nvidia_nvml() -> Option<(String, f64)> {
    let lib = unsafe { LoadLibraryA(c"nvml.dll".as_ptr().cast()) };
    if lib == 0 {
        return None;
    }
    let res = (|| -> Option<(String, f64)> {
        type InitFn = unsafe extern "C" fn() -> i32;
        type ShutdownFn = unsafe extern "C" fn() -> i32;
        type GetByIdxFn = unsafe extern "C" fn(u32, *mut usize) -> i32;
        type GetNameFn = unsafe extern "C" fn(usize, *mut u8, u32) -> i32;
        type GetMemFn = unsafe extern "C" fn(usize, *mut NvmlMemory) -> i32;

        let sym = |name: &std::ffi::CStr| -> *const c_void {
            unsafe { GetProcAddress(lib, name.as_ptr().cast()) }
        };
        let p_init = sym(c"nvmlInit_v2");
        let p_shut = sym(c"nvmlShutdown");
        let p_dev = sym(c"nvmlDeviceGetHandleByIndex_v2");
        let p_name = sym(c"nvmlDeviceGetName");
        let p_mem = sym(c"nvmlDeviceGetMemoryInfo");
        if p_init.is_null() || p_shut.is_null() || p_dev.is_null() || p_name.is_null() || p_mem.is_null() {
            return None;
        }
        let init: InitFn = unsafe { std::mem::transmute(p_init) };
        let shut: ShutdownFn = unsafe { std::mem::transmute(p_shut) };
        let get_dev: GetByIdxFn = unsafe { std::mem::transmute(p_dev) };
        let get_name: GetNameFn = unsafe { std::mem::transmute(p_name) };
        let get_mem: GetMemFn = unsafe { std::mem::transmute(p_mem) };

        if unsafe { init() } != 0 {
            return None;
        }
        let mut dev: usize = 0;
        let out = if unsafe { get_dev(0, &mut dev) } == 0 {
            let mut buf = [0u8; 96];
            let name = if unsafe { get_name(dev, buf.as_mut_ptr(), buf.len() as u32) } == 0 {
                let len = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
                String::from_utf8_lossy(&buf[..len]).into_owned()
            } else {
                "NVIDIA GPU".into()
            };
            let mut mem = NvmlMemory { total: 0, free: 0, used: 0 };
            if unsafe { get_mem(dev, &mut mem) } == 0 {
                Some((name, mem.total as f64 / (1024.0 * 1024.0 * 1024.0)))
            } else {
                Some((name, 0.0))
            }
        } else {
            None
        };
        unsafe { shut() };
        out
    })();
    unsafe { FreeLibrary(lib) };
    res
}

pub fn detect_hardware() -> HardwareInfo {
    let ram_gb = (system_ram_gb() * 10.0).round() / 10.0;
    let nv = probe_nvidia_nvml();
    let (gpu_name, vram_gb) = match nv {
        Some((n, v)) => (Some(n), Some((v * 10.0).round() / 10.0)),
        None => (None, None),
    };
    let recommended_runtime = "vulkan".to_owned();
    let recommended_model = match vram_gb {
        Some(v) if v >= 8.0 => "qwen3-8b".into(),
        Some(v) if v >= 4.0 => "qwen3-4b".into(),
        _ if ram_gb >= 16.0 => "qwen3-4b".into(),
        _ => "llama-3.2-3b".into(),
    };
    HardwareInfo {
        ram_gb,
        gpu_name,
        vram_gb,
        recommended_runtime,
        recommended_model,
    }
}

// ---------- Managed download coordinator ----------

pub struct SetupManager {
    http: reqwest::Client,
    active_cancel: Mutex<Option<CancellationToken>>,
}

impl SetupManager {
    pub fn new() -> Arc<Self> {
        let http = reqwest::Client::builder()
            .user_agent("Lumen/0.1.0")
            .connect_timeout(Duration::from_secs(15))
            .build()
            .expect("HTTP client");
        Arc::new(Self {
            http,
            active_cancel: Mutex::new(None),
        })
    }

    pub fn cancel(&self) {
        if let Ok(mut slot) = self.active_cancel.lock()
            && let Some(t) = slot.take()
        {
            t.cancel();
        }
    }

    fn begin_token(&self) -> Result<CancellationToken> {
        let mut slot = self.active_cancel.lock().map_err(|_| anyhow!("lock poisoned"))?;
        if slot.is_some() {
            bail!("A download is already in progress.");
        }
        let tok = CancellationToken::new();
        *slot = Some(tok.clone());
        Ok(tok)
    }

    fn end_token(&self) {
        if let Ok(mut slot) = self.active_cancel.lock() {
            *slot = None;
        }
    }

    /// Downloads official `llama.cpp` Windows binaries (`vulkan` | `cuda` | `cpu`) into `runtime_dir`
    /// and returns the path to `llama-server.exe`.
    pub async fn install_runtime<F>(
        &self,
        runtime_dir: &Path,
        variant: &str,
        emit: F,
    ) -> Result<PathBuf>
    where
        F: Fn(SetupProgress) + Send + Sync,
    {
        let existing = runtime_dir.join("llama-server.exe");
        if existing.is_file() {
            return Ok(existing);
        }
        let token = self.begin_token()?;
        let res = self.install_runtime_inner(runtime_dir, variant, &token, &emit).await;
        self.end_token();
        if let Err(err) = &res {
            emit(SetupProgress {
                stage: "error".into(),
                label: err.to_string(),
                downloaded_bytes: 0,
                total_bytes: None,
                percent: None,
            });
        }
        res
    }

    async fn install_runtime_inner<F>(
        &self,
        runtime_dir: &Path,
        variant: &str,
        token: &CancellationToken,
        emit: &F,
    ) -> Result<PathBuf>
    where
        F: Fn(SetupProgress) + Send + Sync,
    {
        fs::create_dir_all(runtime_dir).context("creating runtime folder")?;
        emit(SetupProgress {
            stage: "runtime".into(),
            label: "Finding latest llama.cpp release…".into(),
            downloaded_bytes: 0,
            total_bytes: None,
            percent: None,
        });
        let rels: Value = tokio::select! {
            r = self.http.get("https://api.github.com/repos/ggml-org/llama.cpp/releases?per_page=8").send() => {
                r.context("Could not reach GitHub releases")?.error_for_status()?.json().await?
            }
            _ = token.cancelled() => bail!("Cancelled"),
        };
        let assets = select_llama_assets(&rels, variant)?;

        for (idx, (name, url)) in assets.iter().enumerate() {
            let tmp = runtime_dir.join(format!("{name}.part"));
            let label = if assets.len() > 1 {
                format!("Downloading engine ({}/{}) — {name}", idx + 1, assets.len())
            } else {
                format!("Downloading AI engine ({variant})")
            };
            self.download_file(
                DownloadReq { url, dest: &tmp, stage: "runtime", label: &label, allow_resume: false },
                token,
                emit,
            )
            .await?;

            emit(SetupProgress {
                stage: "extracting".into(),
                label: format!("Unpacking {name}…"),
                downloaded_bytes: 0,
                total_bytes: None,
                percent: None,
            });
            let tmp_clone = tmp.clone();
            let dir_clone = runtime_dir.to_path_buf();
            tokio::task::spawn_blocking(move || extract_zip(&tmp_clone, &dir_clone))
                .await
                .context("unpack task failed")??;
            let _ = fs::remove_file(&tmp);
        }

        let exe = runtime_dir.join("llama-server.exe");
        if !exe.is_file() {
            bail!("llama-server.exe was not found in the downloaded archive.");
        }
        Ok(exe)
    }

    /// Downloads a curated starter GGUF model (and optional `mmproj`) into `models_dir` with resume.
    pub async fn download_starter_model<F>(
        &self,
        models_dir: &Path,
        model_id: &str,
        emit: F,
    ) -> Result<ModelInfo>
    where
        F: Fn(SetupProgress) + Send + Sync,
    {
        let starter = starter_models()
            .into_iter()
            .find(|m| m.id == model_id)
            .ok_or_else(|| anyhow!("Unknown starter model: {model_id}"))?;
        let token = self.begin_token()?;
        let res = self.download_model_inner(models_dir, &starter, &token, &emit).await;
        self.end_token();
        if let Err(err) = &res {
            emit(SetupProgress {
                stage: "error".into(),
                label: err.to_string(),
                downloaded_bytes: 0,
                total_bytes: None,
                percent: None,
            });
        }
        res
    }

    async fn download_model_inner<F>(
        &self,
        models_dir: &Path,
        starter: &StarterModel,
        token: &CancellationToken,
        emit: &F,
    ) -> Result<ModelInfo>
    where
        F: Fn(SetupProgress) + Send + Sync,
    {
        let folder = models_dir.join(&starter.id);
        fs::create_dir_all(&folder).context("creating models folder")?;

        let model_path = folder.join(&starter.file);
        if !model_path.is_file() {
            let part = folder.join(format!("{}.part", starter.file));
            let url = format!(
                "https://huggingface.co/{}/resolve/main/{}?download=true",
                starter.repo, starter.file
            );
            let label = format!("Downloading {}", starter.name);
            self.download_file(
                DownloadReq { url: &url, dest: &part, stage: "model", label: &label, allow_resume: true },
                token,
                emit,
            )
            .await?;
            fs::rename(&part, &model_path).context("finalizing model file")?;
        }

        let mut mmproj_path = String::new();
        if let Some(mm) = &starter.mmproj {
            let mm_dst = folder.join(mm);
            if !mm_dst.is_file() {
                let mm_part = folder.join(format!("{mm}.part"));
                let url = format!(
                    "https://huggingface.co/{}/resolve/main/{mm}?download=true",
                    starter.repo
                );
                let label = format!("Downloading {} vision adapter", starter.name);
                self.download_file(
                    DownloadReq { url: &url, dest: &mm_part, stage: "model", label: &label, allow_resume: true },
                    token,
                    emit,
                )
                .await?;
                fs::rename(&mm_part, &mm_dst).context("finalizing mmproj file")?;
            }
            mmproj_path = mm_dst.to_string_lossy().into_owned();
        }

        emit(SetupProgress {
            stage: "done".into(),
            label: format!("{} is ready", starter.name),
            downloaded_bytes: 0,
            total_bytes: None,
            percent: Some(100.0),
        });

        Ok(ModelInfo {
            id: starter.id.clone(),
            name: starter.name.clone(),
            alias: starter.id.clone(),
            caption: format!("{} · GGUF", if starter.vision { "Vision" } else { "Q4_K_M" }),
            kind: "gguf".into(),
            bat: String::new(),
            bat_args: Vec::new(),
            gguf_path: model_path.to_string_lossy().into_owned(),
            mmproj_path,
            gen_tps: 0.0,
            prompt_tps: 0.0,
            vram: format!("~{:.1} GB file", starter.size_gb),
            effort_style: starter.effort_style.clone(),
        })
    }

    async fn download_file<F>(
        &self,
        req_cfg: DownloadReq<'_>,
        token: &CancellationToken,
        emit: &F,
    ) -> Result<()>
    where
        F: Fn(SetupProgress) + Send + Sync,
    {
        let DownloadReq { url, dest, stage, label, allow_resume } = req_cfg;
        let existing_len = if allow_resume && dest.is_file() {
            fs::metadata(dest).map_or(0, |m| m.len())
        } else {
            let _ = fs::remove_file(dest);
            0
        };

        let mut req = self.http.get(url);
        if existing_len > 0 {
            req = req.header(reqwest::header::RANGE, format!("bytes={existing_len}-"));
        }

        let resp = tokio::select! {
            r = req.send() => r.with_context(|| format!("Download failed: {url}"))?,
            _ = token.cancelled() => bail!("Cancelled"),
        };

        let (mut downloaded, mut file) = if resp.status() == reqwest::StatusCode::PARTIAL_CONTENT {
            let f = OpenOptions::new().append(true).open(dest)?;
            (existing_len, f)
        } else if resp.status().is_success() {
            let f = File::create(dest)?;
            (0u64, f)
        } else if resp.status() == reqwest::StatusCode::RANGE_NOT_SATISFIABLE && existing_len > 0 {
            return Ok(());
        } else {
            bail!("Download failed with HTTP {}", resp.status());
        };

        let total = resp.content_length().map(|n| n + downloaded);
        let mut stream = resp.bytes_stream();
        let mut last_emit = Instant::now() - Duration::from_secs(1);

        loop {
            let next = tokio::select! {
                chunk = stream.next() => chunk,
                _ = token.cancelled() => bail!("Cancelled"),
            };
            let Some(chunk) = next else { break };
            let bytes = chunk.context("Network error during download")?;
            file.write_all(&bytes)?;
            downloaded += bytes.len() as u64;
            if last_emit.elapsed() >= Duration::from_millis(120) {
                last_emit = Instant::now();
                emit(SetupProgress {
                    stage: stage.into(),
                    label: label.into(),
                    downloaded_bytes: downloaded,
                    total_bytes: total,
                    percent: total.filter(|&t| t > 0).map(|t| (downloaded as f64 * 100.0) / t as f64),
                });
            }
        }
        file.flush()?;
        emit(SetupProgress {
            stage: stage.into(),
            label: label.into(),
            downloaded_bytes: downloaded,
            total_bytes: total,
            percent: Some(100.0),
        });
        Ok(())
    }
}

struct DownloadReq<'a> {
    url: &'a str,
    dest: &'a Path,
    stage: &'a str,
    label: &'a str,
    allow_resume: bool,
}

fn select_llama_assets(rels: &Value, variant: &str) -> Result<Vec<(String, String)>> {
    let arr = rels
        .as_array()
        .ok_or_else(|| anyhow!("Unexpected GitHub releases response"))?;
    let rel = arr
        .iter()
        .find(|r| {
            r.get("tag_name")
                .and_then(Value::as_str)
                .is_some_and(|t| t.starts_with('b') && t[1..].bytes().all(|b| b.is_ascii_digit()))
        })
        .ok_or_else(|| anyhow!("No llama.cpp build found on GitHub"))?;
    let assets = rel
        .get("assets")
        .and_then(Value::as_array)
        .ok_or_else(|| anyhow!("Release has no assets"))?;

    let find = |needle: &str| -> Result<(String, String)> {
        for a in assets {
            if let (Some(name), Some(url)) = (
                a.get("name").and_then(Value::as_str),
                a.get("browser_download_url").and_then(Value::as_str),
            ) && name.contains(needle)
                && name.ends_with(".zip")
            {
                return Ok((name.to_owned(), url.to_owned()));
            }
        }
        bail!("Missing Windows {variant} asset ({needle}) in latest llama.cpp release");
    };

    match variant {
        "cuda" => Ok(vec![
            find("bin-win-cuda-12.4-x64")?,
            find("cudart-llama-bin-win-cuda-12.4-x64")?,
        ]),
        "cpu" => Ok(vec![find("bin-win-cpu-x64")?]),
        _ => Ok(vec![find("bin-win-vulkan-x64")?]),
    }
}

fn extract_zip(zip_path: &Path, dest: &Path) -> Result<()> {
    let file = File::open(zip_path).with_context(|| format!("opening {}", zip_path.display()))?;
    let mut archive = zip::ZipArchive::new(file).context("reading zip archive")?;
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i)?;
        let Some(rel) = entry.enclosed_name() else {
            continue;
        };
        let out_path = dest.join(rel);
        if entry.is_dir() {
            fs::create_dir_all(&out_path)?;
        } else {
            if let Some(parent) = out_path.parent() {
                fs::create_dir_all(parent)?;
            }
            let mut out_file = File::create(&out_path)?;
            io::copy(&mut entry, &mut out_file)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selects_vulkan_cpu_and_cuda_assets() {
        let sample = serde_json::json!([
            { "tag_name": "v1.1.1", "assets": [] },
            {
                "tag_name": "b13145",
                "assets": [
                    { "name": "llama-b13145-bin-win-vulkan-x64.zip", "browser_download_url": "https://example.com/vulkan.zip" },
                    { "name": "llama-b13145-bin-win-cpu-x64.zip", "browser_download_url": "https://example.com/cpu.zip" },
                    { "name": "llama-b13145-bin-win-cuda-12.4-x64.zip", "browser_download_url": "https://example.com/cuda.zip" },
                    { "name": "cudart-llama-bin-win-cuda-12.4-x64.zip", "browser_download_url": "https://example.com/cudart.zip" }
                ]
            }
        ]);
        let v = select_llama_assets(&sample, "vulkan").unwrap();
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].0, "llama-b13145-bin-win-vulkan-x64.zip");

        let c = select_llama_assets(&sample, "cuda").unwrap();
        assert_eq!(c.len(), 2);
        assert_eq!(c[1].0, "cudart-llama-bin-win-cuda-12.4-x64.zip");
    }

    #[test]
    fn hardware_detection_returns_sane_recommendations() {
        let hw = detect_hardware();
        assert!(hw.ram_gb > 0.0);
        assert!(!hw.recommended_model.is_empty());
    }
}
