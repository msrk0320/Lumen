// Typed wrappers around the Rust commands and events (src-tauri/src/lib.rs).
import { invoke } from '@tauri-apps/api/core';
import { listen, type UnlistenFn } from '@tauri-apps/api/event';
import type {
  Attachment, ChatEvent, ConvMeta, Conversation, DetectedEnvironment, Effort, GpuTelemetry, HardwareInfo,
  ImportResult, McpServerConfig, McpServerView, ModelInfo, Policy, Project, SearchHit,
  ServerEvent, ServerStatus, Settings, SetupProgress, StarterModel,
} from './types';

export const api = {
  getSettings: () => invoke<Settings>('get_settings'),
  setSettings: (settings: Settings) => invoke<Settings>('set_settings', { settings }),

  listConversations: () => invoke<ConvMeta[]>('list_conversations'),
  getConversation: (id: string) => invoke<Conversation>('get_conversation', { id }),
  updateConversation: (conv: Conversation) => invoke<Conversation>('update_conversation', { conv }),
  deleteConversation: (id: string) => invoke<void>('delete_conversation', { id }),
  searchConversations: (query: string) => invoke<SearchHit[]>('search_conversations', { query }),

  startChat: (chat: { projectId: string | null; providerId: string; model: string; effort: Effort; mcpOff: string[]; text: string; attachments: Attachment[] }) =>
    invoke<Conversation>('start_chat', { chat }),
  sendMessage: (convId: string, text: string, attachments: Attachment[]) =>
    invoke<Conversation>('send_message', { convId, text, attachments }),
  regenerate: (convId: string) => invoke<Conversation>('regenerate', { convId }),
  editMessage: (convId: string, msgId: string, text: string) => invoke<Conversation>('edit_message', { convId, msgId, text }),
  stopChat: (convId: string) => invoke<void>('stop_chat', { convId }),
  runningChats: () => invoke<string[]>('running_chats'),
  answerApproval: (callId: string, decision: 'once' | 'always' | 'deny') => invoke<void>('answer_approval', { callId, decision }),

  listProjects: () => invoke<Project[]>('list_projects'),
  saveProject: (project: Project) => invoke<Project>('save_project', { project }),
  deleteProject: (id: string) => invoke<void>('delete_project', { id }),

  serverCatalog: () => invoke<ModelInfo[]>('server_catalog'),
  serverStatus: () => invoke<ServerStatus>('server_status'),
  serverStart: (modelId: string) => invoke<ServerStatus>('server_start', { modelId }),
  serverStop: () => invoke<ServerStatus>('server_stop'),
  serverLogTail: () => invoke<string>('server_log_tail'),
  saveModels: (models: ModelInfo[]) => invoke<ModelInfo[]>('save_models', { models }),
  scanGgufFolder: (folder: string) => invoke<ModelInfo[]>('scan_gguf_folder', { folder }),
  refreshProviderModels: (providerId: string) => invoke<Settings>('refresh_provider_models', { providerId }),
  refreshRemoteModels: () => invoke<ModelInfo[]>('refresh_remote_models'),
  detectEnvironment: () => invoke<DetectedEnvironment>('detect_environment'),
  getHardwareInfo: () => invoke<HardwareInfo>('get_hardware_info'),
  getGpuTelemetry: () => invoke<GpuTelemetry | null>('get_gpu_telemetry'),
  listStarterModels: () => invoke<StarterModel[]>('list_starter_models'),
  setupLocalAi: (runtimeVariant: 'vulkan' | 'cuda' | 'cpu', modelId: string) =>
    invoke<ModelInfo[]>('setup_local_ai', { runtimeVariant, modelId }),
  cancelSetup: () => invoke<void>('cancel_setup'),
  getDataDirInfo: () => invoke<{ path: string; portable: boolean }>('get_data_dir_info'),
  openDataDir: () => invoke<void>('open_data_dir'),

  mcpList: () => invoke<McpServerView[]>('mcp_list'),
  mcpAdd: (name: string, config: McpServerConfig) => invoke<void>('mcp_add', { name, config }),
  mcpUpdate: (name: string, config: McpServerConfig) => invoke<void>('mcp_update', { name, config }),
  mcpRemove: (name: string) => invoke<void>('mcp_remove', { name }),
  mcpSetEnabled: (name: string, enabled: boolean) => invoke<void>('mcp_set_enabled', { name, enabled }),
  mcpSetToolPolicy: (server: string, tool: string, policy: Policy) => invoke<void>('mcp_set_tool_policy', { server, tool, policy }),
  mcpRestart: (name: string) => invoke<void>('mcp_restart', { name }),
  mcpImport: (source: 'claude-code' | 'claude-desktop') => invoke<ImportResult>('mcp_import', { source }),
  mcpParse: (text: string) => invoke<Record<string, McpServerConfig>>('mcp_parse', { text }),

  readFiles: (paths: string[]) => invoke<{ files: Attachment[]; skipped: string[] }>('read_files', { paths }),
  writeTextFile: (path: string, content: string) => invoke<void>('write_text_file', { path, content }),

  submitQuick: (text: string) => invoke<void>('submit_quick', { text }),
  hideQuick: () => invoke<void>('hide_quick'),
  takePendingQuick: () => invoke<string | null>('take_pending_quick'),
  performClose: (action: 'tray' | 'quit', stopServer: boolean, remember: boolean) =>
    invoke<void>('perform_close', { action, stopServer, remember }),
};

export const events = {
  chat: (cb: (e: ChatEvent) => void): Promise<UnlistenFn> => listen<ChatEvent>('chat', (e) => cb(e.payload)),
  server: (cb: (e: ServerEvent) => void): Promise<UnlistenFn> => listen<ServerEvent>('server', (e) => cb(e.payload)),
  mcp: (cb: (list: McpServerView[]) => void): Promise<UnlistenFn> => listen<McpServerView[]>('mcp', (e) => cb(e.payload)),
  quickSubmit: (cb: (text: string) => void): Promise<UnlistenFn> => listen<string>('quick-submit', (e) => cb(e.payload)),
  closePrompt: (cb: () => void): Promise<UnlistenFn> => listen<void>('close-prompt', () => cb()),
  settingsUpdated: (cb: (s: Settings) => void): Promise<UnlistenFn> => listen<Settings>('settings-updated', (e) => cb(e.payload)),
  setupProgress: (cb: (p: SetupProgress) => void): Promise<UnlistenFn> => listen<SetupProgress>('setup-progress', (e) => cb(e.payload)),
};

/** Error text from a rejected invoke (Rust returns plain strings). */
export function errText(err: unknown): string {
  if (typeof err === 'string') return err;
  if (err instanceof Error) return err.message;
  return JSON.stringify(err);
}
