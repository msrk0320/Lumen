mod chat;
mod documents;
mod gpu;
mod mcp;
mod model;
mod providers;
mod server;
mod setup;
mod store;

use chat::{ChatEngine, ChatEvent};
use mcp::McpHost;
use model::*;
use serde::Serialize;
use server::{ServerConfig, ServerControl};
use setup::{HardwareInfo, SetupManager, StarterModel};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use store::Store;
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, RunEvent, State, WebviewUrl, WebviewWindow, WebviewWindowBuilder, WindowEvent};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutEvent, ShortcutState};

const DEFAULT_TRAY_UNLOAD_SECS: u64 = 20;
const QUICK_UNLOAD_SECS: u64 = 15;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetCurrentProcess() -> isize;
    fn SetProcessWorkingSetSizeEx(process: isize, min: usize, max: usize, flags: u32) -> i32;
}

/// Asks Windows to trim unused working-set pages from the Rust process when hidden in the tray.
fn trim_working_set() {
    // SAFETY: GetCurrentProcess returns a pseudo-handle; (-1, -1) requests a standard OS trim.
    unsafe {
        SetProcessWorkingSetSizeEx(GetCurrentProcess(), usize::MAX, usize::MAX, 0);
    }
}

struct AppState {
    data_dir: PathBuf,
    portable: bool,
    store: Arc<Store>,
    server: Arc<ServerControl>,
    mcp: Arc<McpHost>,
    chat: Arc<ChatEngine>,
    setup: Arc<SetupManager>,
    webview_dir: PathBuf,
    browser_args: String,
    exiting: AtomicBool,
    main_hide_gen: AtomicU64,
    quick_hide_gen: AtomicU64,
    pending_quick: Mutex<Option<String>>,
}

type R<T> = Result<T, String>;

fn e<E: std::fmt::Display>(err: E) -> String {
    format!("{err:#}")
}

/// Portable-first data directory (matches FlickDisplay):
/// 1. `LUMEN_DATA` env override (for tests or custom layouts).
/// 2. `<exe_dir>/data` when next to the executable is writable (portable mode).
/// 3. `%APPDATA%/Lumen` when installed in a read-only folder like `Program Files`.
fn resolve_data_dir() -> (PathBuf, bool) {
    if let Some(env_dir) = std::env::var_os("LUMEN_DATA") {
        return (PathBuf::from(env_dir), true);
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(exe_dir) = exe.parent()
    {
        let candidate = exe_dir.join("data");
        if is_dir_writable(&candidate) {
            return (candidate, true);
        }
    }
    let fallback = dirs::config_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("Lumen");
    (fallback, false)
}

fn is_dir_writable(dir: &Path) -> bool {
    if std::fs::create_dir_all(dir).is_err() {
        return false;
    }
    let probe = dir.join(".lumen-write-probe");
    if std::fs::write(&probe, b"").is_ok() {
        let _ = std::fs::remove_file(&probe);
        true
    } else {
        false
    }
}

fn server_config_from(settings: &Settings, data_dir: &Path) -> ServerConfig {
    let local_url = settings
        .providers
        .iter()
        .find(|p| p.mode == "managed")
        .map(|p| p.base_url.trim())
        .filter(|u| !u.is_empty())
        .unwrap_or("http://127.0.0.1:8080");
    let log_path = if settings.server_log_path.trim().is_empty() {
        data_dir.join("llama-server.log")
    } else {
        PathBuf::from(settings.server_log_path.trim())
    };
    ServerConfig {
        base_url: local_url.to_owned(),
        api_key: String::new(),
        llama_server_path: settings.llama_server_path.clone(),
        llama_extra_args: settings.llama_extra_args.clone(),
        log_path,
        stop_on_quit: settings.stop_server_on_quit,
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct DataDirInfo {
    path: String,
    portable: bool,
}

#[tauri::command]
fn get_data_dir_info(state: State<'_, AppState>) -> DataDirInfo {
    DataDirInfo {
        path: state.data_dir.to_string_lossy().into_owned(),
        portable: state.portable,
    }
}

#[tauri::command]
fn open_data_dir(state: State<'_, AppState>) -> R<()> {
    let _ = std::fs::create_dir_all(&state.data_dir);
    std::process::Command::new("explorer.exe")
        .arg(&state.data_dir)
        .spawn()
        .map_err(e)?;
    Ok(())
}

// ---------- settings ----------

#[tauri::command]
fn get_settings(state: State<'_, AppState>) -> Settings {
    state.store.settings()
}

#[tauri::command]
fn set_settings(app: AppHandle, state: State<'_, AppState>, settings: Settings) -> R<Settings> {
    let old = state.store.settings();
    // Register a new shortcut before saving, so a key that can't be registered is never stored.
    let shortcut_changed = old.quick_entry_shortcut != settings.quick_entry_shortcut;
    if shortcut_changed {
        register_quick_shortcut(&app, Some(&old.quick_entry_shortcut), &settings.quick_entry_shortcut)?;
    }
    if let Err(err) = state.store.set_settings(&settings) {
        if shortcut_changed {
            let _ = register_quick_shortcut(&app, Some(&settings.quick_entry_shortcut), &old.quick_entry_shortcut);
        }
        return Err(e(err));
    }
    let saved = state.store.settings();
    state.server.set_idle_minutes(saved.idle_stop_minutes);
    state.server.configure(server_config_from(&saved, &state.data_dir));
    let server = state.server.clone();
    tauri::async_runtime::spawn(async move {
        server.refresh().await;
    });
    Ok(saved)
}

// ---------- conversations ----------

#[tauri::command]
fn list_conversations(state: State<'_, AppState>) -> Vec<ConvMeta> {
    state.store.list_conversations()
}

#[tauri::command(async)]
fn get_conversation(state: State<'_, AppState>, id: String) -> R<Conversation> {
    state.store.get_conversation(&id).map_err(e)
}

/// Saves metadata changes made in the UI (title, pin, model, effort, connectors, project).
/// Messages always come from the stored copy, so a UI save can never drop a reply in progress.
#[tauri::command(async)]
fn update_conversation(state: State<'_, AppState>, conv: Conversation) -> R<Conversation> {
    let mut stored = state.store.get_conversation(&conv.id).map_err(e)?;
    stored.title = conv.title;
    stored.pinned = conv.pinned;
    stored.provider_id = conv.provider_id;
    stored.model = conv.model;
    stored.effort = conv.effort;
    stored.mcp_off = conv.mcp_off;
    stored.project_id = conv.project_id;
    stored.updated_at = now_ms();
    state.store.save_conversation(&stored).map_err(e)?;
    Ok(stored)
}

#[tauri::command(async)]
fn delete_conversation(state: State<'_, AppState>, id: String) -> R<()> {
    state.chat.stop(&id);
    state.store.delete_conversation(&id).map_err(e)
}

#[tauri::command(async)]
fn search_conversations(state: State<'_, AppState>, query: String) -> R<Vec<SearchHit>> {
    Ok(state.store.search(&query, 50))
}

// ---------- chat ----------

fn spawn_turn(state: &AppState, conv_id: String) -> R<()> {
    if state.chat.running_ids().contains(&conv_id) {
        return Err("This chat is still answering.".into());
    }
    let chat = state.chat.clone();
    tauri::async_runtime::spawn(async move {
        if let Err(err) = chat.run_turn(conv_id.clone()).await {
            eprintln!("lumen: turn for {conv_id} failed: {err:#}");
        }
    });
    Ok(())
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct NewChat {
    project_id: Option<String>,
    #[serde(default)]
    provider_id: String,
    model: String,
    effort: String,
    mcp_off: Vec<String>,
    text: String,
    attachments: Vec<Attachment>,
}

#[tauri::command(async)]
fn start_chat(state: State<'_, AppState>, chat: NewChat) -> R<Conversation> {
    let settings = state.store.settings();
    let now = now_ms();
    let mut conv = Conversation {
        id: new_id(),
        created_at: now,
        updated_at: now,
        project_id: chat.project_id,
        provider_id: if chat.provider_id.is_empty() { settings.default_provider } else { chat.provider_id },
        model: if chat.model.is_empty() { settings.default_model } else { chat.model },
        effort: if chat.effort.is_empty() { settings.default_effort } else { chat.effort },
        mcp_off: chat.mcp_off,
        ..Default::default()
    };
    conv.messages.push(Message::User(UserMsg { id: new_id(), text: chat.text, attachments: chat.attachments, at: now }));
    conv.title = chat::title_from(&conv);
    state.store.save_conversation(&conv).map_err(e)?;
    spawn_turn(&state, conv.id.clone())?;
    Ok(conv)
}

#[tauri::command(async)]
fn send_message(state: State<'_, AppState>, conv_id: String, text: String, attachments: Vec<Attachment>) -> R<Conversation> {
    if state.chat.running_ids().contains(&conv_id) {
        return Err("This chat is still answering.".into());
    }
    let mut conv = state.store.get_conversation(&conv_id).map_err(e)?;
    conv.messages.push(Message::User(UserMsg { id: new_id(), text, attachments, at: now_ms() }));
    conv.updated_at = now_ms();
    state.store.save_conversation(&conv).map_err(e)?;
    spawn_turn(&state, conv_id)?;
    Ok(conv)
}

/// Drops the last reply and answers the last user message again.
#[tauri::command(async)]
fn regenerate(state: State<'_, AppState>, conv_id: String) -> R<Conversation> {
    if state.chat.running_ids().contains(&conv_id) {
        return Err("This chat is still answering.".into());
    }
    let mut conv = state.store.get_conversation(&conv_id).map_err(e)?;
    while matches!(conv.messages.last(), Some(Message::Assistant(_))) {
        conv.messages.pop();
    }
    if conv.messages.is_empty() {
        return Err("Nothing to answer.".into());
    }
    conv.updated_at = now_ms();
    state.store.save_conversation(&conv).map_err(e)?;
    spawn_turn(&state, conv_id)?;
    Ok(conv)
}

/// Replaces a user message's text, drops everything after it and answers again.
#[tauri::command(async)]
fn edit_message(state: State<'_, AppState>, conv_id: String, msg_id: String, text: String) -> R<Conversation> {
    if state.chat.running_ids().contains(&conv_id) {
        return Err("This chat is still answering.".into());
    }
    let mut conv = state.store.get_conversation(&conv_id).map_err(e)?;
    let idx = conv.messages.iter().position(|m| m.id() == msg_id).ok_or("Message not found")?;
    match &mut conv.messages[idx] {
        Message::User(u) => u.text = text,
        Message::Assistant(_) => return Err("Only your own messages can be edited.".into()),
    }
    conv.messages.truncate(idx + 1);
    conv.updated_at = now_ms();
    state.store.save_conversation(&conv).map_err(e)?;
    spawn_turn(&state, conv_id)?;
    Ok(conv)
}

#[tauri::command]
fn stop_chat(state: State<'_, AppState>, conv_id: String) {
    state.chat.stop(&conv_id);
}

#[tauri::command]
fn running_chats(state: State<'_, AppState>) -> Vec<String> {
    state.chat.running_ids()
}

#[tauri::command]
fn answer_approval(state: State<'_, AppState>, call_id: String, decision: String) {
    state.chat.answer_approval(&call_id, &decision);
}

// ---------- projects ----------

#[tauri::command]
fn list_projects(state: State<'_, AppState>) -> Vec<Project> {
    state.store.list_projects()
}

#[tauri::command]
fn save_project(state: State<'_, AppState>, mut project: Project) -> R<Project> {
    let now = now_ms();
    if project.id.is_empty() {
        project.id = new_id();
        project.created_at = now;
    }
    project.updated_at = now;
    state.store.save_project(&project).map_err(e)?;
    Ok(project)
}

#[tauri::command]
fn delete_project(state: State<'_, AppState>, id: String) -> R<()> {
    state.store.delete_project(&id).map_err(e)
}

// ---------- model server ----------

#[tauri::command]
fn server_catalog(state: State<'_, AppState>) -> Vec<ModelInfo> {
    state.server.local_catalog()
}

#[tauri::command]
fn server_status(state: State<'_, AppState>) -> ServerStatus {
    state.server.status()
}

#[tauri::command]
async fn server_start(state: State<'_, AppState>, model_id: String) -> R<ServerStatus> {
    state.server.start(&model_id).await.map_err(e)
}

#[tauri::command]
async fn server_stop(state: State<'_, AppState>) -> R<ServerStatus> {
    state.chat.stop_all();
    state.server.stop().await.map_err(e)
}

#[tauri::command]
fn server_log_tail(state: State<'_, AppState>) -> String {
    state.server.log_tail(200_000)
}

#[tauri::command]
fn save_models(state: State<'_, AppState>, models: Vec<ModelInfo>) -> R<Vec<ModelInfo>> {
    state.store.set_models(&models).map_err(e)?;
    state.server.set_catalog(models.clone());
    Ok(models)
}

#[tauri::command(async)]
fn scan_gguf_folder(state: State<'_, AppState>, folder: String) -> R<Vec<ModelInfo>> {
    let found = server::scan_gguf_folder(Path::new(&folder)).map_err(e)?;
    // Preserve any existing custom .bat entries while replacing previously scanned GGUF entries.
    let mut merged: Vec<ModelInfo> = state
        .store
        .models()
        .into_iter()
        .filter(|m| m.kind == "bat" || (!m.bat.is_empty() && m.gguf_path.is_empty()))
        .collect();
    merged.extend(found);
    state.store.set_models(&merged).map_err(e)?;
    state.server.set_catalog(merged.clone());
    Ok(merged)
}

#[tauri::command]
async fn refresh_provider_models(state: State<'_, AppState>, provider_id: String) -> R<Settings> {
    let profile = state
        .store
        .settings()
        .providers
        .into_iter()
        .find(|p| p.id == provider_id)
        .ok_or_else(|| format!("Unknown provider: {provider_id}"))?;
    if profile.mode != "external" {
        return Ok(state.store.settings());
    }
    let models = state.server.fetch_provider_models(&profile).await.map_err(e)?;
    let mut settings = state.store.settings();
    if let Some(slot) = settings.providers.iter_mut().find(|p| p.id == provider_id) {
        slot.models = models.clone();
    }
    if settings.default_provider == provider_id
        && !models.is_empty()
        && (settings.default_model.trim().is_empty()
            || !models.iter().any(|m| m.id == settings.default_model))
    {
        settings.default_model = models[0].id.clone();
    }
    state.store.set_settings(&settings).map_err(e)?;
    Ok(state.store.settings())
}

#[tauri::command]
async fn refresh_remote_models(state: State<'_, AppState>) -> R<Vec<ModelInfo>> {
    let settings = state.store.settings();
    if let Some(profile) = settings
        .providers
        .iter()
        .find(|p| p.id == settings.default_provider && p.mode == "external")
        .cloned()
    {
        let models = state.server.fetch_provider_models(&profile).await.map_err(e)?;
        let mut updated = state.store.settings();
        if let Some(slot) = updated.providers.iter_mut().find(|p| p.id == profile.id) {
            slot.models = models.clone();
        }
        state.store.set_settings(&updated).map_err(e)?;
        return Ok(models);
    }
    state.server.refresh_remote_models().await.map_err(e)
}

#[tauri::command]
async fn detect_environment(state: State<'_, AppState>) -> R<DetectedEnvironment> {
    Ok(state.server.detect_environment().await)
}

#[tauri::command]
fn get_hardware_info() -> HardwareInfo {
    setup::detect_hardware()
}

#[tauri::command]
async fn get_gpu_telemetry() -> Option<gpu::GpuTelemetry> {
    tokio::task::spawn_blocking(gpu::probe_gpu).await.ok().flatten()
}

#[tauri::command]
fn list_starter_models() -> Vec<StarterModel> {
    setup::starter_models()
}

#[tauri::command]
async fn setup_local_ai(
    app: AppHandle,
    state: State<'_, AppState>,
    runtime_variant: String,
    model_id: String,
) -> R<Vec<ModelInfo>> {
    let runtime_dir = state.data_dir.join("runtime");
    let models_dir = if state.store.settings().models_dir.trim().is_empty() {
        state.data_dir.join("models")
    } else {
        PathBuf::from(state.store.settings().models_dir.trim())
    };

    let mut settings = state.store.settings();
    let has_llama = !settings.llama_server_path.trim().is_empty()
        && Path::new(settings.llama_server_path.trim()).is_file();

    let exe_path = if has_llama {
        PathBuf::from(settings.llama_server_path.trim())
    } else {
        let h = app.clone();
        state
            .setup
            .install_runtime(&runtime_dir, &runtime_variant, move |p| {
                let _ = h.emit("setup-progress", p);
            })
            .await
            .map_err(e)?
    };

    let h = app.clone();
    let model = state
        .setup
        .download_starter_model(&models_dir, &model_id, move |p| {
            let _ = h.emit("setup-progress", p);
        })
        .await
        .map_err(e)?;

    settings.backend_mode = "managed".into();
    settings.default_provider = "local".into();
    if let Some(local) = settings.providers.iter_mut().find(|p| p.id == "local") {
        local.enabled = true;
    } else {
        settings.providers.insert(0, ProviderProfile::local_default());
    }
    settings.llama_server_path = exe_path.to_string_lossy().into_owned();
    if settings.models_dir.trim().is_empty() {
        settings.models_dir = models_dir.to_string_lossy().into_owned();
    }
    settings.default_model = model.id.clone();
    state.store.set_settings(&settings).map_err(e)?;
    let settings = state.store.settings();
    state.server.configure(server_config_from(&settings, &state.data_dir));

    let mut models: Vec<ModelInfo> = state
        .store
        .models()
        .into_iter()
        .filter(|m| m.id != model.id)
        .collect();
    models.insert(0, model);
    state.store.set_models(&models).map_err(e)?;
    state.server.set_catalog(models.clone());
    let _ = app.emit("settings-updated", &settings);
    Ok(models)
}

#[tauri::command]
fn cancel_setup(state: State<'_, AppState>) {
    state.setup.cancel();
}

// ---------- MCP ----------

#[tauri::command]
fn mcp_list(state: State<'_, AppState>) -> Vec<McpServerView> {
    state.mcp.list()
}

#[tauri::command]
async fn mcp_add(state: State<'_, AppState>, name: String, config: McpServerConfig) -> R<()> {
    state.mcp.add(&name, config).await.map_err(e)
}

#[tauri::command]
async fn mcp_update(state: State<'_, AppState>, name: String, config: McpServerConfig) -> R<()> {
    state.mcp.update(&name, config).await.map_err(e)
}

#[tauri::command]
async fn mcp_remove(state: State<'_, AppState>, name: String) -> R<()> {
    state.mcp.remove(&name).await.map_err(e)
}

#[tauri::command]
async fn mcp_set_enabled(state: State<'_, AppState>, name: String, enabled: bool) -> R<()> {
    state.mcp.set_enabled(&name, enabled).await.map_err(e)
}

#[tauri::command]
fn mcp_set_tool_policy(state: State<'_, AppState>, server: String, tool: String, policy: String) -> R<()> {
    state.mcp.set_tool_policy(&server, &tool, &policy).map_err(e)
}

#[tauri::command]
async fn mcp_restart(state: State<'_, AppState>, name: String) -> R<()> {
    state.mcp.restart(&name).await.map_err(e)
}

#[tauri::command]
async fn mcp_import(state: State<'_, AppState>, source: String) -> R<ImportResult> {
    state.mcp.import_from(&source).await.map_err(e)
}

#[tauri::command]
fn mcp_parse(text: String) -> R<std::collections::BTreeMap<String, McpServerConfig>> {
    McpHost::parse_pasted(&text).map_err(e)
}

// ---------- files ----------

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ReadFiles {
    files: Vec<Attachment>,
    skipped: Vec<String>,
}

#[tauri::command]
async fn read_files(paths: Vec<String>) -> R<ReadFiles> {
    tokio::task::spawn_blocking(move || {
        let mut out = ReadFiles { files: Vec::new(), skipped: Vec::new() };
        for p in paths {
            match documents::read_attachment(Path::new(&p)) {
                Ok(a) => out.files.push(a),
                Err(msg) => out.skipped.push(msg),
            }
        }
        out
    })
    .await
    .map_err(e)
}

#[tauri::command(async)]
fn write_text_file(path: String, content: String) -> R<()> {
    std::fs::write(&path, content).map_err(e)
}

// ---------- windows ----------

fn tray_unload_delay() -> Duration {
    let secs = std::env::var("LUMEN_UNLOAD_SECS")
        .ok()
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(DEFAULT_TRAY_UNLOAD_SECS);
    Duration::from_secs(secs)
}

fn build_main_window(app: &AppHandle) -> tauri::Result<WebviewWindow> {
    let state = app.state::<AppState>();
    let settings = state.store.settings();
    let ground = if settings.theme == "dark" {
        tauri::window::Color(13, 14, 17, 255)
    } else {
        tauri::window::Color(244, 241, 236, 255)
    };
    WebviewWindowBuilder::new(app, "main", WebviewUrl::App("index.html".into()))
        .title("Lumen")
        .inner_size(1320.0, 860.0)
        .min_inner_size(900.0, 600.0)
        .decorations(false)
        .shadow(true)
        .background_color(ground)
        .data_directory(state.webview_dir.clone())
        .additional_browser_args(&state.browser_args)
        .center()
        .build()
}

fn position_quick(q: &WebviewWindow) {
    let _ = q.center();
    if let Ok(Some(m)) = q.current_monitor() {
        // Upper third of the screen, like a launcher bar.
        let size = m.size();
        let pos = m.position();
        if let Ok(qs) = q.outer_size() {
            let x = pos.x + (size.width as i32 - qs.width as i32) / 2;
            let y = pos.y + size.height as i32 / 4;
            let _ = q.set_position(tauri::PhysicalPosition::new(x, y));
        }
    }
}

fn build_quick_window(app: &AppHandle) -> tauri::Result<WebviewWindow> {
    let state = app.state::<AppState>();
    let q = WebviewWindowBuilder::new(app, "quick", WebviewUrl::App("index.html".into()))
        .title("Lumen quick entry")
        .inner_size(720.0, 260.0)
        .decorations(false)
        .transparent(true)
        .shadow(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .resizable(false)
        .visible(false)
        .data_directory(state.webview_dir.clone())
        .additional_browser_args(&state.browser_args)
        .build()?;
    position_quick(&q);
    Ok(q)
}

fn schedule_quick_unload(app: &AppHandle) {
    let state = app.state::<AppState>();
    let generation = state.quick_hide_gen.fetch_add(1, Ordering::SeqCst) + 1;
    let handle = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_secs(QUICK_UNLOAD_SECS)).await;
        let state = handle.state::<AppState>();
        if state.quick_hide_gen.load(Ordering::SeqCst) != generation {
            return;
        }
        if let Some(q) = handle.get_webview_window("quick")
            && !q.is_visible().unwrap_or(false)
        {
            let _ = q.destroy();
        }
    });
}

fn schedule_main_unload(app: &AppHandle) {
    let state = app.state::<AppState>();
    let generation = state.main_hide_gen.fetch_add(1, Ordering::SeqCst) + 1;
    let delay = tray_unload_delay();
    let handle = app.clone();
    tauri::async_runtime::spawn(async move {
        if !delay.is_zero() {
            tokio::time::sleep(delay).await;
        }
        let state = handle.state::<AppState>();
        if state.main_hide_gen.load(Ordering::SeqCst) != generation || state.exiting.load(Ordering::SeqCst) {
            return;
        }
        if !state.chat.running_ids().is_empty() || state.server.status().state == "starting" {
            return;
        }
        if let Some(w) = handle.get_webview_window("main")
            && !w.is_visible().unwrap_or(false)
        {
            let _ = w.destroy();
        }
        if let Some(q) = handle.get_webview_window("quick")
            && !q.is_visible().unwrap_or(false)
        {
            let _ = q.destroy();
        }
        state.store.clear_search_cache();
        trim_working_set();
    });
}

#[tauri::command]
fn take_pending_quick(state: State<'_, AppState>) -> Option<String> {
    state.pending_quick.lock().ok().and_then(|mut slot| slot.take())
}

#[tauri::command]
fn submit_quick(app: AppHandle, state: State<'_, AppState>, text: String) -> R<()> {
    if let Some(q) = app.get_webview_window("quick") {
        let _ = q.hide();
        schedule_quick_unload(&app);
    }
    let main_was_alive = app.get_webview_window("main").is_some();
    if !main_was_alive {
        if let Ok(mut slot) = state.pending_quick.lock() {
            *slot = Some(text);
        }
        show_main(&app);
        return Ok(());
    }
    show_main(&app);
    app.emit("quick-submit", text).map_err(e)
}

#[tauri::command]
fn hide_quick(app: AppHandle) {
    if let Some(q) = app.get_webview_window("quick") {
        let _ = q.hide();
        schedule_quick_unload(&app);
    }
}

fn minimize_to_tray(app: &AppHandle) {
    let state = app.state::<AppState>();
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.hide();
    }
    state.server.set_app_hidden(true);
    trim_working_set();
    schedule_main_unload(app);
}

#[tauri::command]
async fn perform_close(
    app: AppHandle,
    state: State<'_, AppState>,
    action: String,
    stop_server: bool,
    remember: bool,
) -> R<()> {
    if remember {
        let mut settings = state.store.settings();
        settings.close_behavior = if action == "tray" { "tray".into() } else { "quit".into() };
        settings.close_to_tray = action == "tray";
        if action == "quit" {
            settings.stop_server_on_quit = stop_server;
        }
        state.store.set_settings(&settings).map_err(e)?;
        let _ = app.emit("settings-updated", &settings);
    }
    if action == "tray" {
        minimize_to_tray(&app);
        return Ok(());
    }
    shutdown(&app, stop_server).await;
    app.exit(0);
    Ok(())
}

fn show_main(app: &AppHandle) {
    let state = app.state::<AppState>();
    state.main_hide_gen.fetch_add(1, Ordering::SeqCst);
    state.server.set_app_hidden(false);
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
    } else if let Ok(w) = build_main_window(app) {
        let _ = w.show();
        let _ = w.set_focus();
    }
}

fn toggle_quick(app: &AppHandle) {
    let state = app.state::<AppState>();
    state.quick_hide_gen.fetch_add(1, Ordering::SeqCst);
    if let Some(q) = app.get_webview_window("quick") {
        if q.is_visible().unwrap_or(false) {
            let _ = q.hide();
            schedule_quick_unload(app);
        } else {
            position_quick(&q);
            let _ = q.show();
            let _ = q.set_focus();
            let _ = q.emit("quick-shown", ());
        }
    } else if let Ok(q) = build_quick_window(app) {
        let _ = q.show();
        let _ = q.set_focus();
    }
}

fn register_quick_shortcut(app: &AppHandle, old: Option<&str>, new: &str) -> R<()> {
    let gs = app.global_shortcut();
    if let Some(old) = old {
        let _ = gs.unregister(old);
    }
    if new.trim().is_empty() {
        return Ok(());
    }
    fn on_quick(app: &AppHandle, _shortcut: &Shortcut, event: ShortcutEvent) {
        if event.state() == ShortcutState::Pressed {
            toggle_quick(app);
        }
    }
    gs.on_shortcut(new, on_quick).map_err(|err| {
        // Keep the old shortcut working when the new one is taken or invalid.
        if let Some(old) = old.filter(|o| !o.trim().is_empty()) {
            let _ = gs.on_shortcut(old, on_quick);
        }
        format!("Could not register the shortcut {new}: {err}")
    })
}

async fn shutdown(app: &AppHandle, stop_server: bool) {
    let state = app.state::<AppState>();
    state.exiting.store(true, Ordering::SeqCst);
    state.setup.cancel();
    state.chat.stop_all();
    for _ in 0..30 {
        if state.chat.running_ids().is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    if stop_server {
        let _ = state.server.stop().await;
    }
    state.mcp.shutdown().await;
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| show_main(app)))
        .plugin(tauri_plugin_window_state::Builder::new().with_denylist(&["quick"]).build())
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            let handle = app.handle().clone();
            let (dir, portable) = resolve_data_dir();
            std::fs::create_dir_all(&dir)?;
            let store = Arc::new(Store::open(dir.clone())?);
            let settings = store.settings();
            let models = store.models();

            let h = handle.clone();
            let server = ServerControl::new(
                server_config_from(&settings, &dir),
                models,
                Arc::new(move |ev: ServerEvent| {
                    let _ = h.emit("server", ev);
                }),
            );
            server.set_idle_minutes(settings.idle_stop_minutes);

            let h = handle.clone();
            let mcp = McpHost::new(
                dir.join("mcp.json"),
                Arc::new(move |list: Vec<McpServerView>| {
                    let _ = h.emit("mcp", list);
                }),
            );

            let h = handle.clone();
            let chat = ChatEngine::new(
                server.clone(),
                mcp.clone(),
                store.clone(),
                Arc::new(move |ev: ChatEvent| {
                    let _ = h.emit("chat", ev);
                }),
            );

            // Lean WebView2 flags: strip unused Edge features, cap renderer sprawl and V8 heap.
            let webview_dir = dir.join("webview");
            let mut browser_args = String::from(
                "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection \
                 --disable-extensions \
                 --disable-background-networking \
                 --disable-component-update \
                 --disable-sync \
                 --disable-default-apps \
                 --disable-domain-reliability \
                 --disable-client-side-phishing-detection \
                 --metrics-recording-only \
                 --no-first-run \
                 --renderer-process-limit=1 \
                 --js-flags=--max-old-space-size=192",
            );
            if let Some(port) = std::env::var("LUMEN_DEBUG_PORT").ok().filter(|p| p.parse::<u16>().is_ok()) {
                browser_args.push_str(&format!(" --remote-debugging-port={port}"));
            }

            let start_hidden = std::env::var("LUMEN_START_HIDDEN").ok().as_deref() == Some("1")
                || std::env::args().any(|a| a == "--hidden");
            if start_hidden {
                server.set_app_hidden(true);
            }

            app.manage(AppState {
                data_dir: dir,
                portable,
                store,
                server: server.clone(),
                mcp: mcp.clone(),
                chat,
                setup: SetupManager::new(),
                webview_dir,
                browser_args,
                exiting: AtomicBool::new(false),
                main_hide_gen: AtomicU64::new(0),
                quick_hide_gen: AtomicU64::new(0),
                pending_quick: Mutex::new(None),
            });
            tauri::async_runtime::spawn(async move {
                server.spawn_tasks();
                mcp.start().await;
            });

            // Quick-entry window is created lazily on Ctrl+Alt+Space so it uses 0 MB at startup.
            if !start_hidden {
                build_main_window(&handle)?;
            } else {
                trim_working_set();
            }

            if let Err(msg) = register_quick_shortcut(&handle, None, &settings.quick_entry_shortcut) {
                eprintln!("lumen: {msg}");
            }

            let show = MenuItem::with_id(app, "show", "Show Lumen", true, None::<&str>)?;
            let quick = MenuItem::with_id(app, "quick", "Quick entry", true, None::<&str>)?;
            let quit = MenuItem::with_id(app, "quit", "Quit Lumen", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&show, &quick, &quit])?;
            let mut tray = TrayIconBuilder::with_id("lumen").tooltip("Lumen").menu(&menu).show_menu_on_left_click(false);
            if let Some(icon) = app.default_window_icon() {
                tray = tray.icon(icon.clone());
            }
            tray.on_menu_event(|app, event| match event.id.as_ref() {
                "show" => show_main(app),
                "quick" => toggle_quick(app),
                "quit" => {
                    let app = app.clone();
                    tauri::async_runtime::spawn(async move {
                        let stop = app.state::<AppState>().store.settings().stop_server_on_quit;
                        shutdown(&app, stop).await;
                        app.exit(0);
                    });
                }
                _ => {}
            })
            .on_tray_icon_event(|tray, event| {
                if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = event {
                    show_main(tray.app_handle());
                }
            })
            .build(app)?;
            Ok(())
        })
        .on_window_event(|window, event| {
            if window.label() == "quick" {
                match event {
                    WindowEvent::Focused(false) => {
                        let _ = window.hide();
                        schedule_quick_unload(window.app_handle());
                    }
                    WindowEvent::CloseRequested { api, .. } => {
                        api.prevent_close();
                        let _ = window.hide();
                        schedule_quick_unload(window.app_handle());
                    }
                    _ => {}
                }
                return;
            }
            if let WindowEvent::CloseRequested { api, .. } = event {
                let app = window.app_handle().clone();
                api.prevent_close();
                let state = app.state::<AppState>();
                if state.exiting.load(Ordering::SeqCst) {
                    return;
                }
                let settings = state.store.settings();
                match settings.close_behavior.as_str() {
                    "tray" => minimize_to_tray(&app),
                    "quit" => {
                        let stop = settings.stop_server_on_quit;
                        tauri::async_runtime::spawn(async move {
                            shutdown(&app, stop).await;
                            app.exit(0);
                        });
                    }
                    _ => {
                        let _ = window.emit("close-prompt", ());
                    }
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            get_settings,
            set_settings,
            list_conversations,
            get_conversation,
            update_conversation,
            delete_conversation,
            search_conversations,
            start_chat,
            send_message,
            regenerate,
            edit_message,
            stop_chat,
            running_chats,
            answer_approval,
            list_projects,
            save_project,
            delete_project,
            server_catalog,
            server_status,
            server_start,
            server_stop,
            server_log_tail,
            save_models,
            scan_gguf_folder,
            refresh_provider_models,
            refresh_remote_models,
            detect_environment,
            get_hardware_info,
            get_gpu_telemetry,
            list_starter_models,
            setup_local_ai,
            cancel_setup,
            get_data_dir_info,
            open_data_dir,
            mcp_list,
            mcp_add,
            mcp_update,
            mcp_remove,
            mcp_set_enabled,
            mcp_set_tool_policy,
            mcp_restart,
            mcp_import,
            mcp_parse,
            read_files,
            write_text_file,
            submit_quick,
            hide_quick,
            take_pending_quick,
            perform_close,
        ])
        .build(tauri::generate_context!())
        .expect("error while building Lumen");

    app.run(|app_handle, event| {
        if let RunEvent::ExitRequested { api, .. } = event
            && !app_handle.state::<AppState>().exiting.load(Ordering::SeqCst)
        {
            // Keep the tiny Rust tray/hotkey daemon running after WebView2 windows unload.
            api.prevent_exit();
        }
    });
}
