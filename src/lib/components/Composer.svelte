<script lang="ts">
  import { open as openDialog } from '@tauri-apps/plugin-dialog';
  import { fly, scale } from 'svelte/transition';
  import { backOut, cubicOut } from 'svelte/easing';
  import { Tween } from 'svelte/motion';
  import { api } from '$lib/api';
  import { liquid } from '$lib/glass';
  import { app } from '$lib/state.svelte';
  import { attachmentEstimate } from '$lib/time';
  import { fmtTokens } from '$lib/time';
  import type { Attachment, Effort } from '$lib/types';
  import Icon from './Icon.svelte';
  import IconButton from './IconButton.svelte';
  import Popover from './Popover.svelte';
  import Toggle from './Toggle.svelte';

  interface Props {
    /** Centered, larger composer on the empty new-chat screen. */
    hero?: boolean;
  }
  let { hero = false }: Props = $props();

  let text = $state('');
  let area = $state<HTMLTextAreaElement>();
  let menu = $state<'model' | 'effort' | 'tools' | null>(null);
  let hotSend = $state(false);
  let hotModel = $state(false);
  let hotTools = $state(false);
  let hotEffort = $state(false);
  let starting = $state(false);
  let refreshingId = $state<string | null>(null);
  let modelFilter = $state('');

  const running = $derived(app.isRunning);
  const canSend = $derived(!running && (text.trim().length > 0 || app.pending.length > 0));
  const info = $derived(app.modelInfo);
  const activeProvider = $derived(app.activeProvider);
  const isExternal = $derived(activeProvider?.mode === 'external');
  const serverHere = $derived(!isExternal && app.server.modelId === app.model);
  const modelDot = $derived(
    isExternal
      ? (app.model ? 'ready' : '')
      : serverHere && app.server.state === 'ready'
        ? 'ready'
        : serverHere && app.server.state === 'starting'
          ? 'busy'
          : app.server.state === 'error' && serverHere
            ? 'error'
            : '',
  );
  const showFilter = $derived(app.allModels.length > 8);
  const filteredGroups = $derived.by(() => {
    const q = modelFilter.trim().toLowerCase();
    return app.groupedModels
      .map((g) => ({
        provider: g.provider,
        models: q
          ? g.models.filter((m) => m.name.toLowerCase().includes(q) || m.id.toLowerCase().includes(q) || g.provider.name.toLowerCase().includes(q))
          : g.models,
      }))
      .filter((g) => (!q && g.provider.enabled) || g.models.length > 0);
  });
  const thinkingStyle = $derived(info?.effortStyle === 'thinking');
  const efforts = $derived<{ value: Effort; label: string; sub: string }[]>(
    thinkingStyle
      ? [
          { value: 'auto', label: 'Auto', sub: 'The model decides' },
          { value: 'off', label: 'Off', sub: 'Answer at once, fastest' },
          { value: 'high', label: 'On', sub: 'Think before answering' },
        ]
      : [
          { value: 'auto', label: 'Auto', sub: 'The model decides' },
          { value: 'off', label: 'Off', sub: 'Answer at once, fastest' },
          { value: 'low', label: 'Low', sub: 'A short think' },
          { value: 'high', label: 'High', sub: 'Thinks it through' },
          { value: 'max', label: 'Max', sub: 'Longest think, best for hard problems' },
        ],
  );
  const effortLabel = $derived(efforts.find((e) => e.value === app.effort)?.label ?? 'Auto');

  const enabledServers = $derived(app.mcp.filter((s) => s.config.enabled));
  const toolCount = $derived(app.readyTools);

  // Context meter: tokens of the last finished turn against the slot size (falling back to -c in settings).
  const configuredCtx = $derived.by(() => {
    const m = app.settings?.llamaExtraArgs?.match(/(?:^|\s)(?:-c|--ctx-size)\s+(\d+)/);
    return m ? Number(m[1]) : 131072;
  });
  const nCtx = $derived(app.server.nCtx ?? configuredCtx);
  const used = $derived.by(() => {
    const msgs = app.current?.messages ?? [];
    for (let i = msgs.length - 1; i >= 0; i--) {
      const m = msgs[i];
      if (m.role === 'assistant' && m.stats?.contextTokens) return m.stats.contextTokens;
    }
    return 0;
  });
  const ring = new Tween(0, { duration: 600, easing: cubicOut });
  $effect(() => {
    ring.target = Math.min(1, used / nCtx);
  });

  $effect(() => {
    app.focusTick;
    queueMicrotask(() => area?.focus());
  });

  // Grow with the text up to ~40% of the window.
  $effect(() => {
    text;
    if (!area) return;
    area.style.height = 'auto';
    area.style.height = `${Math.min(area.scrollHeight, Math.round(window.innerHeight * 0.4))}px`;
  });

  async function send() {
    if (!canSend) return;
    const t = text.trim();
    const files = app.pending;
    text = '';
    app.pending = [];
    if (!(await app.send(t, files))) {
      // Keep what was typed when the send fails.
      text = t;
      app.pending = files;
    }
  }

  function onkeydown(e: KeyboardEvent) {
    const withEnter = app.settings?.sendWithEnter ?? true;
    if (e.key === 'Enter' && !e.shiftKey && !e.isComposing) {
      if (withEnter ? !e.ctrlKey : e.ctrlKey) {
        e.preventDefault();
        send();
      }
    } else if (e.key === 'Escape' && running) {
      e.preventDefault();
      app.stop();
    }
  }

  async function attach() {
    try {
      const picked = await openDialog({ multiple: true, title: 'Attach files' });
      if (!picked) return;
      await app.addFiles(Array.isArray(picked) ? picked : [picked]);
      area?.focus();
    } catch (err) {
      app.fail(err);
    }
  }

  // Pasted images arrive as files without a path: read them in the page.
  function onpaste(e: ClipboardEvent) {
    const items = [...(e.clipboardData?.files ?? [])].filter((f) => f.type.startsWith('image/'));
    if (!items.length) return;
    e.preventDefault();
    for (const f of items) {
      const reader = new FileReader();
      reader.onload = () => {
        const att: Attachment = { name: f.name || `pasted-${Date.now()}.png`, kind: 'image', dataUrl: String(reader.result), size: f.size };
        app.pending.push(att);
      };
      reader.readAsDataURL(f);
    }
  }

  async function pickModel(providerId: string, modelId: string) {
    menu = null;
    modelFilter = '';
    await app.setChatOption({ providerId, model: modelId });
  }

  async function refreshProvider(e: MouseEvent, providerId: string) {
    e.stopPropagation();
    if (refreshingId) return;
    refreshingId = providerId;
    try {
      await app.refreshProvider(providerId);
    } catch (err) {
      app.fail(err);
    } finally {
      refreshingId = null;
    }
  }

  async function startModel(id: string) {
    starting = true;
    try {
      await api.serverStart(id);
    } catch (err) {
      app.fail(err);
    } finally {
      starting = false;
    }
  }

  function toggleServer(name: string, on: boolean) {
    const off = new Set(app.mcpOff);
    if (on) off.delete(name);
    else off.add(name);
    app.setChatOption({ mcpOff: [...off] });
  }

  /** Fills the input box (e.g., from a starter prompt chip) and focuses it. */
  export function setText(v: string) {
    text = v;
    queueMicrotask(() => area?.focus());
  }

  const placeholder = $derived(
    app.allModels.length === 0
      ? 'Connect a model below to start chatting…'
      : app.current
        ? 'Reply…'
        : `Message ${info?.name ?? 'Lumen'}…`,
  );
  const imageWarning = $derived(app.pending.some((a) => a.kind === 'image') && !isExternal && !(serverHere && app.server.vision));
</script>

<div class="composer-wrap" class:hero>
  <div class="composer" {@attach liquid({ bezelWidth: 16, glassThickness: 60, refractiveIndex: 1.42 })}>
    {#if app.pending.length}
      <div class="files" transition:fly={{ y: 6, duration: 200 }}>
        {#each app.pending as a, i (a.path ?? a.name + i)}
          <div class="file" transition:scale={{ duration: 220, start: 0.8, easing: backOut }}>
            {#if a.kind === 'image' && a.dataUrl}
              <img src={a.dataUrl} alt="" />
            {:else}
              <span class="ext">{(a.name.split('.').pop() ?? 'txt').slice(0, 4)}</span>
            {/if}
            <span class="meta">
              <span class="fname">{a.name}</span>
              <span class="size">{attachmentEstimate(a.kind, a.text?.length, a.size)}</span>
            </span>
            <button class="x" aria-label="Remove {a.name}" onclick={() => app.pending.splice(i, 1)}><Icon name="x" size={12} /></button>
          </div>
        {/each}
      </div>
      {#if imageWarning}
        <p class="warn"><Icon name="info" size={13} /> This model can't see images; they're sent as names only.</p>
      {/if}
    {/if}

    <textarea
      bind:this={area}
      bind:value={text}
      {placeholder}
      rows="1"
      {onkeydown}
      {onpaste}
      spellcheck="true"
    ></textarea>

    <div class="bar">
      <IconButton icon="paperclip" label="Attach files" onclick={attach} />

      <Popover open={menu === 'tools'} onclose={() => (menu = null)} placement={hero ? 'bottom-start' : 'top-start'} width={300}>
        {#snippet trigger()}
          <button
            class="chip"
            class:active={menu === 'tools'}
            onclick={() => (menu = menu === 'tools' ? null : 'tools')}
            onmouseenter={() => (hotTools = true)}
            onmouseleave={() => (hotTools = false)}
            data-tip={menu ? '' : 'Connectors for this chat'}
          >
            <Icon name="plug" size={15} animate={hotTools} />
            {#if toolCount}<span class="count tnum">{toolCount}</span>{/if}
          </button>
        {/snippet}
        <div class="menu-title">Connectors in this chat</div>
        {#each enabledServers as s (s.name)}
          <div class="menu-item server-row">
            <span class="dot {s.status === 'ready' ? 'ready' : s.status === 'connecting' ? 'busy' : s.status === 'error' ? 'error' : ''}"></span>
            <span class="srv">
              {s.name}
              <span class="sub">
                {#if s.status === 'ready'}{s.tools.filter((t) => t.policy !== 'off').length} tools{:else if s.status === 'connecting'}Connecting…{:else if s.status === 'error'}{s.error ?? 'Failed to start'}{:else}Off{/if}
              </span>
            </span>
            <Toggle size="sm" checked={!app.mcpOff.includes(s.name)} onchange={(on) => toggleServer(s.name, on)} label={s.name} />
          </div>
        {:else}
          <p class="empty-menu">No connectors switched on. Add your MCP servers to let the model use your apps.</p>
        {/each}
        <div class="menu-sep"></div>
        <button class="menu-item" onclick={() => { menu = null; app.openSettings('connectors'); }}>
          <Icon name="sliders-horizontal" size={15} /> Manage connectors
        </button>
      </Popover>

      <Popover open={menu === 'effort'} onclose={() => (menu = null)} placement={hero ? 'bottom-start' : 'top-start'} width={250}>
        {#snippet trigger()}
          <button
            class="chip"
            class:active={menu === 'effort'}
            class:lit={app.effort !== 'auto' && app.effort !== 'off'}
            onclick={() => (menu = menu === 'effort' ? null : 'effort')}
            onmouseenter={() => (hotEffort = true)}
            onmouseleave={() => (hotEffort = false)}
            data-tip={menu ? '' : 'Thinking effort'}
          >
            <Icon name="lightbulb" size={15} animate={hotEffort} />
            <span>{effortLabel}</span>
          </button>
        {/snippet}
        <div class="menu-title">Thinking</div>
        {#each efforts as e (e.value)}
          <button class="menu-item" class:active={app.effort === e.value} onclick={() => { menu = null; app.setChatOption({ effort: e.value }); }}>
            <span>{e.label}<span class="sub">{e.sub}</span></span>
            {#if app.effort === e.value}<span class="trail"><Icon name="check" size={15} /></span>{/if}
          </button>
        {/each}
      </Popover>

      <span class="grow"></span>

      {#if used / nCtx >= 0.2}
        <span class="ctx" data-tip="{fmtTokens(used)} of {fmtTokens(nCtx)} tokens in context">
          <svg viewBox="0 0 20 20" width="20" height="20">
            <circle cx="10" cy="10" r="7.5" class="track" />
            <circle cx="10" cy="10" r="7.5" class="fill" class:hot={ring.current > 0.8} stroke-dasharray="{(ring.current * 47.12).toFixed(2)} 47.12" />
          </svg>
        </span>
      {/if}

      <Popover open={menu === 'model'} onclose={() => { menu = null; modelFilter = ''; }} placement={hero ? 'bottom-end' : 'top-end'} width={360}>
        {#snippet trigger()}
          <button
            class="chip model"
            class:active={menu === 'model'}
            onclick={() => { menu = menu === 'model' ? null : 'model'; if (menu !== 'model') modelFilter = ''; }}
            onmouseenter={() => (hotModel = true)}
            onmouseleave={() => (hotModel = false)}
            data-tip={menu ? '' : activeProvider ? `${activeProvider.name}` : 'Switch provider or model'}
          >
            {#if modelDot}<span class="dot {modelDot}"></span>{/if}
            {#if activeProvider && app.enabledProviders.length > 1}
              <span class="prov-pill">{activeProvider.name}</span>
            {/if}
            <span class="m-label">{info?.name ?? (app.model || 'Choose model')}</span>
            <Icon name="chevron-down" size={13} animate={hotModel} />
          </button>
        {/snippet}
        <div class="menu-title">Provider & model</div>
        {#if showFilter}
          <div class="m-search">
            <Icon name="search" size={13} />
            <input type="text" bind:value={modelFilter} placeholder="Filter models…" aria-label="Filter models" />
          </div>
        {/if}
        <div class="m-scroll">
          {#each filteredGroups as group (group.provider.id)}
            <div class="prov-head">
              <span class="prov-name">{group.provider.name}</span>
              <span class="prov-mode">{group.provider.mode === 'managed' ? 'Local' : group.provider.kind}</span>
              {#if group.provider.mode === 'external'}
                <button
                  class="prov-ref"
                  type="button"
                  disabled={refreshingId === group.provider.id}
                  aria-label="Refresh {group.provider.name} models"
                  onclick={(e) => refreshProvider(e, group.provider.id)}
                >
                  <Icon name={refreshingId === group.provider.id ? 'loader-circle' : 'refresh-cw'} size={12} />
                </button>
              {/if}
            </div>
            {#each group.models as m (`${group.provider.id}:${m.id}`)}
              {@const here = group.provider.mode === 'managed' && app.server.modelId === m.id}
              {@const selected = app.providerId === group.provider.id && app.model === m.id}
              <button class="menu-item model-row" class:active={selected} onclick={() => pickModel(group.provider.id, m.id)}>
                <span class="dot {group.provider.mode === 'external' ? (selected ? 'ready' : '') : here && app.server.state === 'ready' ? 'ready' : here && app.server.state === 'starting' ? 'busy' : ''}"></span>
                <span class="mname">
                  {m.name}
                  {#if m.genTps > 0 || (m.caption && group.provider.mode === 'managed')}
                    <span class="sub">{m.caption}{m.genTps > 0 ? ` · ${Math.round(m.genTps)} tok/s` : ''}</span>
                  {/if}
                </span>
                {#if selected}<span class="trail"><Icon name="check" size={15} /></span>{/if}
              </button>
            {:else}
              <p class="empty-prov">No models loaded yet.</p>
            {/each}
          {:else}
            <p class="empty-menu">No models match or no providers enabled. Configure providers in Settings.</p>
          {/each}
        </div>
        <div class="menu-sep"></div>
        {#if !isExternal && app.catalog.length > 0 && (!serverHere || app.server.state === 'stopped' || app.server.state === 'error')}
          <button class="menu-item" disabled={starting} onclick={() => startModel(app.model)}>
            <Icon name="play" size={15} /> Start {info?.name ?? 'model'} now
            <span class="trail">{app.settings?.autoStartServer ? 'or just send' : ''}</span>
          </button>
        {/if}
        <button class="menu-item" onclick={() => { menu = null; app.openSettings('models'); }}>
          <Icon name="sliders-horizontal" size={15} /> Providers & models
        </button>
        {#if !isExternal}
          <button class="menu-item" onclick={() => { menu = null; app.serverPanelOpen = true; }}>
            <Icon name="terminal" size={15} /> Server and logs
            <span class="trail"><kbd>Ctrl ⇧ L</kbd></span>
          </button>
        {/if}
      </Popover>

      {#if running}
        <button class="send stop" aria-label="Stop" data-tip="Stop (Esc)" onclick={() => app.stop()} in:scale={{ duration: 260, start: 0.6, easing: backOut }}>
          <Icon name="square" size={13} />
        </button>
      {:else}
        <button
          class="send"
          aria-label="Send"
          disabled={!canSend}
          onclick={send}
          onmouseenter={() => (hotSend = true)}
          onmouseleave={() => (hotSend = false)}
          in:scale={{ duration: 260, start: 0.6, easing: backOut }}
        >
          <Icon name="arrow-up" size={18} stroke={2.4} animate={hotSend && canSend} />
        </button>
      {/if}
    </div>
  </div>
</div>

<style>
  .composer-wrap {
    width: 100%;
    max-width: 800px;
    margin: 0 auto;
  }
  .composer {
    position: relative;
    border-radius: 26px;
    padding: 12px 12px 10px;
    background: linear-gradient(180deg, rgba(255, 255, 255, 0.72), rgba(255, 255, 255, 0.5));
    box-shadow: var(--glass-rim), 0 30px 70px -20px rgba(60, 40, 20, 0.28), 0 4px 14px rgba(60, 40, 20, 0.08);
    backdrop-filter: var(--glass-blur);
    transition: box-shadow 0.25s;
  }
  :global([data-theme='dark']) .composer {
    background: linear-gradient(180deg, rgba(40, 41, 46, 0.78), rgba(28, 29, 33, 0.7));
    box-shadow: var(--glass-rim), 0 30px 70px -20px rgba(0, 0, 0, 0.7);
  }
  .composer:focus-within {
    box-shadow: var(--glass-rim), 0 0 0 4px var(--ember-soft), 0 30px 70px -20px rgba(60, 40, 20, 0.3), 0 4px 14px rgba(60, 40, 20, 0.08);
  }
  .hero .composer {
    padding: 16px 14px 12px;
  }
  textarea {
    display: block;
    width: 100%;
    min-height: 28px;
    padding: 4px 8px 6px;
    border: 0;
    resize: none;
    background: transparent;
    font-size: var(--chat-size);
    line-height: 1.55;
    color: var(--ink);
  }
  .hero textarea {
    min-height: 56px;
    font-size: calc(var(--chat-size) + 1px);
  }
  textarea:focus-visible {
    outline: none;
  }
  textarea::placeholder {
    color: var(--ink-4);
  }
  .bar {
    display: flex;
    align-items: center;
    gap: 4px;
    margin-top: 6px;
  }
  .grow {
    flex: 1;
  }
  .chip {
    display: inline-flex;
    flex: none;
    white-space: nowrap;
    align-items: center;
    gap: 6px;
    height: 32px;
    padding: 0 10px;
    border-radius: 11px;
    font-size: 13px;
    font-weight: 600;
    color: var(--ink-3);
    transition: background 0.15s, color 0.15s;
  }
  .chip:hover,
  .chip.active {
    background: var(--hover);
    color: var(--ink);
  }
  .chip.lit {
    color: var(--ember-text);
  }
  .chip.model {
    color: var(--ink-2);
  }
  .count {
    min-width: 18px;
    height: 18px;
    padding: 0 5px;
    border-radius: 9px;
    font-size: 11px;
    line-height: 18px;
    text-align: center;
    color: #fff;
    background: var(--green);
  }
  .send {
    display: grid;
    place-items: center;
    width: 36px;
    height: 36px;
    margin-left: 4px;
    border-radius: 50%;
    color: #fff;
    background: var(--ember);
    box-shadow: 0 6px 16px -6px rgba(255, 90, 31, 0.8), inset 0 1px 0 rgba(255, 255, 255, 0.35);
    transition: transform 0.25s var(--ease-spring), background 0.2s, box-shadow 0.2s, opacity 0.2s;
  }
  .send:hover:not(:disabled) {
    transform: scale(1.06);
  }
  .send:active:not(:disabled) {
    transform: scale(0.94);
  }
  .send:disabled {
    background: var(--track);
    color: var(--ink-4);
    box-shadow: none;
  }
  .send.stop {
    background: var(--ink);
    color: var(--on-ink);
    box-shadow: 0 6px 16px -6px rgba(0, 0, 0, 0.5);
  }
  .ctx {
    display: grid;
    place-items: center;
    width: 30px;
    height: 30px;
  }
  .ctx svg {
    transform: rotate(-90deg);
  }
  .ctx circle {
    fill: none;
    stroke-width: 2.6;
  }
  .ctx .track {
    stroke: var(--track);
  }
  .ctx .fill {
    stroke: var(--ink-3);
    stroke-linecap: round;
  }
  .ctx .fill.hot {
    stroke: var(--ember);
  }
  .files {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
    padding: 2px 4px 10px;
  }
  .file {
    position: relative;
    display: flex;
    align-items: center;
    gap: 9px;
    max-width: 260px;
    height: 48px;
    padding: 6px 30px 6px 6px;
    border-radius: 13px;
    background: var(--glass-flat);
    box-shadow: var(--glass-rim), 0 1px 3px rgba(60, 40, 20, 0.08);
  }
  .file img,
  .ext {
    width: 36px;
    height: 36px;
    flex: none;
    border-radius: 9px;
    object-fit: cover;
  }
  .ext {
    display: grid;
    place-items: center;
    font-size: 10.5px;
    font-weight: 750;
    text-transform: uppercase;
    color: var(--ember-text);
    background: var(--ember-soft);
  }
  .meta {
    display: grid;
    min-width: 0;
  }
  .fname {
    font-size: 12.5px;
    font-weight: 600;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .size {
    font-size: 11.5px;
    color: var(--ink-3);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .x {
    position: absolute;
    top: 6px;
    right: 6px;
    display: grid;
    place-items: center;
    width: 20px;
    height: 20px;
    border-radius: 50%;
    color: var(--ink-3);
    background: var(--hover);
    transition: background 0.15s, color 0.15s;
  }
  .x:hover {
    background: var(--ink);
    color: var(--on-ink);
  }
  .warn {
    display: flex;
    align-items: center;
    gap: 6px;
    margin: -4px 8px 8px;
    font-size: 12px;
    color: var(--amber);
  }
  .server-row {
    cursor: default;
  }
  .srv,
  .mname {
    flex: 1;
    min-width: 0;
  }
  .srv .sub {
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .empty-menu {
    margin: 4px 10px 8px;
    font-size: 12.5px;
    color: var(--ink-3);
    line-height: 1.45;
  }
  .model-row .dot:not(.ready):not(.busy) {
    background: transparent;
  }
  .prov-pill {
    padding: 1px 6px;
    border-radius: 6px;
    font-size: 11px;
    font-weight: 650;
    color: var(--ink-2);
    background: var(--glass-flat);
    box-shadow: inset 0 0 0 1px var(--line);
  }
  .m-label {
    max-width: 190px;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .m-search {
    display: flex;
    align-items: center;
    gap: 6px;
    margin: 2px 6px 6px;
    padding: 5px 9px;
    border-radius: 9px;
    background: var(--glass-flat);
    box-shadow: inset 0 0 0 1px var(--line);
    color: var(--ink-3);
  }
  .m-search input {
    flex: 1;
    min-width: 0;
    border: 0;
    background: transparent;
    font-size: 12.5px;
    color: var(--ink);
  }
  .m-search input:focus {
    outline: none;
  }
  .m-scroll {
    max-height: 310px;
    overflow-y: auto;
  }
  .prov-head {
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 6px 10px 3px;
    font-size: 11px;
    font-weight: 650;
    color: var(--ink-3);
  }
  .prov-name {
    color: var(--ink-2);
  }
  .prov-mode {
    text-transform: uppercase;
    font-size: 10px;
    letter-spacing: 0.03em;
    opacity: 0.75;
  }
  .prov-ref {
    margin-left: auto;
    display: grid;
    place-items: center;
    width: 22px;
    height: 22px;
    border-radius: 6px;
    color: var(--ink-3);
  }
  .prov-ref:hover:not(:disabled) {
    background: var(--hover);
    color: var(--ink);
  }
  .empty-prov {
    margin: 0 10px 6px;
    font-size: 11.5px;
    color: var(--ink-4);
  }
</style>
