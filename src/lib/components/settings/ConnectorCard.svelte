<script lang="ts">
  import { slide, fly } from 'svelte/transition';
  import { cubicOut } from 'svelte/easing';
  import { tick } from 'svelte';
  import { app } from '$lib/state.svelte';
  import { api } from '$lib/api';
  import type { McpServerView, McpToolView, Policy } from '$lib/types';
  import Icon from '../Icon.svelte';
  import IconButton from '../IconButton.svelte';
  import Segmented from '../Segmented.svelte';
  import Toggle from '../Toggle.svelte';
  import { summarize } from './connector-form';
  import { ms } from './util';

  interface Props {
    server: McpServerView;
    onedit: () => void;
  }
  let { server, onedit }: Props = $props();

  const POLICIES: { value: Policy; label: string }[] = [
    { value: 'auto', label: 'Auto' },
    { value: 'ask', label: 'Ask' },
    { value: 'off', label: 'Off' },
  ];
  const FILTER_FROM = 12;

  let toolsOpen = $state(false);
  let logOpen = $state(false);
  let confirming = $state(false);
  let removing = $state(false);
  let restarting = $state(false);
  let filter = $state('');
  let removeBtn: HTMLButtonElement | undefined = $state();

  // Optimistic values: shown at once, dropped when the server's own update arrives (or the call fails).
  let optEnabled = $state<boolean | null>(null);
  let optPolicy = $state<Record<string, Policy>>({});

  $effect(() => {
    if (optEnabled !== null && server.config.enabled === optEnabled) optEnabled = null;
  });
  $effect(() => {
    for (const t of server.tools) if (optPolicy[t.name] === t.policy) delete optPolicy[t.name];
  });

  const enabled = $derived(optEnabled ?? server.config.enabled);
  // Switched on but the server has not reported back yet: it is about to connect.
  const status = $derived(!enabled ? 'off' : server.status === 'off' ? 'connecting' : server.status);
  const dot = $derived({ ready: 'ready', connecting: 'busy', error: 'error', off: '' }[status]);

  const cfg = $derived(server.config);
  const cmdline = $derived(summarize(cfg));
  const tip = $derived(cfg.cwd ? `${cmdline}\nin ${cfg.cwd}` : cmdline);

  const pol = (t: McpToolView): Policy => optPolicy[t.name] ?? t.policy;
  const askCount = $derived(server.tools.filter((t) => pol(t) === 'ask').length);
  const offCount = $derived(server.tools.filter((t) => pol(t) === 'off').length);
  const summary = $derived(
    [String(server.tools.length), askCount && `${askCount} ask`, offCount && `${offCount} off`].filter(Boolean).join(' · '),
  );
  const q = $derived(filter.trim().toLowerCase());
  const shown = $derived(q ? server.tools.filter((t) => `${t.name} ${t.description}`.toLowerCase().includes(q)) : server.tools);
  const flat = (s: string) => s.replace(/\s+/g, ' ').trim();
  const long = (s: string) => (s.length > 700 ? `${s.slice(0, 700)}…` : s);

  async function toggle(on: boolean) {
    optEnabled = on;
    try {
      await api.mcpSetEnabled(server.name, on);
    } catch (err) {
      optEnabled = null;
      app.fail(err);
    }
  }

  async function restart() {
    restarting = true;
    try {
      await api.mcpRestart(server.name);
    } catch (err) {
      app.fail(err);
    } finally {
      restarting = false;
    }
  }

  async function remove() {
    removing = true;
    try {
      await api.mcpRemove(server.name);
    } catch (err) {
      removing = false;
      confirming = false;
      app.fail(err);
    }
  }

  async function setPolicy(tools: McpToolView[], policy: Policy) {
    const todo = tools.filter((t) => pol(t) !== policy);
    if (!todo.length) return;
    for (const t of todo) optPolicy[t.name] = policy;
    try {
      await Promise.all(todo.map((t) => api.mcpSetToolPolicy(server.name, t.name, policy)));
    } catch (err) {
      for (const t of todo) delete optPolicy[t.name];
      app.fail(err);
    }
  }

  async function cancelRemove() {
    confirming = false;
    await tick();
    removeBtn?.focus();
  }

  // The confirm strip fades back by itself so a stray click never leaves a loaded delete button.
  $effect(() => {
    if (!confirming) return;
    const t = setTimeout(() => (confirming = false), 7000);
    return () => clearTimeout(t);
  });

  const focusNow = (el: HTMLElement) => el.focus({ preventScroll: true });
  const toBottom = (el: HTMLElement) => {
    void server.stderrTail;
    el.scrollTop = el.scrollHeight;
  };
</script>

<article class="card glass-flat" class:err={status === 'error'} class:off={status === 'off'}>
  <div class="head">
    <i class="dot {dot}"></i>
    <div class="id">
      <span class="name">{server.name}</span>
      {#if status === 'ready'}
        <span class="meta tnum">{server.tools.length} {server.tools.length === 1 ? 'tool' : 'tools'}</span>
      {:else if status === 'connecting'}
        <span class="meta shimmer">Connecting…</span>
      {:else if status === 'error'}
        <span class="meta bad">Failed</span>
      {:else}
        <span class="meta">Off</span>
      {/if}
    </div>

    <div class="acts">
      {#if confirming}
        <div class="confirm" in:fly={{ x: 14, duration: ms(220), easing: cubicOut }} role="alertdialog" aria-label="Remove {server.name}?" tabindex="-1" onkeydown={(e) => e.key === 'Escape' && (e.stopPropagation(), cancelRemove())}>
          <span>Remove {server.name}?</span>
          <button class="btn btn-ghost sm" type="button" disabled={removing} onclick={cancelRemove} {@attach focusNow}>Cancel</button>
          <button class="btn sm sure" type="button" disabled={removing} onclick={remove}>
            {#if removing}<Icon name="loader-circle" size={14} />{/if}Remove
          </button>
        </div>
      {:else}
        <div class="tools-act" in:fly={{ x: -8, duration: ms(200), easing: cubicOut }}>
          <IconButton
            size="sm"
            icon={restarting ? 'loader-circle' : 'refresh-cw'}
            label="Restart"
            disabled={!enabled || restarting}
            onclick={restart}
          />
          <IconButton size="sm" icon="pencil" label="Edit" onclick={onedit} />
          <button class="icon-btn sm del" type="button" aria-label="Remove" data-tip="Remove" bind:this={removeBtn} onclick={() => (confirming = true)}>
            <Icon name="trash-2" size={16} />
          </button>
          <Toggle size="sm" label="Enable {server.name}" checked={enabled} onchange={toggle} />
        </div>
      {/if}
    </div>
  </div>

  <div class="cmd-wrap" data-tip={tip} data-tip-pos="bottom">
    <Icon name={cfg.command ? 'terminal' : 'globe'} size={14} />
    <span class="cmd">{cmdline || 'No command'}</span>
  </div>

  {#if status === 'error'}
    <div class="errbox" transition:slide={{ duration: ms(220), easing: cubicOut }}>
      <Icon name="circle-alert" size={16} />
      <p>{server.error || 'The connector stopped. Restart it, or open Server output for what it said.'}</p>
    </div>
  {/if}

  {#if server.stderrTail.trim()}
    <button class="disc log" type="button" aria-expanded={logOpen} onclick={() => (logOpen = !logOpen)}>
      <span class="chev" class:open={logOpen}><Icon name="chevron-right" size={14} /></span>
      Server output
    </button>
    {#if logOpen}
      <pre class="console" transition:slide={{ duration: ms(240), easing: cubicOut }} {@attach toBottom}>{server.stderrTail.trimEnd()}</pre>
    {/if}
  {/if}

  {#if server.tools.length > 0}
    <button class="disc tools" type="button" aria-expanded={toolsOpen} aria-controls="tools-{server.name}" onclick={() => (toolsOpen = !toolsOpen)}>
      <span class="chev" class:open={toolsOpen}><Icon name="chevron-right" size={14} /></span>
      <Icon name="wrench" size={14} />
      <span>Tools</span>
      <span class="sum tnum">{summary}</span>
    </button>

    {#if toolsOpen}
      <div class="panel" id="tools-{server.name}" transition:slide={{ duration: ms(280), easing: cubicOut }}>
        <p class="hint explain">
          <b>Auto</b> runs on its own. <b>Ask</b> shows an approval prompt first. <b>Off</b> hides the tool from the model.
          Tools that export, delete, write or run code start as Ask.
        </p>

        <div class="bar">
          {#if server.tools.length > FILTER_FROM}
            <div class="search">
              <Icon name="search" size={15} />
              <input class="field" type="text" placeholder="Filter {server.tools.length} tools" aria-label="Filter tools" spellcheck="false" bind:value={filter} />
              {#if filter}
                <button class="icon-btn sm clear" type="button" aria-label="Clear filter" onclick={() => (filter = '')}><Icon name="x" size={14} /></button>
              {/if}
            </div>
          {/if}
          <div class="bulk" role="group" aria-label="Set the policy of {q ? 'the shown' : 'all'} tools">
            <span>{q ? `${shown.length} shown` : 'All tools'}</span>
            <button class="btn btn-glass sm" type="button" disabled={!shown.length} onclick={() => setPolicy(shown, 'auto')}>Auto</button>
            <button class="btn btn-glass sm" type="button" disabled={!shown.length} onclick={() => setPolicy(shown, 'ask')}>Ask</button>
          </div>
        </div>

        <ul class="rows">
          {#each shown as t (t.name)}
            <li class="row" class:dim={pol(t) === 'off'}>
              <div class="info">
                <span class="tname">{t.name}</span>
                {#if t.description.trim()}
                  <span class="tdesc" data-tip={long(t.description.trim())}><span>{flat(t.description)}</span></span>
                {:else}
                  <span class="tdesc none">No description</span>
                {/if}
              </div>
              <div class="pol" role="group" aria-label="Policy for {t.name}">
                <Segmented size="sm" options={POLICIES} value={pol(t)} onchange={(p) => setPolicy([t], p)} />
              </div>
            </li>
          {:else}
            <li class="none-found">No tool matches “{filter.trim()}”.</li>
          {/each}
        </ul>
      </div>
    {/if}
  {:else if status === 'ready'}
    <p class="quiet">This server is running but exposes no tools.</p>
  {:else if status === 'off'}
    <p class="quiet">Switch it on and its tools appear here.</p>
  {/if}
</article>

<style>
  .card {
    padding: 16px 18px 6px;
    border-radius: var(--radius-lg);
    transition: box-shadow 0.3s;
  }
  .card.err {
    box-shadow: var(--glass-rim), var(--glass-shadow-sm), inset 0 0 0 1px color-mix(in srgb, var(--red) 38%, transparent);
  }
  .head {
    display: flex;
    align-items: center;
    gap: 12px;
    min-height: 32px;
  }
  .id {
    flex: 1;
    min-width: 0;
    display: flex;
    align-items: baseline;
    gap: 10px;
  }
  .name {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-size: 15px;
    font-weight: 650;
    letter-spacing: -0.01em;
  }
  .off .name {
    color: var(--ink-2);
  }
  .meta {
    flex: none;
    font-size: 12.5px;
    font-weight: 550;
    color: var(--ink-3);
  }
  .meta.bad {
    color: var(--red);
  }
  .acts {
    flex: none;
    min-height: 32px;
    display: flex;
    align-items: center;
  }
  .tools-act {
    display: flex;
    align-items: center;
    gap: 2px;
  }
  .tools-act :global(.toggle) {
    margin-left: 10px;
  }
  .del:hover:not(:disabled) {
    color: var(--red);
    background: var(--red-soft);
  }
  .confirm {
    display: flex;
    align-items: center;
    gap: 6px;
    font-size: 13px;
    font-weight: 600;
    color: var(--ink-2);
  }
  .confirm > span {
    margin-right: 4px;
    max-width: 220px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .sure {
    background: var(--red);
    color: #fff;
  }
  .sure:hover:not(:disabled) {
    background: color-mix(in srgb, var(--red) 88%, #000);
  }

  .cmd-wrap {
    display: flex;
    align-items: center;
    gap: 8px;
    margin: 6px 0 0 20px;
    min-width: 0;
    color: var(--ink-3);
  }
  .cmd {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font: 12.5px var(--mono);
    color: var(--ink-2);
  }
  /* long text: wrap it, and anchor to the left edge so it never leaves the window */
  .cmd-wrap[data-tip]:hover::after,
  .tdesc[data-tip]:hover::after {
    left: 0;
    transform: none;
    width: max-content;
    max-width: min(480px, 70vw);
    white-space: pre-wrap;
    overflow-wrap: anywhere;
    text-align: left;
    font-family: var(--mono);
    font-weight: 450;
  }
  .tdesc[data-tip]:hover::after {
    font-family: var(--font);
    font-weight: 500;
    line-height: 1.4;
  }

  .errbox {
    display: flex;
    gap: 10px;
    align-items: flex-start;
    margin: 12px 0 2px;
    padding: 10px 12px;
    border-radius: var(--radius-sm);
    background: var(--red-soft);
    color: var(--red);
    font-size: 13px;
    line-height: 1.45;
  }
  .errbox :global(.icon) {
    margin-top: 2px;
  }
  .errbox p {
    margin: 0;
    min-width: 0;
    overflow-wrap: anywhere;
    user-select: text;
  }

  .disc {
    display: flex;
    align-items: center;
    gap: 7px;
    width: 100%;
    height: 38px;
    margin-top: 6px;
    padding: 0 2px;
    border-top: 1px solid var(--line);
    font-size: 13px;
    font-weight: 600;
    color: var(--ink-2);
    text-align: left;
    transition: color 0.15s;
  }
  .disc:hover {
    color: var(--ink);
  }
  .disc.log {
    margin-top: 10px;
    height: 32px;
    border-top: 0;
    font-size: 12.5px;
    color: var(--ink-3);
  }
  .chev {
    display: grid;
    transition: transform 0.35s var(--ease-spring);
  }
  .chev.open {
    transform: rotate(90deg);
  }
  .sum {
    margin-left: auto;
    font-size: 12.5px;
    font-weight: 550;
    color: var(--ink-3);
  }
  .console {
    margin: 0 0 4px;
    max-height: 220px;
    overflow: auto;
    padding: 12px 14px;
    border-radius: var(--radius-sm);
    background: var(--console);
    color: var(--console-ink);
    font: 12px/1.55 var(--mono);
    white-space: pre-wrap;
    overflow-wrap: anywhere;
    user-select: text;
    cursor: text;
  }

  .panel {
    padding: 0 0 12px;
  }
  .explain {
    margin: 2px 2px 12px;
  }
  .explain b {
    font-weight: 650;
    color: var(--ink-2);
  }
  .bar {
    display: flex;
    align-items: center;
    gap: 12px;
    margin-bottom: 6px;
  }
  .search {
    position: relative;
    flex: 1;
    min-width: 0;
  }
  .search > :global(.icon) {
    position: absolute;
    left: 12px;
    top: 50%;
    translate: 0 -50%;
    color: var(--ink-4);
    pointer-events: none;
  }
  .search .field {
    height: 34px;
    padding: 0 34px 0 34px;
    border-radius: 999px;
  }
  .clear {
    position: absolute;
    right: 4px;
    top: 3px;
  }
  .bulk {
    display: flex;
    align-items: center;
    gap: 6px;
    margin-left: auto;
    font-size: 12.5px;
    font-weight: 550;
    color: var(--ink-3);
  }
  .bulk span {
    margin-right: 4px;
  }

  .rows {
    margin: 0;
    padding: 0;
    list-style: none;
  }
  .row {
    display: flex;
    align-items: center;
    gap: 16px;
    margin: 0 -8px;
    padding: 8px;
    border-radius: 12px;
    transition: background 0.12s;
  }
  .row + .row {
    margin-top: 1px;
  }
  .row:hover {
    background: var(--hover);
  }
  .info {
    flex: 1;
    min-width: 0;
    display: grid;
    gap: 1px;
  }
  .tname {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font: 600 12.5px var(--mono);
    color: var(--ink);
    transition: opacity 0.2s;
  }
  .dim .tname {
    opacity: 0.5;
  }
  .tdesc {
    display: block;
    min-width: 0;
    font-size: 12.5px;
    color: var(--ink-3);
  }
  .tdesc > span {
    display: block;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .tdesc.none {
    font-style: italic;
    color: var(--ink-4);
  }
  .pol {
    flex: none;
    width: 168px;
  }
  .none-found {
    padding: 18px 8px;
    font-size: 13px;
    color: var(--ink-3);
  }
  .quiet {
    margin: 10px 0 12px;
    padding-top: 10px;
    border-top: 1px solid var(--line);
    font-size: 12.5px;
    color: var(--ink-3);
  }
</style>
