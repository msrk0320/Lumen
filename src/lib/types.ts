// Mirrors src-tauri/src/model.rs (camelCase JSON).

export type Theme = 'light' | 'dark' | 'system';
export type Effort = 'auto' | 'off' | 'low' | 'high' | 'max';
export type Policy = 'auto' | 'ask' | 'off';

export type ProviderKind =
  | 'llamacpp'
  | 'ollama'
  | 'lmstudio'
  | 'gemini'
  | 'groq'
  | 'openrouter'
  | 'openai'
  | 'anthropic'
  | 'custom';

export interface ProviderProfile {
  id: string;
  name: string;
  kind: ProviderKind | string;
  mode: 'managed' | 'external';
  baseUrl: string;
  apiKey: string;
  enabled: boolean;
  models: ModelInfo[];
}

export interface Settings {
  userName: string;
  instructions: string;
  theme: Theme;
  animatedBackground: boolean;
  defaultProvider: string;
  defaultModel: string;
  providers: ProviderProfile[];
  defaultEffort: Effort;
  autoStartServer: boolean;
  idleStopMinutes: number;
  stopServerOnQuit: boolean;
  quickEntryShortcut: string;
  sendWithEnter: boolean;
  fontSize: number;
  maxToolSteps: number;
  temperature: number | null;
  closeToTray: boolean;
  closeBehavior: 'ask' | 'tray' | 'quit';
  backendMode: 'managed' | 'external';
  apiBaseUrl: string;
  apiKey: string;
  llamaServerPath: string;
  llamaExtraArgs: string;
  modelsDir: string;
  serverLogPath: string;
}

export interface ConvMeta {
  id: string;
  title: string;
  createdAt: number;
  updatedAt: number;
  pinned: boolean;
  projectId: string | null;
  providerId: string;
  model: string;
  messageCount: number;
}

export interface Attachment {
  name: string;
  kind: 'text' | 'image';
  text?: string | null;
  dataUrl?: string | null;
  size: number;
  path?: string | null;
}

export interface UserMsg {
  role: 'user';
  id: string;
  text: string;
  attachments: Attachment[];
  at: number;
}

export interface ImagePart {
  mime: string;
  data: string;
}

export type ToolStatus = 'pending' | 'approval' | 'running' | 'done' | 'error' | 'denied';

export interface ToolStep {
  type: 'tool';
  id: string;
  name: string;
  server: string;
  tool: string;
  args: string;
  status: ToolStatus;
  result?: string | null;
  isError: boolean;
  ms: number;
  images: ImagePart[];
}

export type Step =
  | { type: 'thinking'; text: string; ms: number }
  | { type: 'text'; text: string }
  | ToolStep;

export interface Stats {
  promptTokens: number;
  cachedTokens: number;
  genTokens: number;
  genTps: number;
  promptTps: number;
  ms: number;
  draftAcceptance: number | null;
  contextTokens: number;
}

export interface AssistantMsg {
  role: 'assistant';
  id: string;
  model: string;
  at: number;
  steps: Step[];
  stats?: Stats | null;
  error?: string | null;
  stopped: boolean;
}

export type Message = UserMsg | AssistantMsg;

export interface Conversation {
  id: string;
  title: string;
  createdAt: number;
  updatedAt: number;
  pinned: boolean;
  projectId: string | null;
  providerId: string;
  model: string;
  effort: Effort;
  mcpOff: string[];
  messages: Message[];
}

export interface Project {
  id: string;
  name: string;
  description: string;
  instructions: string;
  files: Attachment[];
  createdAt: number;
  updatedAt: number;
}

export interface SearchHit {
  id: string;
  title: string;
  snippet: string;
  updatedAt: number;
}

export interface ModelInfo {
  id: string;
  name: string;
  alias: string;
  caption: string;
  providerId?: string;
  kind?: 'bat' | 'gguf' | 'remote' | '';
  bat: string;
  batArgs: string[];
  ggufPath?: string;
  mmprojPath?: string;
  genTps: number;
  promptTps: number;
  vram: string;
  effortStyle: 'qwen4' | 'thinking' | 'none' | '';
}

export interface DetectedEndpoint {
  id: string;
  name: string;
  url: string;
  models: string[];
}

export interface DetectedFolder {
  path: string;
  count: number;
}

export interface DetectedEnvironment {
  endpoints: DetectedEndpoint[];
  ggufFolders: DetectedFolder[];
  llamaServerPath: string | null;
  hasNpx: boolean;
  hasUvx: boolean;
}

export interface HardwareInfo {
  ramGb: number;
  gpuName: string | null;
  vramGb: number | null;
  recommendedRuntime: 'vulkan' | 'cuda' | 'cpu';
  recommendedModel: string;
}

export interface GpuTelemetry {
  name: string;
  vramUsedBytes: number | null;
  vramTotalBytes: number;
  vramUsedPercent: number | null;
  utilizationPercent: number | null;
  summary: string;
  source: 'nvml' | 'dxgi';
}

export interface StarterModel {
  id: string;
  name: string;
  caption: string;
  sizeGb: number;
  minVramGb: number;
  vision: boolean;
  repo: string;
  file: string;
  mmproj: string | null;
  effortStyle: string;
}

export interface SetupProgress {
  stage: 'runtime' | 'extracting' | 'model' | 'done' | 'error';
  label: string;
  downloadedBytes: number;
  totalBytes: number | null;
  percent: number | null;
}

export interface LogStats {
  gen: number | null;
  prompt: number | null;
  draft: number | null;
  ctxUsed: number | null;
  promptProgress: number | null;
}

export type ServerState = 'stopped' | 'starting' | 'ready' | 'stopping' | 'error';

export interface ServerStatus {
  state: ServerState;
  modelId: string | null;
  alias: string | null;
  nCtx: number | null;
  vision: boolean;
  error: string | null;
  stats: LogStats;
  since: number;
  idleStopIn: number | null;
}

export type ServerEvent = ({ kind: 'status' } & ServerStatus) | { kind: 'log'; text: string };

export interface McpServerConfig {
  command?: string | null;
  args: string[];
  env: Record<string, string>;
  cwd?: string | null;
  type?: string | null;
  url?: string | null;
  headers: Record<string, string>;
  enabled: boolean;
  timeoutMs?: number | null;
  toolPolicies: Record<string, Policy>;
}

export interface McpToolView {
  name: string;
  description: string;
  inputSchema: unknown;
  policy: Policy;
}

export type McpStatus = 'off' | 'connecting' | 'ready' | 'error';

export interface McpServerView {
  name: string;
  config: McpServerConfig;
  status: McpStatus;
  error: string | null;
  tools: McpToolView[];
  stderrTail: string;
}

export interface ImportResult {
  added: string[];
  skipped: string[];
}

export type Phase = 'server' | 'reading' | 'thinking' | 'writing' | 'tool';

export type ChatEvent =
  | { type: 'turn-start'; convId: string; message: AssistantMsg }
  | { type: 'phase'; convId: string; msgId: string; phase: Phase }
  | { type: 'thinking-delta'; convId: string; msgId: string; text: string }
  | { type: 'text-delta'; convId: string; msgId: string; text: string }
  | { type: 'tool'; convId: string; msgId: string; step: ToolStep }
  | { type: 'turn-end'; convId: string; message: AssistantMsg; title: string }
  | { type: 'failed'; convId: string; error: string };
