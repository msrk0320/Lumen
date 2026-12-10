<script lang="ts">
  import { open as openDialog } from '@tauri-apps/plugin-dialog';
  import { flip } from 'svelte/animate';
  import { fly, scale } from 'svelte/transition';
  import { cubicOut } from 'svelte/easing';
  import { tick } from 'svelte';
  import { app } from '$lib/state.svelte';
  import { api } from '$lib/api';
  import type { DetectedEnvironment, McpServerConfig, McpServerView } from '$lib/types';
  import Icon from '../Icon.svelte';
  import PageHeader from './PageHeader.svelte';
  import ConnectorCard from './ConnectorCard.svelte';
  import ConnectorEditor from './ConnectorEditor.svelte';
  import { ms } from './util';

  type Source = 'claude-code' | 'claude-desktop';
  const SOURCES: Record<Source, string> = { 'claude-code': 'Claude Code', 'claude-desktop': 'Claude desktop' };

  let importing = $state<Source | null>(null);
  let addingStarter = $state<string | null>(null);
  let envInfo = $state<DetectedEnvironment | null>(null);
  // `server: null` = adding.
  let editor = $state<{ server: McpServerView | null } | null>(null);
  let opener: HTMLElement | null = null;

  const running = $derived(app.mcp.filter((s) => s.config.enabled && s.status === 'ready').length);
  const existingNames = $derived(new Set(app.mcp.map((s) => s.name)));

  $effect(() => {
    api.detectEnvironment().then((d) => (envInfo = d)).catch(() => {});
  });

  const names = (list: string[]) => (list.length > 4 ? `${list.slice(0, 4).join(', ')} and ${list.length - 4} more` : list.join(', '));

  async function addStarter(kind: 'files' | 'web' | 'memory') {
    if (addingStarter) return;
    if (kind === 'web' && envInfo && !envInfo.hasUvx && !envInfo.hasNpx) {
      app.toast('Install Python (uv) or Node.js first to run built-in web fetch.', 'error', 6000);
      return;
    }
    if ((kind === 'files' || kind === 'memory') && envInfo && !envInfo.hasNpx) {
      app.toast('Node.js (npx) is required for this starter tool.', 'error', 6000);
      return;
    }
    addingStarter = kind;
    try {
      let name = '';
      let cfg: McpServerConfig;
      if (kind === 'files') {
        const picked = await openDialog({ title: 'Pick a folder the AI may read', directory: true });
        if (typeof picked !== 'string') return;
        name = 'files';
        cfg = { command: 'npx', args: ['-y', '@modelcontextprotocol/server-filesystem', picked], env: {}, headers: {}, enabled: true, toolPolicies: {} };
      } else if (kind === 'web') {
        name = 'web-fetch';
        cfg = envInfo?.hasUvx
          ? { command: 'uvx', args: ['mcp-server-fetch'], env: {}, headers: {}, enabled: true, toolPolicies: {} }
          : { command: 'npx', args: ['-y', '@modelcontextprotocol/server-fetch'], env: {}, headers: {}, enabled: true, toolPolicies: {} };
      } else {
        name = 'memory';
        cfg = { command: 'npx', args: ['-y', '@modelcontextprotocol/server-memory'], env: {}, headers: {}, enabled: true, toolPolicies: {} };
      }
      if (existingNames.has(name)) {
        app.toast(`"${name}" is already added — edit it below.`, 'info', 3500);
        return;
      }
      await api.mcpAdd(name, cfg);
      app.toast(`Added and started "${name}"`, 'ok', 3000);
    } catch (err) {
      app.fail(err);
    } finally {
      addingStarter = null;
    }
  }

  async function importFrom(source: Source) {
    importing = source;
    try {
      const r = await api.mcpImport(source);
      const from = SOURCES[source];
      const skipped = r.skipped.length ? ` Skipped ${names(r.skipped)}.` : '';
      if (r.added.length) app.toast(`Added ${names(r.added)} from ${from}.${skipped}`, 'ok', 6000);
      else if (r.skipped.length) app.toast(`Nothing new in ${from}.${skipped}`, 'info', 6000);
      else app.toast(`${from} has no connectors set up.`);
    } catch (err) {
      app.fail(err);
    } finally {
      importing = null;
    }
  }

  function openEditor(server: McpServerView | null) {
    opener = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    // A copy: the live object keeps changing while the sheet is open (status, tools).
    editor = { server: server ? $state.snapshot(server) : null };
  }

  async function closeEditor() {
    editor = null;
    await tick();
    if (opener?.isConnected) opener.focus({ preventScroll: true });
    opener = null;
  }
</script>

{#snippet importButtons(kind: 'lg' | 'sm')}
  {#each Object.entries(SOURCES) as [id, label] (id)}
    <button
      class="btn {kind === 'lg' ? 'lg btn-glass' : 'sm btn-glass'}"
      type="button"
      disabled={importing !== null}
      onclick={() => importFrom(id as Source)}
    >
      <Icon name={importing === id ? 'loader-circle' : 'download'} size={kind === 'lg' ? 17 : 15} />
      Import from {label}
    </button>
  {/each}
{/snippet}

<PageHeader
  title="Connectors"
  description="Tools from your other apps, through MCP servers. Lumen starts them for you and asks before anything risky."
>
  {#if app.mcp.length > 0}
    {@render importButtons('sm')}
    <button class="btn btn-ink sm" type="button" onclick={() => openEditor(null)}>
      <Icon name="plus" size={15} />
      Add connector
    </button>
    <span class="count muted tnum">{running} of {app.mcp.length} running</span>
  {/if}
</PageHeader>

{#if app.mcp.length === 0}
  <section class="empty glass-flat" in:fly={{ y: 10, duration: ms(300), easing: cubicOut }}>
    <span class="tile" aria-hidden="true"><Icon name="plug" size={26} stroke={1.8} /></span>
    <h2>Give your AI helpful tools</h2>
    <p>
      Connectors let the AI read files in a folder you choose, fetch web pages, or remember notes across chats —
      all running locally with an approval prompt before anything risky happens.
    </p>
    <div class="cta">
      <button class="btn lg btn-ink" type="button" disabled={addingStarter !== null} onclick={() => addStarter('files')}>
        <Icon name="folder-open" size={17} />
        Read a Folder
      </button>
      <button class="btn lg btn-glass" type="button" disabled={addingStarter !== null} onclick={() => addStarter('web')}>
        <Icon name="globe" size={17} />
        Fetch Web Pages
      </button>
      <button class="btn lg btn-glass" type="button" disabled={addingStarter !== null} onclick={() => addStarter('memory')}>
        <Icon name="brain" size={17} />
        Memory Notes
      </button>
    </div>
    <div class="sub-cta">
      {@render importButtons('sm')}
      <button class="btn btn-ghost sm" type="button" onclick={() => openEditor(null)}>
        <Icon name="plus" size={15} />
        Add custom connector
      </button>
    </div>
    <p class="fine">Starter tools ask your permission before writing or changing anything.</p>
  </section>
{:else}
  <div class="starters-bar">
    <span class="sbar-lbl">Quick add:</span>
    {#if !existingNames.has('files')}
      <button class="btn btn-glass sm" type="button" disabled={addingStarter !== null} onclick={() => addStarter('files')}>
        <Icon name="folder-open" size={13} /> Read a Folder
      </button>
    {/if}
    {#if !existingNames.has('web-fetch')}
      <button class="btn btn-glass sm" type="button" disabled={addingStarter !== null} onclick={() => addStarter('web')}>
        <Icon name="globe" size={13} /> Fetch Web Pages
      </button>
    {/if}
    {#if !existingNames.has('memory')}
      <button class="btn btn-glass sm" type="button" disabled={addingStarter !== null} onclick={() => addStarter('memory')}>
        <Icon name="brain" size={13} /> Memory Notes
      </button>
    {/if}
  </div>
  <div class="list">
    {#each app.mcp as v (v.name)}
      <div
        class="item"
        animate:flip={{ duration: ms(320), easing: cubicOut }}
        in:fly={{ y: 12, duration: ms(300), easing: cubicOut }}
        out:scale={{ start: 0.97, duration: ms(180), easing: cubicOut }}
      >
        <ConnectorCard server={v} onedit={() => openEditor(v)} />
      </div>
    {/each}
  </div>
{/if}

{#if editor}
  <ConnectorEditor server={editor.server} onclose={closeEditor} />
{/if}

<style>
  .count {
    margin-left: auto;
    font-size: 12.5px;
    font-weight: 550;
  }
  .list {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 12px;
  }
  .item {
    min-width: 0;
  }
  .empty {
    display: flex;
    flex-direction: column;
    align-items: center;
    padding: 44px 40px 30px;
    border-radius: var(--radius-xl);
    text-align: center;
  }
  .tile {
    display: grid;
    place-items: center;
    width: 60px;
    height: 60px;
    margin-bottom: 18px;
    border-radius: 19px;
    color: var(--ember-text);
    background: var(--glass-strong);
    box-shadow: var(--glass-rim), var(--glass-shadow-sm);
  }
  h2 {
    margin: 0;
    font-size: 19px;
    font-weight: 700;
    letter-spacing: -0.015em;
  }
  .empty p {
    max-width: 52ch;
    margin: 10px 0 0;
    font-size: 14px;
    line-height: 1.6;
    color: var(--ink-2);
  }
  .cta {
    display: flex;
    flex-wrap: wrap;
    justify-content: center;
    gap: 10px;
    margin-top: 24px;
  }
  .sub-cta {
    display: flex;
    flex-wrap: wrap;
    justify-content: center;
    gap: 8px;
    margin-top: 14px;
  }
  .starters-bar {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
    margin-bottom: 12px;
  }
  .sbar-lbl {
    font-size: 12px;
    font-weight: 600;
    color: var(--ink-3);
  }
  .empty .fine {
    margin: 14px 0 0;
    font-size: 12.5px;
    color: var(--ink-3);
  }
</style>
