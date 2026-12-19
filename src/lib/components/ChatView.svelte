<script lang="ts">
  import { open as openDialog } from '@tauri-apps/plugin-dialog';
  import { fade, fly } from 'svelte/transition';
  import { cubicOut } from 'svelte/easing';
  import { api, errText } from '$lib/api';
  import { createProfileFromPreset, inferPresetIdFromUrl, upsertProvider } from '$lib/providers';
  import { app } from '$lib/state.svelte';
  import { greeting } from '$lib/time';
  import type { AssistantMsg, DetectedEnvironment, UserMsg } from '$lib/types';
  import AssistantMessage from './chat/AssistantMessage.svelte';
  import UserMessage from './chat/UserMessage.svelte';
  import Composer from './Composer.svelte';
  import Icon from './Icon.svelte';

  const STARTERS = [
    { icon: 'lightbulb', label: 'Explain simply', prompt: 'Explain how ___ works in simple, everyday terms.' },
    { icon: 'file-text', label: 'Summarize text', prompt: 'Summarize the key points and action items from this:\n\n' },
    { icon: 'pencil', label: 'Draft an email', prompt: 'Write a clear, polite email about ' },
    { icon: 'sparkles', label: 'Brainstorm ideas', prompt: 'Give me 5 creative, practical ideas for ' },
  ];

  const loadSetupWizard = () => import('./SetupWizard.svelte');

  let scroller = $state<HTMLDivElement>();
  let pinned = $state(true);
  let lastUser = $state<{ startEdit: () => void }>();
  let heroComposer = $state<{ setText: (v: string) => void }>();
  let connecting = $state<string | null>(null);
  let detected = $state<DetectedEnvironment | null>(null);
  let probing = $state(false);
  let setupTab = $state<'local' | 'cloud' | null>(null);

  $effect(() => {
    if (app.allModels.length === 0 && !detected && !probing) {
      probing = true;
      api
        .detectEnvironment()
        .then((res) => (detected = res))
        .catch(() => {})
        .finally(() => (probing = false));
    }
  });

  async function runDetect() {
    if (probing) return;
    probing = true;
    try {
      detected = await api.detectEnvironment();
      if (!detected.endpoints.length && !detected.ggufFolders.length) {
        app.toast('No running Ollama, LM Studio, or GGUF folders found yet.', 'info', 4000);
      }
    } catch (err) {
      app.fail(err);
    } finally {
      probing = false;
    }
  }

  async function quickConnect(name: string, url: string) {
    if (connecting || !app.settings) return;
    connecting = name;
    try {
      const presetId = inferPresetIdFromUrl(url);
      const existing = app.settings.providers.find((p) => p.id === presetId || p.baseUrl === url);
      const profile = existing
        ? { ...existing, baseUrl: url, enabled: true }
        : createProfileFromPreset(presetId, app.settings.providers, { name, baseUrl: url, enabled: true });
      const providers = upsertProvider(app.settings.providers, profile);
      await app.saveSettings({ providers, defaultProvider: profile.id });
      const updated = await app.refreshProvider(profile.id);
      const models = updated?.providers.find((p) => p.id === profile.id)?.models ?? [];
      if (models.length) {
        await app.saveSettings({ defaultProvider: profile.id, defaultModel: models[0].id });
        app.toast(`Connected to ${name} (${models.length} model${models.length === 1 ? '' : 's'})`, 'ok', 3000);
      } else {
        app.toast(`${name} responded, but no models are loaded yet`, 'info', 4500);
      }
    } catch (err) {
      app.toast(`Could not reach ${name} at ${url}: ${errText(err)}`, 'error', 6000);
    } finally {
      connecting = null;
    }
  }

  async function quickScanPath(folder: string, label = 'gguf') {
    if (connecting || !app.settings) return;
    connecting = label;
    try {
      const local = app.settings.providers.find((p) => p.id === 'local') ?? createProfileFromPreset('local', app.settings.providers);
      const providers = upsertProvider(app.settings.providers, { ...local, enabled: true });
      const patch: Partial<import('$lib/types').Settings> = { providers, defaultProvider: 'local', modelsDir: folder };
      if (!app.settings?.llamaServerPath && detected?.llamaServerPath) {
        patch.llamaServerPath = detected.llamaServerPath;
      }
      await app.saveSettings(patch);
      const models = await api.scanGgufFolder(folder);
      app.catalog = models;
      if (models.length) {
        await app.saveSettings({ defaultProvider: 'local', defaultModel: models[0].id });
        app.toast(`Found ${models.length} GGUF model${models.length === 1 ? '' : 's'}`, 'ok', 3000);
      } else {
        app.toast('No .gguf files found in that folder', 'info', 4000);
      }
    } catch (err) {
      app.fail(err);
    } finally {
      connecting = null;
    }
  }

  async function quickScanGguf() {
    if (connecting) return;
    const picked = await openDialog({ title: 'Select folder with .gguf models', directory: true });
    if (typeof picked !== 'string') return;
    await quickScanPath(picked, 'gguf');
  }

  const conv = $derived(app.current);
  const running = $derived(app.isRunning);
  const phase = $derived(conv ? app.phase[conv.id] : undefined);
  const lastUserIdx = $derived(conv ? conv.messages.findLastIndex((m) => m.role === 'user') : -1);
  const project = $derived(app.projects.find((p) => p.id === (conv?.projectId ?? app.draft.projectId)));
  const info = $derived(app.modelInfo);
  const activeProvider = $derived(app.activeProvider);
  const isExternal = $derived(activeProvider?.mode === 'external');
  const serverLine = $derived.by(() => {
    if (isExternal && activeProvider) {
      return { dot: app.model ? 'ready' : '', text: `${activeProvider.name} · ${info?.name ?? (app.model || 'Pick a model')}` };
    }
    const s = app.server;
    const here = s.modelId === app.model;
    if (here && s.state === 'ready') return { dot: 'ready', text: `${info?.name ?? 'Model'} is ready` };
    if (here && s.state === 'starting') return { dot: 'busy', text: `${info?.name ?? 'Model'} is loading…` };
    if (s.state === 'ready' && !here) {
      const other = app.catalog.find((m) => m.id === s.modelId)?.name ?? 'Another model';
      return { dot: '', text: `${other} is running; sending switches to ${info?.name ?? 'this model'}` };
    }
    return { dot: '', text: app.settings?.autoStartServer ? `${info?.name ?? 'The model'} starts when you send` : 'Server is off' };
  });

  // Follow the reply while it streams, unless the reader scrolled up.
  function onscroll() {
    if (!scroller) return;
    pinned = scroller.scrollHeight - scroller.scrollTop - scroller.clientHeight < 80;
  }

  $effect(() => {
    // Track message content so streaming deltas keep us at the bottom.
    const last = conv?.messages.at(-1);
    if (last?.role === 'assistant') {
      const step = last.steps.at(-1);
      void (step && 'text' in step ? step.text.length : step?.type);
    }
    void conv?.messages.length;
    if (pinned && scroller) scroller.scrollTop = scroller.scrollHeight;
  });

  // Opening another chat starts at its end.
  $effect(() => {
    void conv?.id;
    pinned = true;
    queueMicrotask(() => scroller && (scroller.scrollTop = scroller.scrollHeight));
  });

  function toBottom() {
    pinned = true;
    scroller?.scrollTo({ top: scroller.scrollHeight, behavior: 'smooth' });
  }

  /** Ctrl+Up: edit the last message (called by the shell). */
  export function editLast() {
    lastUser?.startEdit();
  }
</script>

{#if conv && conv.messages.length}
  <div class="chat">
    <div class="scroll" bind:this={scroller} {onscroll}>
      <div class="thread">
        {#each conv.messages as m, i (m.id)}
          {#if m.role === 'user'}
            {#if i === lastUserIdx}
              <UserMessage bind:this={lastUser} msg={m as UserMsg} canEdit={!running} />
            {:else}
              <UserMessage msg={m as UserMsg} canEdit={!running} />
            {/if}
          {:else}
            <AssistantMessage
              msg={m as AssistantMsg}
              live={running && i === conv.messages.length - 1}
              isLast={i === conv.messages.length - 1}
              {phase}
            />
          {/if}
        {/each}
        <div class="spacer"></div>
      </div>
    </div>

    {#if !pinned}
      <button class="jump" onclick={toBottom} transition:fly={{ y: 10, duration: 200 }} aria-label="Scroll to latest">
        <Icon name="arrow-down" size={16} animate />
      </button>
    {/if}

    <div class="dock">
      <Composer />
      <p class="fine">Runs on your PC. Replies can be wrong; check what matters.</p>
    </div>
  </div>
{:else}
  <div class="empty" in:fade={{ duration: 220 }}>
    <div class="hello" in:fly={{ y: 12, duration: 420, easing: cubicOut }}>
      {#if project}
        <button class="project-chip" onclick={() => app.openProject(project.id)}>
          <Icon name="folder" size={14} /> {project.name}
        </button>
      {/if}
      <h1>
        <span class="spark" aria-hidden="true"></span>
        {greeting()}{app.settings?.userName ? `, ${app.settings.userName}` : ''}
      </h1>
    </div>
    <div class="hero" in:fly={{ y: 18, duration: 480, delay: 60, easing: cubicOut }}>
      <Composer hero bind:this={heroComposer} />
      {#if app.allModels.length === 0}
        <div class="onboard glass-flat" in:fade={{ duration: 200 }}>
          <div class="ob-head">
            <span class="ob-title">
              {#if detected?.endpoints.length}
                Ready to connect — found running AI on your PC
              {:else if detected?.ggufFolders.length}
                Found local model files on your PC
              {:else}
                Choose how you want to run AI (1-click setup)
              {/if}
            </span>
            <button class="ob-scan" type="button" disabled={probing} onclick={runDetect} title="Re-check this PC for Ollama, LM Studio, or GGUF files">
              <Icon name="refresh-cw" size={12} />
              {probing ? 'Checking…' : 'Auto-detect'}
            </button>
          </div>
          <div class="ob-actions">
            {#if detected?.endpoints.length}
              {#each detected.endpoints as ep (ep.id)}
                <button class="ob-btn found" type="button" disabled={!!connecting} onclick={() => quickConnect(ep.name, ep.url)}>
                  <span class="dot ready"></span>
                  {connecting === ep.name ? 'Connecting…' : `Connect ${ep.name} (${ep.models.length})`}
                </button>
              {/each}
            {/if}
            {#if detected?.ggufFolders.length}
              {#each detected.ggufFolders as f (f.path)}
                {@const folderName = f.path.split(/[\\/]/).pop() ?? 'Models'}
                <button class="ob-btn found" type="button" disabled={!!connecting} onclick={() => quickScanPath(f.path, f.path)}>
                  <Icon name="folder-open" size={14} />
                  {connecting === f.path ? 'Scanning…' : `Use ${folderName} (${f.count} GGUF)`}
                </button>
              {/each}
            {/if}
            {#if !detected?.endpoints.some((e) => e.id === 'ollama')}
              <button class="ob-btn" type="button" disabled={!!connecting} onclick={() => quickConnect('Ollama', 'http://127.0.0.1:11434')}>
                <Icon name="server" size={14} />
                {connecting === 'Ollama' ? 'Connecting…' : 'Ollama'}
              </button>
            {/if}
            {#if !detected?.endpoints.some((e) => e.id === 'lmstudio')}
              <button class="ob-btn" type="button" disabled={!!connecting} onclick={() => quickConnect('LM Studio', 'http://127.0.0.1:1234')}>
                <Icon name="cpu" size={14} />
                {connecting === 'LM Studio' ? 'Connecting…' : 'LM Studio'}
              </button>
            {/if}
            <button class="ob-btn" type="button" disabled={!!connecting} onclick={quickScanGguf}>
              <Icon name="folder-open" size={14} />
              {connecting === 'gguf' ? 'Scanning…' : 'Pick GGUF folder'}
            </button>
            <button class="ob-btn primary" type="button" onclick={() => (setupTab = 'local')}>
              <Icon name="download" size={14} />
              Setup Local AI (1-Click)
            </button>
            <button class="ob-btn" type="button" onclick={() => (setupTab = 'cloud')}>
              <Icon name="zap" size={14} />
              Cloud Free Tier (Gemini / Groq)
            </button>
          </div>
          <p class="ob-tip">Nothing installed yet? Click <strong>Setup Local AI</strong> to download everything automatically, or <strong>Cloud Free Tier</strong> for instant chat without a GPU.</p>
        </div>
      {:else}
        <div class="status">
          <span class="dot {serverLine.dot}"></span>
          <span>{serverLine.text}</span>
          <span class="sep">·</span>
          {#if app.server.state === 'error' && !isExternal}
            <button class="link" onclick={() => app.openSettings('models')}>Fix in settings</button>
          {:else if !isExternal}
            <button class="link" onclick={() => (app.serverPanelOpen = true)}>Server and logs</button>
          {:else}
            <button class="link" onclick={() => app.openSettings('models')}>Model settings</button>
          {/if}
        </div>
        <div class="starters" in:fade={{ duration: 240, delay: 80 }}>
          {#each STARTERS as s (s.label)}
            <button class="starter" type="button" onclick={() => heroComposer?.setText(s.prompt)}>
              <Icon name={s.icon} size={13} />
              {s.label}
            </button>
          {/each}
        </div>
      {/if}
    </div>
  </div>
{/if}

{#if setupTab}
  {#await loadSetupWizard() then { default: SetupWizard }}
    <SetupWizard initialTab={setupTab} hasEngine={!!detected?.llamaServerPath} onclose={() => (setupTab = null)} />
  {/await}
{/if}

<style>
  .chat {
    position: relative;
    display: flex;
    flex-direction: column;
    height: 100%;
    min-height: 0;
  }
  .scroll {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    padding: 8px 28px 0;
    scrollbar-gutter: stable both-edges;
  }
  .thread {
    max-width: 780px;
    margin: 0 auto;
  }
  .spacer {
    height: 24px;
  }
  .dock {
    padding: 4px 28px 10px;
  }
  .scroll {
    mask-image: linear-gradient(to bottom, transparent 0, #000 18px, #000 calc(100% - 18px), transparent 100%);
  }
  .fine {
    margin: 8px 0 0;
    text-align: center;
    font-size: 11.5px;
    color: var(--ink-4);
  }
  .jump {
    position: absolute;
    left: 50%;
    bottom: 150px;
    translate: -50% 0;
    display: grid;
    place-items: center;
    width: 36px;
    height: 36px;
    border-radius: 50%;
    background: var(--glass-strong);
    box-shadow: var(--glass-rim), var(--glass-shadow-sm);
    color: var(--ink-2);
    z-index: 5;
  }
  .jump:hover {
    color: var(--ink);
  }
  .empty {
    height: 100%;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    padding: 0 28px 10vh;
  }
  .hello {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 14px;
    margin-bottom: 26px;
  }
  h1 {
    display: flex;
    align-items: center;
    gap: 14px;
    margin: 0;
    font-size: clamp(28px, 3.4vw, 38px);
    font-weight: 650;
    letter-spacing: -0.035em;
    color: var(--ink);
  }
  .spark {
    width: 30px;
    height: 30px;
    border-radius: 10px;
    background: radial-gradient(circle at 30% 28%, #fff 0 12%, transparent 13%), conic-gradient(from 210deg, #ff5a1f, #ffb48f, #b9dfec, #ff5a1f);
    box-shadow: 0 6px 18px -4px rgba(255, 90, 31, 0.55), inset 0 0 0 1px rgba(255, 255, 255, 0.5);
    animation: bob 5s ease-in-out infinite;
  }
  @keyframes bob {
    50% {
      transform: translateY(-3px) rotate(-6deg);
    }
  }
  .project-chip {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    height: 28px;
    padding: 0 12px;
    border-radius: 999px;
    font-size: 12.5px;
    font-weight: 600;
    color: var(--ink-2);
    background: var(--glass-flat);
    box-shadow: var(--glass-rim);
  }
  .hero {
    width: 100%;
    max-width: 760px;
  }
  .status {
    display: flex;
    align-items: center;
    justify-content: center;
    gap: 8px;
    margin-top: 16px;
    font-size: 12.5px;
    color: var(--ink-3);
  }
  .status .dot:not(.ready):not(.busy) {
    background: var(--ink-4);
  }
  .sep {
    color: var(--ink-4);
  }
  .link {
    font-weight: 600;
    color: var(--ink-2);
    text-decoration: underline;
    text-decoration-color: var(--line-strong);
    text-underline-offset: 3px;
  }
  .link:hover {
    color: var(--ember-text);
  }
  .onboard {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 10px;
    margin-top: 18px;
    padding: 14px 18px;
    border-radius: var(--radius-lg);
    box-shadow: var(--glass-rim);
  }
  .ob-title {
    font-size: 12.5px;
    font-weight: 600;
    color: var(--ink-2);
  }
  .ob-actions {
    display: flex;
    flex-wrap: wrap;
    justify-content: center;
    gap: 8px;
  }
  .ob-btn {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    padding: 6px 12px;
    border-radius: 999px;
    font-size: 12.5px;
    font-weight: 600;
    color: var(--ink);
    background: var(--glass-strong);
    box-shadow: inset 0 0 0 1px var(--line);
    transition: transform 0.16s var(--ease-out), box-shadow 0.18s, color 0.18s;
  }
  .ob-btn:hover:not(:disabled) {
    color: var(--ember-text);
    box-shadow: inset 0 0 0 1px var(--ember-line);
    transform: translateY(-1px);
  }
  .ob-btn:disabled {
    opacity: 0.6;
  }
  .ob-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    width: 100%;
  }
  .ob-scan {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    padding: 3px 9px;
    border-radius: 999px;
    font-size: 11.5px;
    font-weight: 600;
    color: var(--ink-3);
    background: var(--hover);
  }
  .ob-scan:hover:not(:disabled) {
    color: var(--ink);
  }
  .ob-btn.found {
    box-shadow: inset 0 0 0 1px var(--ember-line);
    background: linear-gradient(var(--ember-soft), var(--ember-soft)), var(--glass-strong);
  }
  .ob-btn.primary {
    color: #fff;
    background: var(--ember);
    box-shadow: 0 6px 18px -6px rgba(255, 90, 31, 0.55);
  }
  .ob-btn.primary:hover:not(:disabled) {
    color: #fff;
    filter: brightness(1.06);
    box-shadow: 0 8px 22px -6px rgba(255, 90, 31, 0.7);
  }
  .ob-tip {
    margin: 2px 0 0;
    font-size: 11.5px;
    color: var(--ink-3);
    text-align: center;
  }
  .starters {
    display: flex;
    flex-wrap: wrap;
    justify-content: center;
    gap: 8px;
    margin-top: 14px;
  }
  .starter {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    padding: 6px 12px;
    border-radius: 999px;
    font-size: 12px;
    font-weight: 550;
    color: var(--ink-2);
    background: var(--glass-flat);
    box-shadow: inset 0 0 0 1px var(--line);
    transition: background 0.18s, color 0.18s, transform 0.16s var(--ease-out);
  }
  .starter:hover {
    color: var(--ink);
    background: var(--glass-strong);
    transform: translateY(-1px);
  }
</style>
