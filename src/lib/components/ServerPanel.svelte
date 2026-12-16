<script lang="ts">
  // Right-side slide-over for the model server: status, model cards, live stats, idle notice, log.
  // Renders nothing (and computes nothing) while app.serverPanelOpen is false.
  import { untrack } from 'svelte';
  import { fade, fly, slide } from 'svelte/transition';
  import { cubicIn, cubicOut } from 'svelte/easing';
  import { Tween } from 'svelte/motion';
  import { app } from '$lib/state.svelte';
  import { api } from '$lib/api';
  import { bytesToGib, vramFraction, vramToneFor } from '$lib/gpu';
  import type { GpuTelemetry } from '$lib/types';
  import Icon from './Icon.svelte';
  import IconButton from './IconButton.svelte';

  const LOG_LINES = 2000;

  // ---------- status ----------

  const s = $derived(app.server);
  const cur = $derived(app.catalog.find((m) => m.id === s.modelId));
  const curName = $derived(cur?.name ?? s.alias ?? 'Model');
  const ctxLabel = $derived(s.nCtx ? `${Math.round(s.nCtx / 1024)}K context` : '');
  const dotClass = $derived(
    s.state === 'ready' ? 'ready' : s.state === 'starting' || s.state === 'stopping' ? 'busy' : s.state === 'error' ? 'error' : '',
  );

  // ---------- actions ----------

  let starting = $state<string | null>(null); // model id whose start call is in flight
  let stopping = $state(false);
  const locked = $derived(starting !== null || stopping || s.state === 'starting' || s.state === 'stopping');

  async function start(id: string) {
    if (locked) return;
    starting = id;
    try {
      await api.serverStart(id);
    } catch (err) {
      app.fail(err);
    } finally {
      starting = null;
    }
  }

  async function stop() {
    if (stopping) return;
    stopping = true;
    try {
      await api.serverStop();
    } catch (err) {
      app.fail(err);
    } finally {
      stopping = false;
    }
  }

  function close() {
    app.serverPanelOpen = false;
  }

  function openIdleSettings() {
    close();
    app.openSettings('models');
  }

  // Esc closes, unless the search palette is on top of the panel (it handles its own Esc).
  $effect(() => {
    if (!app.serverPanelOpen) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape' && !app.searchOpen) close();
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  });

  // ---------- live numbers ----------

  /** A number that eases to each new value; snaps (no count-up from zero) when a value first appears. */
  function live(get: () => number | null, ms = 380) {
    const t = new Tween(0, { duration: ms, easing: cubicOut });
    let had = false;
    $effect(() => {
      const v = get();
      t.set(v ?? 0, { duration: v != null && had ? ms : 0 });
      had = v != null;
    });
    return t;
  }

  const gen = live(() => app.server.stats.gen);
  const prompt = live(() => app.server.stats.prompt);
  // The log reports acceptance as a fraction; tolerate a 0-100 value too.
  const draft = live(() => {
    const d = app.server.stats.draft;
    return d == null ? null : d > 1 ? d / 100 : d;
  });
  const ctx = live(() => app.server.stats.ctxUsed);

  // Last known prompt progress, so the bar keeps its width while it fades out.
  let lastProg = $state(0);
  $effect(() => {
    const p = app.server.stats.promptProgress;
    if (p != null) lastProg = Math.min(1, Math.max(0, p));
  });

  const kTok = (n: number) => (n >= 1024 ? `${(n / 1024).toFixed(n >= 10 * 1024 ? 0 : 1)}K` : `${Math.round(n)}`);
  const ctxFrac = $derived(s.nCtx ? Math.min(1, ctx.current / s.nCtx) : 0);

  // ---------- GPU VRAM & utilization (polled only while this panel is open) ----------

  let gpu = $state<GpuTelemetry | null>(null);
  const vramUsedGb = live(() => (gpu?.vramUsedBytes != null ? bytesToGib(gpu.vramUsedBytes) : null));
  const gpuUtil = live(() => gpu?.utilizationPercent ?? null);
  const vramTotalGb = $derived(gpu ? bytesToGib(gpu.vramTotalBytes) : 0);
  const vramFrac = $derived(
    gpu?.vramUsedBytes != null && vramTotalGb > 0
      ? vramFraction(vramUsedGb.current, vramTotalGb)
      : 0,
  );
  const vramTone = $derived(vramToneFor(vramFrac));

  $effect(() => {
    if (!app.serverPanelOpen) return;
    let active = true;
    let timer: ReturnType<typeof setTimeout> | undefined;

    const pollMs = () =>
      app.server.state === 'ready' || app.server.state === 'starting' ? 1500 : 3000;

    async function refresh() {
      if (!active || document.hidden) return;
      try {
        const next = await api.getGpuTelemetry();
        if (active) gpu = next;
      } catch {
        if (active) gpu = null;
      }
    }

    function schedule() {
      if (!active) return;
      timer = setTimeout(async () => {
        await refresh();
        schedule();
      }, pollMs());
    }

    const onVis = () => {
      if (!document.hidden) void refresh();
    };
    document.addEventListener('visibilitychange', onVis);
    void refresh().then(schedule);

    return () => {
      active = false;
      clearTimeout(timer);
      document.removeEventListener('visibilitychange', onVis);
    };
  });

  // ---------- model cards ----------

  const speed = (n: number) => (n > 0 ? String(Math.round(n)) : '–');
  const vramText = (v: string) => (/vram/i.test(v) ? v : `${v} VRAM`);
  const idleText = $derived(
    s.idleStopIn == null ? '' : s.idleStopIn < 1 ? 'Stops in under a minute (idle)' : `Stops in ${s.idleStopIn} min (idle)`,
  );

  // ---------- log ----------

  /** Last n lines without splitting the whole (up to ~400 KB) string. */
  function tailLines(text: string, n: number): string {
    let i = text.length;
    for (let k = 0; k < n; k++) {
      if (i <= 0) return text;
      i = text.lastIndexOf('\n', i - 1);
      if (i < 0) return text;
    }
    return text.slice(i + 1);
  }

  // "Clear view" hides what is already there without touching app.log. When app.log shrinks
  // (trimmed at the front, or reset by a new server start) the cut point moves with it.
  let clearedAt = $state(0);
  let prevLen = 0;
  $effect(() => {
    const len = app.log.length;
    if (len < prevLen) {
      const shrunk = prevLen - len;
      untrack(() => (clearedAt = Math.max(0, clearedAt - shrunk)));
    }
    prevLen = len;
  });

  const shown = $derived(tailLines(clearedAt > 0 ? app.log.slice(clearedAt) : app.log, LOG_LINES));

  let consoleEl = $state<HTMLPreElement | null>(null);
  let follow = $state(true);

  function onScroll() {
    if (consoleEl) follow = consoleEl.scrollHeight - consoleEl.scrollTop - consoleEl.clientHeight < 32;
  }

  // Follow the tail unless the user scrolled up. Reads `shown` only while the console exists.
  $effect(() => {
    if (!consoleEl) {
      follow = true;
      return;
    }
    void shown;
    if (untrack(() => follow)) consoleEl.scrollTop = consoleEl.scrollHeight;
  });

  function jump() {
    if (!consoleEl) return;
    consoleEl.scrollTop = consoleEl.scrollHeight;
    follow = true;
  }

  let copied = $state(false);
  let copiedTimer: ReturnType<typeof setTimeout> | undefined;
  async function copyLog() {
    try {
      await navigator.clipboard.writeText(app.log);
      copied = true;
      clearTimeout(copiedTimer);
      copiedTimer = setTimeout(() => (copied = false), 1600);
    } catch (err) {
      app.fail(err);
    }
  }

  function clearView() {
    clearedAt = app.log.length;
  }

  // ---------- motion ----------

  // Settles with a small overshoot (about 4%), so the sheet lands like a spring but stays calm.
  const settle = (t: number) => {
    const u = t - 1;
    return u * u * (2 * u + 1) + 1;
  };

  const focusSelf = (el: HTMLElement) => el.focus({ preventScroll: true });
</script>

{#if app.serverPanelOpen}
  <button class="scrim" aria-label="Close model server" tabindex="-1" onclick={close} transition:fade={{ duration: 200 }}></button>

  <div
    class="panel glass-strong"
    role="dialog"
    aria-modal="true"
    aria-label="Model server"
    tabindex="-1"
    in:fly={{ x: 500, opacity: 1, duration: 480, easing: settle }}
    out:fly={{ x: 500, opacity: 1, duration: 260, easing: cubicIn }}
    {@attach focusSelf}
  >
    <header class="head">
      <div class="title-row">
        <h2>Model server</h2>
        <IconButton icon="x" label="Close" tipPos="bottom" onclick={close} />
      </div>
      {#key `${s.state}:${s.modelId}`}
        <div class="status" class:err={s.state === 'error'} in:fly={{ y: 6, duration: 220, easing: cubicOut }}>
          <span class="dot {dotClass}"></span>
          {#if s.state === 'ready'}
            <span>{curName} · ready{ctxLabel ? ` · ${ctxLabel}` : ''}</span>
          {:else if s.state === 'starting'}
            <span class="shimmer">Starting {curName}…</span>
          {:else if s.state === 'stopping'}
            <span class="shimmer">Stopping {curName}…</span>
          {:else if s.state === 'error'}
            <span class="errtext">{s.error || 'The model server stopped with an error.'}</span>
          {:else}
            <span class="muted">Stopped</span>
          {/if}
        </div>
      {/key}
      {#if s.idleStopIn != null}
        <div class="idle" transition:slide={{ duration: 240, easing: cubicOut }}>
          <Icon name="timer" size={14} />
          <span>{idleText}</span>
          <button class="link" onclick={openIdleSettings}>Change</button>
        </div>
      {/if}
    </header>

    <div class="top">
      {#if s.state === 'ready'}
        <section class="stats" aria-label="Live stats" transition:slide={{ duration: 280, easing: cubicOut }}>
          <div class="chip">
            <div class="num tnum">{s.stats.gen == null ? '–' : gen.current.toFixed(1)}</div>
            <div class="cap">tok/s writing</div>
          </div>

          <div class="chip">
            <div class="num tnum">{s.stats.prompt == null ? '–' : Math.round(prompt.current)}</div>
            <div class="cap">
              {#if s.stats.promptProgress != null}
                <span class="reading">reading prompt · {Math.round(lastProg * 100)}%</span>
              {:else}
                tok/s prompt
              {/if}
            </div>
            {#if s.stats.promptProgress != null}
              <div class="meter" transition:fade={{ duration: 150 }}><i style:width="{lastProg * 100}%" class="live"></i></div>
            {/if}
          </div>

          <div class="chip">
            <div class="num tnum">{s.stats.draft == null ? '–' : `${Math.round(draft.current * 100)}%`}</div>
            <div class="cap">MTP drafts accepted</div>
            {#if s.stats.draft != null}
              <div class="meter"><i style:width="{draft.current * 100}%"></i></div>
            {/if}
          </div>

          <div class="chip">
            <div class="num tnum">{s.stats.ctxUsed == null ? '–' : kTok(ctx.current)}</div>
            <div class="cap">context used{s.nCtx ? ` of ${Math.round(s.nCtx / 1024)}K` : ''}</div>
            {#if s.stats.ctxUsed != null && s.nCtx}
              <div class="meter" class:warn={ctxFrac > 0.85}><i style:width="{ctxFrac * 100}%"></i></div>
            {/if}
          </div>
        </section>
      {/if}
      {#if gpu}
        <section class="vram-card" aria-label="GPU memory and utilization" transition:slide={{ duration: 240, easing: cubicOut }}>
          <div class="vram-head">
            <span class="vram-gpu" title={gpu.name}>
              <Icon name="cpu" size={13} />
              <span>{gpu.name}</span>
            </span>
            {#if gpu.utilizationPercent != null}
              <span class="vram-util tnum" class:active={gpu.utilizationPercent >= 15}>
                GPU {Math.round(gpuUtil.current)}%
              </span>
            {:else}
              <span class="vram-tag">VRAM</span>
            {/if}
          </div>

          {#if gpu.vramUsedBytes != null}
            <div class="vram-nums tnum">
              <span class="vram-readout">
                <b>{vramUsedGb.current.toFixed(1)}</b>
                <span class="vram-of">/ {vramTotalGb.toFixed(1)} GB</span>
              </span>
              <span class="vram-pct">{Math.round(vramFrac * 100)}%</span>
            </div>
            <div
              class="vram-track"
              role="meter"
              aria-label="GPU VRAM used"
              aria-valuemin={0}
              aria-valuemax={Number(vramTotalGb.toFixed(1))}
              aria-valuenow={Number(vramUsedGb.current.toFixed(1))}
              aria-valuetext="{vramUsedGb.current.toFixed(1)} of {vramTotalGb.toFixed(1)} GB"
            >
              <i class="vram-fill {vramTone}" style:width="{vramFrac * 100}%"></i>
            </div>
          {:else}
            <div class="vram-nums tnum">
              <span class="vram-readout">
                <b>{vramTotalGb.toFixed(1)} GB</b>
                <span class="vram-of">dedicated VRAM</span>
              </span>
              <span class="vram-tag">DXGI</span>
            </div>
          {/if}
        </section>
      {/if}
      <section class="models" aria-label="Models">
        {#each app.catalog as m (m.id)}
          {@const mine = s.modelId === m.id}
          {@const mode = mine ? s.state : 'stopped'}
          <article class="card" class:running={mode === 'ready'} class:loading={mode === 'starting'} class:failed={mode === 'error'}>
            <div class="row">
              <div class="who">
                <div class="name">
                  <span>{m.name}</span>
                  {#if mode === 'ready'}
                    <span class="badge ok" in:fly={{ x: -6, duration: 220 }}><span class="dot ready"></span>Running</span>
                  {:else if mode === 'starting'}
                    <span class="badge shimmer">Loading…</span>
                  {:else if mode === 'stopping'}
                    <span class="badge shimmer">Stopping…</span>
                  {:else if mode === 'error'}
                    <span class="badge bad"><span class="dot error"></span>Failed</span>
                  {/if}
                </div>
                <div class="cap">{m.caption}</div>
              </div>

              {#if mode === 'ready'}
                <button class="btn btn-glass sm stop" disabled={stopping} onclick={stop}>
                  <Icon name={stopping ? 'loader-circle' : 'square'} size={12} />Stop
                </button>
              {:else if mode === 'starting'}
                <button class="btn btn-ghost sm" disabled={stopping} onclick={stop}>Cancel</button>
              {:else if mode === 'stopping'}
                <button class="btn btn-glass sm" disabled><Icon name="loader-circle" size={13} />Stopping</button>
              {:else}
                <button
                  class="btn btn-ink sm"
                  disabled={locked}
                  data-tip={s.state === 'ready' ? `Stops ${curName} first` : ''}
                  data-tip-pos="left"
                  onclick={() => start(m.id)}
                >
                  <Icon name={starting === m.id ? 'loader-circle' : 'play'} size={13} />{mode === 'error' ? 'Retry' : 'Start'}
                </button>
              {/if}
            </div>

            <div class="spec tnum">
              <span><b>{speed(m.genTps)}</b> tok/s writing</span>
              <span><b>{speed(m.promptTps)}</b> tok/s prompt</span>
              {#if m.vram}<span>{vramText(m.vram)}</span>{/if}
            </div>

            {#if mode === 'starting'}
              <div class="sweep" transition:fade={{ duration: 200 }}></div>
            {/if}
          </article>
        {:else}
          <div class="empty">No models are set up yet. The catalog comes from the launcher scripts next to the app.</div>
        {/each}
      </section>


    </div>

    <section class="log" aria-label="Server log">
      <div class="log-head">
        <span class="log-title">Server log</span>
        <button class="btn btn-ghost sm" disabled={!app.log} data-tip="Copies the whole log" onclick={copyLog}>
          <Icon name={copied ? 'check' : 'copy'} size={14} />{copied ? 'Copied' : 'Copy log'}
        </button>
        <button class="btn btn-ghost sm" disabled={!shown} data-tip="Hides the current output; the log keeps running" data-tip-pos="left" onclick={clearView}>
          Clear view
        </button>
      </div>
      <div class="console-wrap">
        <pre class="console" bind:this={consoleEl} onscroll={onScroll}>{shown}</pre>
        {#if !shown}
          <div class="console-empty">
            {s.state === 'stopped' ? 'No server output yet. Start a model and its log appears here.' : 'Waiting for the server to write its first line…'}
          </div>
        {/if}
        {#if !follow}
          <button class="jump btn btn-ink sm" onclick={jump} transition:fly={{ y: 8, duration: 180, easing: cubicOut }}>
            <Icon name="arrow-down" size={14} />Jump to latest
          </button>
        {/if}
      </div>
    </section>
  </div>
{/if}

<style>
  .scrim {
    position: fixed;
    inset: 0;
    z-index: 60;
    width: 100%;
    height: 100%;
    background: rgba(24, 14, 6, 0.2);
    cursor: default;
  }
  :global([data-theme='dark']) .scrim {
    background: rgba(0, 0, 0, 0.42);
  }

  .panel {
    position: fixed;
    z-index: 61;
    top: 14px;
    right: 14px;
    bottom: 14px;
    width: 460px;
    max-width: calc(100vw - 28px);
    display: flex;
    flex-direction: column;
    border-radius: var(--radius-xl);
    overflow: hidden;
  }
  .panel:focus-visible {
    box-shadow: var(--glass-rim), var(--glass-shadow);
  }

  /* ---------- header ---------- */
  .head {
    flex: none;
    padding: 18px 18px 12px 24px;
  }
  .title-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
  }
  h2 {
    margin: 0;
    font-size: 18px;
    font-weight: 700;
    letter-spacing: -0.02em;
  }
  .status {
    display: flex;
    align-items: flex-start;
    gap: 10px;
    margin-top: 4px;
    padding-right: 8px;
    font-size: 13.5px;
    font-weight: 550;
    color: var(--ink-2);
  }
  .status .dot {
    margin-top: 6px;
  }
  .status .errtext {
    color: var(--red);
    display: -webkit-box;
    -webkit-line-clamp: 3;
    line-clamp: 3;
    -webkit-box-orient: vertical;
    overflow: hidden;
    user-select: text;
    cursor: text;
    overflow-wrap: anywhere;
  }

  /* ---------- top scroll area ---------- */
  .top {
    flex: 0 1 auto;
    min-height: 150px;
    overflow-y: auto;
    padding: 4px 18px 16px;
    display: flex;
    flex-direction: column;
    gap: 10px;
    /* when the window is short and this area scrolls, the content fades out instead of being cut */
    mask-image: linear-gradient(to bottom, #000 calc(100% - 14px), transparent);
  }
  .models {
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .card {
    position: relative;
    padding: 11px 14px 11px 16px;
    border-radius: var(--radius-lg);
    background: var(--glass-flat);
    box-shadow: var(--glass-rim), var(--glass-shadow-sm);
    overflow: hidden;
    transition: box-shadow 0.35s var(--ease-out), background 0.35s;
  }
  .card.running {
    background: color-mix(in srgb, var(--green) 7%, var(--glass-flat));
    box-shadow: inset 0 0 0 1.5px color-mix(in srgb, var(--green) 75%, transparent), var(--glass-shadow-sm);
  }
  .card.loading {
    box-shadow: inset 0 0 0 1.5px var(--ember-line), var(--glass-shadow-sm);
  }
  .card.failed {
    box-shadow: inset 0 0 0 1.5px color-mix(in srgb, var(--red) 55%, transparent), var(--glass-shadow-sm);
  }
  .row {
    display: flex;
    align-items: center;
    gap: 12px;
  }
  .who {
    flex: 1;
    min-width: 0;
  }
  .name {
    display: flex;
    align-items: center;
    gap: 8px;
    font-size: 14.5px;
    font-weight: 650;
    letter-spacing: -0.01em;
  }
  .cap {
    margin-top: 1px;
    font-size: 12.5px;
    color: var(--ink-3);
  }
  .badge {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    height: 20px;
    padding: 0 8px;
    border-radius: 999px;
    font-size: 11.5px;
    font-weight: 650;
    white-space: nowrap;
  }
  .badge.ok {
    background: var(--green-soft);
    color: var(--green);
  }
  .badge.ok .dot {
    box-shadow: none;
    width: 6px;
    height: 6px;
  }
  .badge.bad {
    background: var(--red-soft);
    color: var(--red);
  }
  .badge.bad .dot {
    box-shadow: none;
    width: 6px;
    height: 6px;
  }
  .stop {
    color: var(--ember-text);
  }
  .spec {
    display: flex;
    flex-wrap: wrap;
    gap: 2px 14px;
    margin-top: 9px;
    font-size: 12.5px;
    color: var(--ink-3);
  }
  .spec b {
    font-weight: 650;
    color: var(--ink-2);
  }
  .spec span + span {
    position: relative;
  }
  .spec span + span::before {
    content: '';
    position: absolute;
    left: -8px;
    top: 50%;
    width: 2px;
    height: 2px;
    margin-top: -1px;
    border-radius: 50%;
    background: var(--ink-4);
  }

  /* indeterminate "loading" sweep along the card's bottom edge */
  .sweep {
    position: absolute;
    left: 0;
    right: 0;
    bottom: 0;
    height: 3px;
    overflow: hidden;
    background: var(--ember-soft);
  }
  .sweep::after {
    content: '';
    position: absolute;
    top: 0;
    bottom: 0;
    left: 0;
    width: 38%;
    background: linear-gradient(90deg, transparent, var(--ember), transparent);
    animation: sweep 1.4s var(--ease-in-out) infinite;
  }
  @keyframes sweep {
    from {
      transform: translateX(-100%);
    }
    to {
      transform: translateX(270%);
    }
  }
  .empty {
    padding: 18px 16px;
    border-radius: var(--radius-lg);
    background: var(--glass-flat);
    box-shadow: inset 0 0 0 1px var(--line);
    font-size: 13px;
    color: var(--ink-3);
    text-align: center;
  }

  /* ---------- live stats ---------- */
  .stats {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 8px;
  }
  .chip {
    position: relative;
    padding: 11px 14px 17px;
    border-radius: var(--radius-md);
    background: var(--glass-flat);
    box-shadow: inset 0 0 0 1px var(--line);
    min-width: 0;
  }
  .num {
    font-size: 22px;
    font-weight: 700;
    letter-spacing: -0.02em;
    line-height: 1.2;
    color: var(--ink);
  }
  .chip .cap {
    margin-top: 0;
    font-size: 12px;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .reading {
    color: var(--ember-text);
    font-weight: 600;
  }
  .meter {
    position: absolute;
    left: 14px;
    right: 14px;
    bottom: 8px;
    height: 3px;
    border-radius: 3px;
    background: var(--track);
    overflow: hidden;
  }
  .meter i {
    display: block;
    height: 100%;
    border-radius: 3px;
    background: var(--ink-3);
  }
  .meter i.live {
    background: var(--ember);
    transition: width 0.2s linear;
  }
  .meter.warn i {
    background: var(--amber);
  }

  /* ---------- liquid-glass GPU VRAM meter ---------- */
  .vram-card {
    padding: 11px 14px 12px;
    border-radius: var(--radius-md);
    background: var(--glass);
    box-shadow: var(--glass-rim);
  }
  .vram-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
  }
  .vram-gpu {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    min-width: 0;
    font-size: 12px;
    font-weight: 600;
    color: var(--ink-2);
  }
  .vram-gpu span {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .vram-util,
  .vram-tag {
    flex: none;
    height: 20px;
    padding: 0 8px;
    border-radius: 999px;
    display: inline-flex;
    align-items: center;
    font-size: 11px;
    font-weight: 650;
    background: var(--glass-flat);
    box-shadow: inset 0 0 0 1px var(--line);
    color: var(--ink-3);
  }
  .vram-util.active {
    background: var(--ember-soft);
    box-shadow: inset 0 0 0 1px var(--ember-line);
    color: var(--ember-text);
  }
  .vram-nums {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    gap: 8px;
    margin-top: 6px;
  }
  .vram-readout {
    font-size: 14px;
    color: var(--ink);
  }
  .vram-readout b {
    font-size: 18px;
    font-weight: 700;
    letter-spacing: -0.02em;
  }
  .vram-of {
    margin-left: 3px;
    font-size: 12.5px;
    color: var(--ink-3);
  }
  .vram-pct {
    font-size: 12px;
    font-weight: 650;
    color: var(--ink-2);
  }
  .vram-track {
    margin-top: 8px;
    height: 6px;
    border-radius: 999px;
    background: var(--track);
    box-shadow: inset 0 1px 2px rgba(0, 0, 0, 0.14);
    overflow: hidden;
  }
  .vram-fill {
    display: block;
    height: 100%;
    border-radius: 999px;
    box-shadow: inset 0 1px 0 rgba(255, 255, 255, 0.35);
    transition: width 0.35s var(--ease-out), background 0.3s;
  }
  .vram-fill.ok {
    background: linear-gradient(90deg, color-mix(in srgb, var(--green) 80%, var(--blue)), var(--green));
  }
  .vram-fill.warn {
    background: linear-gradient(90deg, var(--amber), var(--ember));
  }
  .vram-fill.hot {
    background: linear-gradient(90deg, var(--ember), var(--red));
  }
  @media (prefers-reduced-motion: reduce) {
    .vram-fill {
      transition: none;
    }
  }

  /* ---------- idle notice (under the status line) ---------- */
  .idle {
    display: flex;
    align-items: center;
    gap: 7px;
    padding: 5px 0 0 18px;
    font-size: 12.5px;
    color: var(--ink-3);
  }
  .link {
    font-size: 12.5px;
    font-weight: 600;
    color: var(--ember-text);
    border-radius: 6px;
  }
  .link:hover {
    text-decoration: underline;
    text-underline-offset: 3px;
  }

  /* ---------- log ---------- */
  .log {
    flex: 1 1 240px;
    min-height: 190px;
    display: flex;
    flex-direction: column;
    padding: 6px 18px 18px;
  }
  .log-head {
    display: flex;
    align-items: center;
    gap: 2px;
    padding: 0 0 6px 4px;
  }
  .log-title {
    margin-right: auto;
    font-size: 12.5px;
    font-weight: 650;
    color: var(--ink-2);
  }
  .console-wrap {
    position: relative;
    flex: 1;
    min-height: 0;
    display: flex;
  }
  .console {
    flex: 1;
    min-width: 0;
    margin: 0;
    padding: 12px 14px;
    overflow: auto;
    border-radius: var(--radius-md);
    background: var(--console);
    color: var(--console-ink);
    box-shadow: inset 0 0 0 1px rgba(255, 255, 255, 0.05), inset 0 2px 8px rgba(0, 0, 0, 0.3);
    font: 11.5px/1.5 var(--mono);
    white-space: pre-wrap;
    overflow-wrap: anywhere;
    user-select: text;
    cursor: text;
  }
  .console-empty {
    position: absolute;
    inset: 0;
    display: grid;
    place-items: center;
    padding: 24px;
    text-align: center;
    font-size: 12.5px;
    line-height: 1.5;
    color: color-mix(in srgb, var(--console-ink) 50%, transparent);
    pointer-events: none;
  }
  .jump {
    position: absolute;
    left: 50%;
    bottom: 12px;
    translate: -50% 0;
    box-shadow: 0 8px 20px -6px rgba(0, 0, 0, 0.5);
  }
</style>
