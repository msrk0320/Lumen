<script lang="ts">
  import { getCurrentWebview } from '@tauri-apps/api/webview';
  import { fade, slide } from 'svelte/transition';
  import { cubicOut } from 'svelte/easing';
  import { api, errText, events } from '$lib/api';
  import { clearMarkdownCache } from '$lib/markdown';
  import { app } from '$lib/state.svelte';
  import type { AssistantMsg } from '$lib/types';
  import Background from './Background.svelte';
  import ChatView from './ChatView.svelte';
  import Icon from './Icon.svelte';
  import IconButton from './IconButton.svelte';
  import Sidebar from './Sidebar.svelte';
  import Toasts from './Toasts.svelte';
  import WindowControls from './WindowControls.svelte';

  // Heavy secondary panels are loaded on demand so initial boot JS & heap stay minimal.
  const loadSettings = () => import('./settings/Settings.svelte');
  const loadProject = () => import('./ProjectView.svelte');
  const loadArtifact = () => import('./ArtifactPanel.svelte');
  const loadServerPanel = () => import('./ServerPanel.svelte');
  const loadSearchPalette = () => import('./SearchPalette.svelte');
  const loadCloseDialog = () => import('./CloseDialog.svelte');

  let initError = $state('');
  let dragging = $state(false);
  let closeOpen = $state(false);
  let chatView = $state<{ editLast: () => void }>();
  let artWidth = $state(Math.round(window.innerWidth * 0.42));
  let resizing = $state(false);

  async function boot() {
    initError = '';
    try {
      await app.init();
      const pendingQuick = await api.takePendingQuick();
      if (pendingQuick) {
        app.newChat();
        await app.send(pendingQuick, []);
      } else {
        const lastId = localStorage.getItem('lumen-last-conv');
        if (lastId && app.convs.some((c) => c.id === lastId)) {
          await app.openConversation(lastId);
        }
      }
    } catch (err) {
      initError = errText(err);
    }
  }

  $effect(() => {
    boot();
    const unQuick = events.quickSubmit(async (text) => {
      app.newChat();
      await app.send(text, []);
    });
    const unClose = events.closePrompt(() => {
      closeOpen = true;
    });
    const unSettings = events.settingsUpdated((s) => {
      app.settings = s;
      app.applyTheme();
    });
    const unDrop = getCurrentWebview().onDragDropEvent((e) => {
      const p = e.payload;
      if (p.type === 'enter' || p.type === 'over') dragging = true;
      else if (p.type === 'leave') dragging = false;
      else if (p.type === 'drop') {
        dragging = false;
        if (app.view !== 'chat') app.view = 'chat';
        app.addFiles(p.paths);
        app.focusTick++;
      }
    });
    const media = matchMedia('(prefers-color-scheme: dark)');
    const onScheme = () => app.settings?.theme === 'system' && app.applyTheme();
    const onVis = () => {
      if (document.hidden) clearMarkdownCache();
    };
    media.addEventListener('change', onScheme);
    document.addEventListener('visibilitychange', onVis);
    return () => {
      unQuick.then((f) => f());
      unClose.then((f) => f());
      unSettings.then((f) => f());
      unDrop.then((f) => f());
      media.removeEventListener('change', onScheme);
      document.removeEventListener('visibilitychange', onVis);
    };
  });

  function lastReplyText(): string {
    const m = app.current?.messages.findLast((x) => x.role === 'assistant') as AssistantMsg | undefined;
    return m ? m.steps.filter((s) => s.type === 'text').map((s) => (s as { text: string }).text).join('\n\n') : '';
  }

  function onkeydown(e: KeyboardEvent) {
    const ctrl = e.ctrlKey || e.metaKey;
    const k = e.key.toLowerCase();
    const typing = e.target instanceof HTMLElement && (e.target.isContentEditable || /^(INPUT|TEXTAREA|SELECT)$/.test(e.target.tagName));
    // No browser reloads or printing in an app window.
    if (e.key === 'F5' || (ctrl && (k === 'r' || k === 'p'))) {
      e.preventDefault();
      return;
    }
    if (ctrl && !e.shiftKey && k === 'n') {
      e.preventDefault();
      app.newChat();
    } else if (ctrl && !e.shiftKey && k === 'k') {
      e.preventDefault();
      app.searchOpen = !app.searchOpen;
    } else if (ctrl && (k === 'b' || (e.shiftKey && k === 's'))) {
      e.preventDefault();
      app.sidebarOpen = !app.sidebarOpen;
    } else if (ctrl && e.key === ',') {
      e.preventDefault();
      app.openSettings(app.settingsTab);
    } else if (ctrl && e.shiftKey && k === 'l') {
      e.preventDefault();
      app.serverPanelOpen = !app.serverPanelOpen;
    } else if (ctrl && e.shiftKey && k === 'c') {
      const t = lastReplyText();
      if (t) {
        e.preventDefault();
        navigator.clipboard.writeText(t);
        app.toast('Copied the last reply', 'ok', 2200);
      }
    } else if (ctrl && e.key === 'ArrowUp' && app.view === 'chat') {
      const empty = !typing || (e.target as HTMLTextAreaElement).value === '';
      if (empty && !app.isRunning) {
        e.preventDefault();
        chatView?.editLast();
      }
    } else if (e.key === 'Escape' && !e.defaultPrevented) {
      if (closeOpen || app.searchOpen || app.serverPanelOpen) return;
      if (app.isRunning) {
        e.preventDefault();
        app.stop();
      } else if (app.artifact) {
        app.artifact = null;
      } else if (app.view === 'settings') {
        app.view = 'chat';
      }
    }
  }

  // Keep the browser menu (Reload, Inspect…) away, except where it is useful: text fields and selections.
  function oncontextmenu(e: MouseEvent) {
    const t = e.target as HTMLElement;
    const editable = t.isContentEditable || /^(INPUT|TEXTAREA)$/.test(t.tagName);
    if (!editable && !window.getSelection()?.toString()) e.preventDefault();
  }

  function startResize(e: PointerEvent) {
    resizing = true;
    const el = e.currentTarget as HTMLElement;
    el.setPointerCapture(e.pointerId);
    const move = (ev: PointerEvent) => {
      artWidth = Math.round(Math.max(360, Math.min(window.innerWidth * 0.68, window.innerWidth - ev.clientX - 10)));
    };
    const up = () => {
      resizing = false;
      el.removeEventListener('pointermove', move);
      el.removeEventListener('pointerup', up);
    };
    el.addEventListener('pointermove', move);
    el.addEventListener('pointerup', up);
  }

  const title = $derived(
    app.view === 'settings' ? 'Settings' : app.view === 'project' ? '' : app.current ? app.current.title || 'New chat' : '',
  );
  const convProject = $derived(app.view === 'chat' && app.current?.projectId ? app.projects.find((p) => p.id === app.current?.projectId) : undefined);

  const pill = $derived.by(() => {
    const s = app.server;
    const name = app.catalog.find((m) => m.id === s.modelId)?.name ?? 'Model';
    switch (s.state) {
      case 'ready': {
        // Live speed only while a reply is actually generating (not while a chat waits for an approval).
        const generating = Object.values(app.phase).some((p) => p === 'thinking' || p === 'writing');
        const live = generating && s.stats.gen;
        return { dot: 'ready', text: name, extra: live ? `${s.stats.gen!.toFixed(0)} tok/s` : '' };
      }
      case 'starting':
        return { dot: 'busy', text: `Loading ${name}`, extra: '' };
      case 'stopping':
        return { dot: 'busy', text: 'Stopping', extra: '' };
      case 'error':
        return { dot: 'error', text: 'Server error', extra: '' };
      default:
        return { dot: '', text: 'Server off', extra: '' };
    }
  });
</script>

<svelte:window {onkeydown} {oncontextmenu} />

<Background />

{#if app.ready}
  <div class="frame" class:resizing in:fade={{ duration: 260 }}>
    {#if app.sidebarOpen}
      <div class="side" transition:slide={{ axis: 'x', duration: 280, easing: cubicOut }}>
        <div class="side-inner"><Sidebar /></div>
      </div>
    {/if}

    <main class="main">
      <header class="bar" data-tauri-drag-region>
        {#if !app.sidebarOpen}
          <div class="left" transition:fade={{ duration: 160 }}>
            <WindowControls />
            <IconButton icon="panel-left-open" label="Show sidebar (Ctrl B)" size="sm" tipPos="bottom" onclick={() => (app.sidebarOpen = true)} />
            <IconButton icon="square-pen" label="New chat (Ctrl N)" size="sm" tipPos="bottom" onclick={() => app.newChat()} />
          </div>
        {/if}
        <div class="title" data-tauri-drag-region>
          {#if convProject}
            <button class="crumb" onclick={() => app.openProject(convProject.id)}>{convProject.name}</button>
            <Icon name="chevron-right" size={13} />
          {/if}
          {#key title}
            <span class="title-text" data-tauri-drag-region in:fade={{ duration: 180 }}>{title}</span>
          {/key}
        </div>
        <button class="pill" class:live={!!pill.extra} onclick={() => (app.serverPanelOpen = !app.serverPanelOpen)} data-tip="Model server and logs (Ctrl Shift L)" data-tip-pos="bottom">
          <span class="dot {pill.dot}"></span>
          <span class:shimmer={pill.dot === 'busy'}>{pill.text}</span>
          {#if pill.extra}<span class="extra tnum" in:fade>{pill.extra}</span>{/if}
        </button>
      </header>

      <div class="content">
        <div class="view">
          {#if app.view === 'settings'}
            {#await loadSettings() then { default: Settings }}
              <Settings />
            {/await}
          {:else if app.view === 'project'}
            {#await loadProject() then { default: ProjectView }}
              <ProjectView />
            {/await}
          {:else}
            <ChatView bind:this={chatView} />
          {/if}
        </div>
        {#if app.artifact && app.view === 'chat'}
          <div class="art" style:width="{artWidth}px" transition:slide={{ axis: 'x', duration: 300, easing: cubicOut }}>
            <div class="grip" role="separator" aria-orientation="vertical" aria-label="Resize preview" onpointerdown={startResize}></div>
            {#await loadArtifact() then { default: ArtifactPanel }}
              <ArtifactPanel />
            {/await}
          </div>
        {/if}
      </div>
    </main>
  </div>

  {#if app.serverPanelOpen}
    {#await loadServerPanel() then { default: ServerPanel }}
      <ServerPanel />
    {/await}
  {/if}
  {#if app.searchOpen}
    {#await loadSearchPalette() then { default: SearchPalette }}
      <SearchPalette />
    {/await}
  {/if}
  {#if closeOpen}
    {#await loadCloseDialog() then { default: CloseDialog }}
      <CloseDialog onclose={() => (closeOpen = false)} />
    {/await}
  {/if}

  {#if dragging}
    <div class="drop" transition:fade={{ duration: 140 }}>
      <div class="drop-card glass-strong">
        <Icon name="paperclip" size={26} animate />
        <span>Drop files to attach</span>
        <span class="muted">Text, code, PDF/DOCX/XLSX/CSV, and images</span>
      </div>
    </div>
  {/if}
{:else if initError}
  <div class="boot-error">
    <div class="glass-strong card">
      <Icon name="circle-alert" size={22} />
      <h2>Lumen couldn't start</h2>
      <p>{initError}</p>
      <button class="btn btn-ink" onclick={boot}>Try again</button>
    </div>
  </div>
{/if}

<Toasts />

<style>
  .frame {
    position: relative;
    z-index: 1;
    display: flex;
    height: 100vh;
    padding: 10px;
    gap: 10px;
  }
  .frame.resizing {
    cursor: col-resize;
    user-select: none;
  }
  .frame.resizing :global(iframe) {
    pointer-events: none;
  }
  .side {
    flex: none;
    width: 272px;
  }
  .side-inner {
    width: 272px;
    height: 100%;
  }
  .main {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
  }
  .bar {
    flex: none;
    display: flex;
    align-items: center;
    gap: 10px;
    height: 46px;
    padding: 0 6px 0 10px;
  }
  .left {
    display: flex;
    align-items: center;
    gap: 6px;
    margin-right: 6px;
  }
  .left :global(.lights) {
    margin-right: 8px;
  }
  .title {
    flex: 1;
    min-width: 0;
    display: flex;
    align-items: center;
    gap: 6px;
    color: var(--ink-3);
  }
  .title-text {
    font-size: 13.5px;
    font-weight: 600;
    color: var(--ink-2);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .crumb {
    font-size: 13.5px;
    font-weight: 500;
    color: var(--ink-3);
    white-space: nowrap;
  }
  .crumb:hover {
    color: var(--ink);
  }
  .pill {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    height: 32px;
    padding: 0 13px 0 12px;
    border-radius: 999px;
    font-size: 12.5px;
    font-weight: 600;
    color: var(--ink-2);
    background: var(--glass-flat);
    box-shadow: var(--glass-rim), 0 1px 3px rgba(60, 40, 20, 0.06);
    transition: background 0.15s;
  }
  .pill:hover {
    background: var(--glass-strong);
  }
  .pill .dot:not(.ready):not(.busy):not(.error) {
    background: var(--ink-4);
  }
  .extra {
    padding-left: 8px;
    border-left: 1px solid var(--line-strong);
    color: var(--green);
  }
  .content {
    flex: 1;
    min-height: 0;
    display: flex;
    gap: 10px;
  }
  .view {
    flex: 1;
    min-width: 0;
    min-height: 0;
  }
  .art {
    position: relative;
    flex: none;
    min-width: 0;
  }
  .grip {
    position: absolute;
    z-index: 3;
    left: -8px;
    top: 0;
    bottom: 0;
    width: 10px;
    cursor: col-resize;
  }
  .grip::after {
    content: '';
    position: absolute;
    left: 3px;
    top: 50%;
    width: 4px;
    height: 44px;
    translate: 0 -50%;
    border-radius: 4px;
    background: var(--line-strong);
    opacity: 0;
    transition: opacity 0.15s;
  }
  .grip:hover::after,
  .resizing .grip::after {
    opacity: 1;
  }
  .drop {
    position: fixed;
    inset: 0;
    z-index: 500;
    display: grid;
    place-items: center;
    background: rgba(255, 90, 31, 0.08);
    box-shadow: inset 0 0 0 3px var(--ember-line);
    pointer-events: none;
  }
  .drop-card {
    display: grid;
    justify-items: center;
    gap: 6px;
    padding: 28px 40px;
    border-radius: 26px;
    font-size: 15px;
    font-weight: 650;
    color: var(--ember-text);
  }
  .drop-card .muted {
    font-size: 12.5px;
    font-weight: 500;
  }
  .boot-error {
    position: relative;
    z-index: 1;
    height: 100vh;
    display: grid;
    place-items: center;
  }
  .card {
    display: grid;
    justify-items: center;
    gap: 10px;
    max-width: 440px;
    padding: 28px 32px;
    border-radius: 26px;
    text-align: center;
    color: var(--red);
  }
  .card h2 {
    margin: 0;
    font-size: 18px;
    color: var(--ink);
  }
  .card p {
    margin: 0 0 6px;
    font-size: 13.5px;
    color: var(--ink-2);
    user-select: text;
  }
</style>
