//! Types shared by every module and sent to the frontend (camelCase JSON).
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

pub fn new_id() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

// ---------- settings ----------

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct ProviderProfile {
    pub id: String,
    pub name: String,
    /// "llamacpp" | "ollama" | "lmstudio" | "gemini" | "groq" | "openrouter" | "openai" | "anthropic" | "custom"
    pub kind: String,
    /// "managed" (local llama-server via .gguf/.bat) | "external" (OpenAI-compatible HTTP endpoint)
    pub mode: String,
    pub base_url: String,
    pub api_key: String,
    pub enabled: bool,
    /// Discovered/cached models for external providers (managed local models live in models.json).
    pub models: Vec<ModelInfo>,
}

impl ProviderProfile {
    pub fn local_default() -> Self {
        Self {
            id: "local".into(),
            name: "Local llama.cpp".into(),
            kind: "llamacpp".into(),
            mode: "managed".into(),
            base_url: "http://127.0.0.1:8080".into(),
            api_key: String::new(),
            enabled: true,
            models: Vec::new(),
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    pub user_name: String,
    /// Personal preferences, added to every system prompt.
    pub instructions: String,
    /// "light" | "dark" | "system"
    pub theme: String,
    pub animated_background: bool,
    /// Id of the default provider profile (`providers[*].id`) used for new chats.
    pub default_provider: String,
    /// Catalog id of the model new chats use.
    pub default_model: String,
    /// Saved provider profiles (Local llama.cpp, Ollama, LM Studio, Gemini, Groq, OpenRouter, OpenAI, Anthropic, Custom).
    pub providers: Vec<ProviderProfile>,
    /// "auto" | "off" | "low" | "high" | "max"
    pub default_effort: String,
    /// Start the model server when a message is sent and none is running.
    pub auto_start_server: bool,
    /// Stop the model server after this many minutes without activity (0 = never).
    pub idle_stop_minutes: u32,
    pub stop_server_on_quit: bool,
    pub quick_entry_shortcut: String,
    pub send_with_enter: bool,
    pub font_size: u32,
    /// Most model calls in one turn before the loop stops (tool loops).
    pub max_tool_steps: u32,
    /// None = the server's sampling defaults (tuned per model).
    pub temperature: Option<f32>,
    /// Close button hides to the tray instead of quitting (kept for compatibility with close_behavior).
    pub close_to_tray: bool,
    /// "ask" | "tray" | "quit"
    pub close_behavior: String,
    /// "managed" (local llama-server via .gguf or .bat) | "external" (Ollama, LM Studio, OpenAI-compatible API).
    pub backend_mode: String,
    /// OpenAI-compatible base URL (no trailing slash), e.g. http://127.0.0.1:8080 or http://127.0.0.1:11434.
    pub api_base_url: String,
    /// Optional Bearer API key for external OpenAI-compatible endpoints (never logged).
    pub api_key: String,
    /// Path to llama-server.exe for launching local .gguf files directly (empty = find on PATH).
    pub llama_server_path: String,
    /// Extra CLI arguments appended when launching a .gguf directly.
    pub llama_extra_args: String,
    /// Folder scanned for local .gguf models.
    pub models_dir: String,
    /// Optional custom llama-server log path (empty = <data_dir>/llama-server.log).
    pub server_log_path: String,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            user_name: String::new(),
            instructions: String::new(),
            theme: "light".into(),
            animated_background: true,
            default_provider: "local".into(),
            default_model: String::new(),
            providers: vec![ProviderProfile::local_default()],
            default_effort: "auto".into(),
            auto_start_server: true,
            idle_stop_minutes: 15,
            stop_server_on_quit: true,
            quick_entry_shortcut: "Ctrl+Alt+Space".into(),
            send_with_enter: true,
            font_size: 15,
            max_tool_steps: 25,
            temperature: None,
            close_to_tray: false,
            close_behavior: "ask".into(),
            backend_mode: "managed".into(),
            api_base_url: "http://127.0.0.1:8080".into(),
            api_key: String::new(),
            llama_server_path: String::new(),
            llama_extra_args: "-ngl 99 -c 32768 --jinja".into(),
            models_dir: String::new(),
            server_log_path: String::new(),
        }
    }
}

// ---------- conversations ----------

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct ConvMeta {
    pub id: String,
    pub title: String,
    pub created_at: i64,
    pub updated_at: i64,
    pub pinned: bool,
    pub project_id: Option<String>,
    pub provider_id: String,
    pub model: String,
    pub message_count: usize,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Conversation {
    pub id: String,
    pub title: String,
    pub created_at: i64,
    pub updated_at: i64,
    pub pinned: bool,
    pub project_id: Option<String>,
    /// Provider profile id (`Settings::providers[*].id`). Empty uses legacy/model-matched fallback.
    pub provider_id: String,
    /// Catalog id.
    pub model: String,
    /// "auto" | "off" | "low" | "high" | "max"
    pub effort: String,
    /// MCP servers switched off for this chat only.
    pub mcp_off: Vec<String>,
    pub messages: Vec<Message>,
}

impl Conversation {
    pub fn meta(&self) -> ConvMeta {
        ConvMeta {
            id: self.id.clone(),
            title: self.title.clone(),
            created_at: self.created_at,
            updated_at: self.updated_at,
            pinned: self.pinned,
            project_id: self.project_id.clone(),
            provider_id: self.provider_id.clone(),
            model: self.model.clone(),
            message_count: self.messages.len(),
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(tag = "role", rename_all = "lowercase")]
pub enum Message {
    User(UserMsg),
    Assistant(AssistantMsg),
}

impl Message {
    pub fn id(&self) -> &str {
        match self {
            Message::User(m) => &m.id,
            Message::Assistant(m) => &m.id,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct UserMsg {
    pub id: String,
    pub text: String,
    pub attachments: Vec<Attachment>,
    pub at: i64,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Attachment {
    pub name: String,
    /// "text" | "image"
    pub kind: String,
    pub text: Option<String>,
    pub data_url: Option<String>,
    pub size: u64,
    pub path: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct AssistantMsg {
    pub id: String,
    /// Catalog id (or server alias when the model is not in the catalog).
    pub model: String,
    pub at: i64,
    pub steps: Vec<Step>,
    pub stats: Option<Stats>,
    pub error: Option<String>,
    pub stopped: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Step {
    Thinking { text: String, ms: u64 },
    Text { text: String },
    Tool(ToolStep),
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct ToolStep {
    /// Tool call id from the model.
    pub id: String,
    /// Function name sent to the model (`server__tool`).
    pub name: String,
    pub server: String,
    pub tool: String,
    /// Arguments as the model wrote them (JSON text).
    pub args: String,
    /// "pending" | "approval" | "running" | "done" | "error" | "denied"
    pub status: String,
    pub result: Option<String>,
    pub is_error: bool,
    pub ms: u64,
    pub images: Vec<ImagePart>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct ImagePart {
    pub mime: String,
    /// base64, no data: prefix
    pub data: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Stats {
    pub prompt_tokens: u64,
    pub cached_tokens: u64,
    pub gen_tokens: u64,
    pub gen_tps: f64,
    pub prompt_tps: f64,
    pub ms: u64,
    pub draft_acceptance: Option<f64>,
    /// Tokens in the context after this turn (prompt + generated), for the context meter.
    pub context_tokens: u64,
}

// ---------- projects ----------

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Project {
    pub id: String,
    pub name: String,
    pub description: String,
    /// Added to the system prompt of every chat in the project.
    pub instructions: String,
    /// Knowledge files (text only), added to the system prompt.
    pub files: Vec<Attachment>,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct SearchHit {
    pub id: String,
    pub title: String,
    pub snippet: String,
    pub updated_at: i64,
}

// ---------- model server ----------

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct ModelInfo {
    pub id: String,
    pub name: String,
    pub alias: String,
    pub caption: String,
    /// Provider profile id this model belongs to (`"local"` for managed GGUF/.bat models).
    pub provider_id: String,
    /// "bat" | "gguf" | "remote" (empty treated as "bat" if `bat` is set, else "gguf" if `gguf_path` is set, else "remote").
    pub kind: String,
    pub bat: String,
    pub bat_args: Vec<String>,
    /// Direct path to a .gguf model file (used when kind == "gguf").
    pub gguf_path: String,
    /// Optional multimodal projector (.gguf) paired with `gguf_path` for vision models.
    pub mmproj_path: String,
    /// Measured speeds on this PC, shown in the UI.
    pub gen_tps: f64,
    pub prompt_tps: f64,
    pub vram: String,
    /// "qwen4" = chat_template_kwargs.reasoning_effort; "thinking" = chat_template_kwargs.enable_thinking; "none" = omit kwargs
    pub effort_style: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct DetectedEndpoint {
    pub id: String,
    pub name: String,
    pub url: String,
    pub models: Vec<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct DetectedFolder {
    pub path: String,
    pub count: usize,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct DetectedEnvironment {
    pub endpoints: Vec<DetectedEndpoint>,
    pub gguf_folders: Vec<DetectedFolder>,
    pub llama_server_path: Option<String>,
    pub has_npx: bool,
    pub has_uvx: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct LogStats {
    pub r#gen: Option<f64>,
    pub prompt: Option<f64>,
    pub draft: Option<f64>,
    pub ctx_used: Option<u64>,
    /// 0..1 while a prompt is being read, else None.
    pub prompt_progress: Option<f64>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct ServerStatus {
    /// "stopped" | "starting" | "ready" | "stopping" | "error"
    pub state: String,
    pub model_id: Option<String>,
    pub alias: Option<String>,
    pub n_ctx: Option<u64>,
    pub vision: bool,
    pub error: Option<String>,
    pub stats: LogStats,
    /// ms timestamp of the last state change.
    pub since: i64,
    /// Minutes until the idle stop, when one is pending.
    pub idle_stop_in: Option<u32>,
}

#[derive(Serialize, Clone, Debug)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ServerEvent {
    Status(ServerStatus),
    Log { text: String },
}

// ---------- MCP ----------

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct McpServerConfig {
    pub command: Option<String>,
    pub args: Vec<String>,
    pub env: BTreeMap<String, String>,
    pub cwd: Option<String>,
    /// None/"stdio" | "http" (streamable HTTP)
    #[serde(rename = "type")]
    pub kind: Option<String>,
    pub url: Option<String>,
    pub headers: BTreeMap<String, String>,
    pub enabled: bool,
    pub timeout_ms: Option<u64>,
    /// Only user overrides: tool name -> "auto" | "ask" | "off".
    pub tool_policies: BTreeMap<String, String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct McpToolView {
    pub name: String,
    pub description: String,
    pub input_schema: serde_json::Value,
    /// "auto" | "ask" | "off"
    pub policy: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct McpServerView {
    pub name: String,
    pub config: McpServerConfig,
    /// "off" | "connecting" | "ready" | "error"
    pub status: String,
    pub error: Option<String>,
    pub tools: Vec<McpToolView>,
    pub stderr_tail: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct ImportResult {
    pub added: Vec<String>,
    pub skipped: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct ResolvedTool {
    pub server: String,
    pub tool: String,
    pub policy: String,
}

#[derive(Clone, Debug, Default)]
pub struct ToolOutput {
    pub text: String,
    pub images: Vec<ImagePart>,
    pub is_error: bool,
    pub ms: u64,
}
