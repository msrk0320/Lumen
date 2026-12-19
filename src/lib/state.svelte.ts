// App-wide reactive state and the handlers that keep it in step with the Rust side.
import { SvelteSet } from 'svelte/reactivity';
import { api, errText, events } from './api';
import { clearMarkdownCache, findArtifact } from './markdown';
import { allAvailableModels, findModelInfo, groupedEnabledModels } from './providers';
import type {
  AssistantMsg, Attachment, ChatEvent, ConvMeta, Conversation, Effort, McpServerView, ModelInfo,
  Phase, Project, ProviderProfile, ServerStatus, Settings, Step, ToolStep,
} from './types';

export type View = 'chat' | 'project' | 'settings';
export type SettingsTab = 'general' | 'models' | 'connectors' | 'shortcuts' | 'about';

export interface Toast {
  id: number;
  kind: 'info' | 'error' | 'ok';
  text: string;
}

export interface Artifact {
  title: string;
  lang: string;
  code: string;
}

const EMPTY_STATUS: ServerStatus = {
  state: 'stopped', modelId: null, alias: null, nCtx: null, vision: false, error: null,
  stats: { gen: null, prompt: null, draft: null, ctxUsed: null, promptProgress: null }, since: 0, idleStopIn: null,
};

const LOG_KEEP = 400_000;
// llama-server writes colour codes into its log file; the console shows plain text.
const stripAnsi = (s: string) => s.replace(/\u001b\[[0-9;?]*[A-Za-z]/g, '');

class AppState {
  ready = $state(false);
  settings = $state<Settings | null>(null);
  convs = $state<ConvMeta[]>([]);
  projects = $state<Project[]>([]);
  catalog = $state<ModelInfo[]>([]);
  server = $state<ServerStatus>(EMPTY_STATUS);
  mcp = $state<McpServerView[]>([]);
  running = new SvelteSet<string>();
  phase = $state<Record<string, Phase>>({});
  /** Replies being written, by conversation: kept for every chat so switching back shows the whole reply. */
  live = $state<Record<string, AssistantMsg>>({});

  /** The open conversation; null = a new, unsaved chat (the draft below). */
  current = $state<Conversation | null>(null);
  draft = $state({ providerId: '', model: '', effort: 'auto' as Effort, mcpOff: [] as string[], projectId: null as string | null });

  view = $state<View>('chat');
  openProjectId = $state<string | null>(null);
  settingsTab = $state<SettingsTab>('general');
  sidebarOpen = $state(true);
  serverPanelOpen = $state(false);
  searchOpen = $state(false);
  artifact = $state<Artifact | null>(null);
  toasts = $state<Toast[]>([]);
  log = $state('');
  /** Bumped when the composer should take focus (new chat, quick entry). */
  focusTick = $state(0);
  /** Files waiting in the composer (from the attach button, drag and drop or paste). */
  pending = $state<Attachment[]>([]);

  #toastId = 0;

  get enabledProviders(): ProviderProfile[] {
    return (this.settings?.providers ?? []).filter((p) => p.enabled);
  }
  get groupedModels(): { provider: ProviderProfile; models: ModelInfo[] }[] {
    return groupedEnabledModels(this.settings, this.catalog);
  }
  get allModels(): ModelInfo[] {
    return allAvailableModels(this.settings, this.catalog);
  }
  get providerId(): string {
    return this.current?.providerId || this.draft.providerId || this.settings?.defaultProvider || 'local';
  }
  get activeProvider(): ProviderProfile | undefined {
    return this.settings?.providers.find((p) => p.id === this.providerId) ?? this.enabledProviders[0];
  }
  get model(): string {
    return this.current?.model || this.draft.model || this.settings?.defaultModel || this.allModels[0]?.id || '';
  }
  get effort(): Effort {
    return this.current?.effort || this.draft.effort;
  }
  get mcpOff(): string[] {
    return this.current ? this.current.mcpOff : this.draft.mcpOff;
  }
  get modelInfo(): ModelInfo | undefined {
    return findModelInfo(this.settings, this.catalog, this.providerId, this.model);
  }
  get isRunning(): boolean {
    return !!this.current && this.running.has(this.current.id);
  }
  get readyTools(): number {
    return this.mcp
      .filter((s) => s.config.enabled && s.status === 'ready' && !this.mcpOff.includes(s.name))
      .reduce((n, s) => n + s.tools.filter((t) => t.policy !== 'off').length, 0);
  }

  toast(text: string, kind: Toast['kind'] = 'info', ms = 4200) {
    const id = ++this.#toastId;
    this.toasts.push({ id, kind, text });
    setTimeout(() => (this.toasts = this.toasts.filter((t) => t.id !== id)), ms);
  }

  fail(err: unknown) {
    this.toast(errText(err), 'error', 7000);
  }

  async init() {
    const [settings, convs, projects, catalog, server, mcp, running, log] = await Promise.all([
      api.getSettings(), api.listConversations(), api.listProjects(), api.serverCatalog(),
      api.serverStatus(), api.mcpList(), api.runningChats(), api.serverLogTail(),
    ]);
    this.settings = settings;
    this.convs = convs;
    this.projects = projects;
    this.catalog = catalog;
    this.server = server;
    this.mcp = mcp;
    running.forEach((id) => this.running.add(id));
    this.log = stripAnsi(log);
    this.draft.providerId = settings.defaultProvider || 'local';
    this.draft.model = settings.defaultModel;
    this.draft.effort = settings.defaultEffort;
    this.applyTheme();

    await events.chat((e) => this.onChat(e));
    await events.server((e) => {
      if (e.kind === 'log') {
        const next = this.log + stripAnsi(e.text);
        this.log = next.length > LOG_KEEP ? next.slice(next.length - LOG_KEEP * 0.75) : next;
      } else {
        const { kind: _kind, ...status } = e;
        if (status.since !== this.server.since && status.state === 'starting') this.log = '';
        this.server = status;
      }
    });
    await events.mcp((list) => (this.mcp = list));
    this.ready = true;
  }

  applyTheme() {
    const t = this.settings?.theme ?? 'light';
    const dark = t === 'dark' || (t === 'system' && matchMedia('(prefers-color-scheme: dark)').matches);
    document.documentElement.dataset.theme = dark ? 'dark' : 'light';
    localStorage.setItem('lumen-theme', dark ? 'dark' : 'light');
    document.documentElement.style.setProperty('--chat-size', `${this.settings?.fontSize ?? 15}px`);
  }

  async saveSettings(patch: Partial<Settings>) {
    if (!this.settings) return;
    try {
      this.settings = await api.setSettings({ ...this.settings, ...patch });
      this.applyTheme();
    } catch (err) {
      this.fail(err);
    }
  }

  // ---------- navigation ----------

  newChat(projectId: string | null = null) {
    this.current = null;
    this.artifact = null;
    this.view = 'chat';
    clearMarkdownCache();
    localStorage.removeItem('lumen-last-conv');
    this.draft = {
      providerId: this.settings?.defaultProvider || 'local',
      model: this.settings?.defaultModel || this.allModels[0]?.id || '',
      effort: this.settings?.defaultEffort ?? 'auto',
      mcpOff: [],
      projectId,
    };
    this.focusTick++;
  }

  async openConversation(id: string) {
    try {
      clearMarkdownCache();
      this.current = await api.getConversation(id);
      this.#attachLive();
      this.artifact = null;
      this.view = 'chat';
      localStorage.setItem('lumen-last-conv', id);
      this.focusTick++;
    } catch (err) {
      this.fail(err);
    }
  }

  openProject(id: string) {
    this.openProjectId = id;
    this.view = 'project';
  }

  openSettings(tab: SettingsTab = 'general') {
    this.settingsTab = tab;
    this.view = 'settings';
  }

  async refreshConvs() {
    this.convs = await api.listConversations();
  }

  async refreshProjects() {
    this.projects = await api.listProjects();
  }

  async refreshCatalog() {
    this.catalog = await api.serverCatalog();
  }

  async addFiles(paths: string[]) {
    if (!paths.length) return;
    try {
      const { files, skipped } = await api.readFiles(paths);
      const known = new Set(this.pending.map((a) => a.path));
      this.pending.push(...files.filter((f) => !f.path || !known.has(f.path)));
      if (skipped.length) this.toast(`Not attached: ${skipped.join('; ')}`, 'error', 7000);
    } catch (err) {
      this.fail(err);
    }
  }

  // ---------- chat actions ----------

  async refreshProvider(providerId: string): Promise<Settings | null> {
    const next = await api.refreshProviderModels(providerId);
    this.settings = next;
    return next;
  }

  /** Returns false when the message could not be sent (the composer then keeps the text). */
  async send(text: string, attachments: Attachment[]): Promise<boolean> {
    try {
      if (!this.current) {
        this.current = await api.startChat({
          projectId: this.draft.projectId, providerId: this.draft.providerId, model: this.draft.model,
          effort: this.draft.effort, mcpOff: this.draft.mcpOff, text, attachments,
        });
        localStorage.setItem('lumen-last-conv', this.current.id);
      } else {
        this.current = await api.sendMessage(this.current.id, text, attachments);
      }
      this.#attachLive();
      await this.refreshConvs();
      return true;
    } catch (err) {
      this.fail(err);
      return false;
    }
  }

  async regenerate() {
    if (!this.current) return;
    try {
      this.current = await api.regenerate(this.current.id);
      this.#attachLive();
    } catch (err) {
      this.fail(err);
    }
  }

  async editAndResend(msgId: string, text: string) {
    if (!this.current) return;
    try {
      this.current = await api.editMessage(this.current.id, msgId, text);
      this.#attachLive();
    } catch (err) {
      this.fail(err);
    }
  }

  async stop() {
    if (this.current) await api.stopChat(this.current.id);
  }

  /** Provider, model, effort and connector switches: on the draft for a new chat, saved for an open one. */
  async setChatOption(patch: Partial<Pick<Conversation, 'providerId' | 'model' | 'effort' | 'mcpOff'>>) {
    if (!this.current) {
      Object.assign(this.draft, patch);
      return;
    }
    Object.assign(this.current, patch);
    try {
      const saved = await api.updateConversation({ ...this.current, messages: [] });
      this.current.updatedAt = saved.updatedAt;
    } catch (err) {
      this.fail(err);
    }
  }

  async updateMeta(conv: ConvMeta, patch: Partial<Pick<Conversation, 'title' | 'pinned' | 'projectId'>>) {
    try {
      const full = this.current?.id === conv.id ? this.current : await api.getConversation(conv.id);
      const saved = await api.updateConversation({ ...full, ...patch, messages: [] });
      if (this.current?.id === conv.id) Object.assign(this.current, patch);
      await this.refreshConvs();
      return saved;
    } catch (err) {
      this.fail(err);
    }
  }

  async deleteConversation(id: string) {
    try {
      await api.deleteConversation(id);
      if (this.current?.id === id) this.newChat();
      await this.refreshConvs();
    } catch (err) {
      this.fail(err);
    }
  }

  // ---------- events ----------

  #findMsg(convId: string, msgId: string): AssistantMsg | undefined {
    const m = this.live[convId];
    return m?.id === msgId ? m : undefined;
  }

  /** Puts the open chat's live reply (the same reactive object the events update) into its messages. */
  #attachLive() {
    const conv = this.current;
    const msg = conv && this.live[conv.id];
    if (!conv || !msg) return;
    const i = conv.messages.findIndex((m) => m.id === msg.id);
    if (i >= 0) conv.messages[i] = msg;
    else conv.messages.push(msg);
  }

  #appendDelta(msg: AssistantMsg, kind: 'thinking' | 'text', text: string) {
    const last: Step | undefined = msg.steps[msg.steps.length - 1];
    if (last && last.type === kind) last.text += text;
    else msg.steps.push(kind === 'thinking' ? { type: 'thinking', text, ms: 0 } : { type: 'text', text });
  }

  onChat(e: ChatEvent) {
    switch (e.type) {
      case 'turn-start': {
        this.running.add(e.convId);
        this.live[e.convId] = e.message;
        if (this.current?.id === e.convId) this.#attachLive();
        break;
      }
      case 'phase':
        this.phase[e.convId] = e.phase;
        break;
      case 'thinking-delta':
      case 'text-delta': {
        const msg = this.#findMsg(e.convId, e.msgId);
        if (msg) this.#appendDelta(msg, e.type === 'thinking-delta' ? 'thinking' : 'text', e.text);
        break;
      }
      case 'tool': {
        const msg = this.#findMsg(e.convId, e.msgId);
        if (!msg) break;
        const i = msg.steps.findIndex((s) => s.type === 'tool' && (s as ToolStep).id === e.step.id);
        if (i >= 0) msg.steps[i] = e.step;
        else msg.steps.push(e.step);
        break;
      }
      case 'failed': {
        this.running.delete(e.convId);
        delete this.phase[e.convId];
        delete this.live[e.convId];
        this.toast(e.error, 'error', 8000);
        break;
      }
      case 'turn-end': {
        this.running.delete(e.convId);
        delete this.phase[e.convId];
        delete this.live[e.convId];
        if (this.current?.id === e.convId) {
          const i = this.current.messages.findIndex((m) => m.id === e.message.id);
          if (i >= 0) this.current.messages[i] = e.message;
          else this.current.messages.push(e.message);
          this.current.title = e.title;
          // Like Claude: a finished reply with an HTML/SVG page opens it in the side panel.
          const text = e.message.steps.filter((s) => s.type === 'text').map((s) => (s as { text: string }).text).join('\n\n');
          const art = findArtifact(text);
          if (art) this.artifact = art;
        }
        if (e.message.error && this.current?.id !== e.convId) this.toast(e.message.error, 'error', 8000);
        this.refreshConvs();
        break;
      }
    }
  }
}

export const app = new AppState();
