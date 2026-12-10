<script lang="ts">
  // Shown when the user clicks Close and closeBehavior === 'ask'.
  // Lets them minimize to the system tray or quit completely (stopping any local model server).
  import { fade, scale } from 'svelte/transition';
  import { cubicOut } from 'svelte/easing';
  import { api, errText } from '$lib/api';
  import { app } from '$lib/state.svelte';
  import Icon from './Icon.svelte';

  let { onclose }: { onclose: () => void } = $props();

  const isLocalServer = $derived(app.settings?.backendMode !== 'external');
  const serverRunning = $derived(
    isLocalServer && (app.server.state === 'ready' || app.server.state === 'starting'),
  );
  const runningModel = $derived(
    app.catalog.find((m) => m.id === app.server.modelId)?.name ?? app.server.alias ?? 'Local model server',
  );

  let stopServer = $state(true);
  let remember = $state(false);
  let busy = $state<'tray' | 'quit' | null>(null);
  let error = $state('');

  $effect(() => {
    stopServer = app.settings?.stopServerOnQuit ?? true;
  });

  function onkeydown(e: KeyboardEvent) {
    if (e.key === 'Escape' && !busy) {
      e.preventDefault();
      e.stopPropagation();
      onclose();
    }
  }

  async function choose(action: 'tray' | 'quit') {
    if (busy) return;
    busy = action;
    error = '';
    try {
      await api.performClose(action, stopServer, remember);
      if (action === 'tray') onclose();
    } catch (err) {
      error = errText(err);
      busy = null;
    }
  }
</script>

<svelte:window {onkeydown} />

<div
  class="backdrop"
  role="presentation"
  transition:fade={{ duration: 150 }}
  onclick={(e) => e.target === e.currentTarget && !busy && onclose()}
>
  <div
    class="dialog glass-strong"
    role="dialog"
    aria-modal="true"
    aria-labelledby="close-title"
    tabindex="-1"
    transition:scale={{ start: 0.96, duration: 180, easing: cubicOut }}
  >
    <div class="head">
      <span class="badge"><Icon name="power" size={18} /></span>
      <div>
        <h2 id="close-title">Close Lumen?</h2>
        <p class="sub">
          {#if serverRunning}
            <strong>{runningModel}</strong> is currently running on your GPU.
          {:else if app.running.size > 0}
            A reply is still streaming right now.
          {:else}
            Keep Lumen ready in your system tray, or quit completely.
          {/if}
        </p>
      </div>
    </div>

    <div class="choices">
      <button class="choice" type="button" disabled={!!busy} onclick={() => choose('tray')}>
        <span class="c-icon tray"><Icon name="minus" size={16} /></span>
        <span class="c-text">
          <span class="c-title">{busy === 'tray' ? 'Minimizing…' : 'Minimize to tray'}</span>
          <span class="c-hint">Hides the window (~8 MB RAM). Keeps {app.settings?.quickEntryShortcut || 'Ctrl+Alt+Space'} ready.</span>
        </span>
      </button>

      <button class="choice quit" type="button" disabled={!!busy} onclick={() => choose('quit')}>
        <span class="c-icon stop"><Icon name={busy === 'quit' ? 'loader-circle' : 'power-off'} size={16} /></span>
        <span class="c-text">
          <span class="c-title">
            {#if busy === 'quit'}
              {stopServer && serverRunning ? 'Stopping model server & quitting…' : 'Quitting…'}
            {:else}
              Quit Lumen
            {/if}
          </span>
          <span class="c-hint">
            {#if isLocalServer}
              Closes Lumen{stopServer ? ' and stops the local model server' : ' (leaves model server running)'}.
            {:else}
              Closes Lumen and disconnects active tools.
            {/if}
          </span>
        </span>
      </button>
    </div>

    <div class="opts">
      {#if isLocalServer}
        <label class="chk">
          <input type="checkbox" bind:checked={stopServer} disabled={!!busy} />
          <span>Stop local model server when quitting (frees GPU VRAM)</span>
        </label>
      {/if}
      <label class="chk">
        <input type="checkbox" bind:checked={remember} disabled={!!busy} />
        <span>Remember my choice (change anytime in Settings → General)</span>
      </label>
    </div>

    {#if error}
      <p class="err">{error}</p>
    {/if}

    <div class="foot">
      <button class="btn btn-ghost sm" type="button" disabled={!!busy} onclick={onclose}>Cancel</button>
    </div>
  </div>
</div>

<style>
  .backdrop {
    position: fixed;
    inset: 0;
    z-index: 90;
    display: grid;
    place-items: center;
    padding: 20px;
    background: rgba(12, 12, 14, 0.42);
    backdrop-filter: blur(6px);
  }
  .dialog {
    width: 100%;
    max-width: 440px;
    padding: 22px 22px 16px;
    border-radius: var(--radius-xl);
    box-shadow: var(--glass-rim), var(--glass-shadow);
  }
  .head {
    display: flex;
    align-items: flex-start;
    gap: 14px;
  }
  .badge {
    flex: none;
    display: grid;
    place-items: center;
    width: 40px;
    height: 40px;
    border-radius: 13px;
    color: var(--ember-text);
    background: var(--ember-soft);
    box-shadow: inset 0 0 0 1px var(--ember-line);
  }
  h2 {
    margin: 0;
    font-size: 17px;
    font-weight: 700;
    letter-spacing: -0.015em;
    color: var(--ink);
  }
  .sub {
    margin: 4px 0 0;
    font-size: 13px;
    line-height: 1.45;
    color: var(--ink-2);
  }
  .choices {
    display: grid;
    gap: 9px;
    margin-top: 18px;
  }
  .choice {
    display: flex;
    align-items: center;
    gap: 13px;
    padding: 12px 14px;
    border-radius: var(--radius-md);
    text-align: left;
    background: var(--glass-flat);
    box-shadow: inset 0 0 0 1px var(--line);
    transition: background 0.18s, box-shadow 0.18s, transform 0.15s var(--ease-out);
  }
  .choice:hover:not(:disabled) {
    background: var(--glass-strong);
    box-shadow: inset 0 0 0 1px var(--line-strong);
    transform: translateY(-1px);
  }
  .choice.quit:hover:not(:disabled) {
    box-shadow: inset 0 0 0 1px rgba(217, 58, 43, 0.45);
  }
  .choice:disabled {
    opacity: 0.65;
  }
  .c-icon {
    flex: none;
    display: grid;
    place-items: center;
    width: 34px;
    height: 34px;
    border-radius: 10px;
  }
  .c-icon.tray {
    color: var(--ember-text);
    background: var(--ember-soft);
  }
  .c-icon.stop {
    color: var(--red);
    background: var(--red-soft);
  }
  .c-text {
    display: flex;
    flex-direction: column;
    gap: 2px;
    min-width: 0;
  }
  .c-title {
    font-size: 13.5px;
    font-weight: 650;
    color: var(--ink);
  }
  .c-hint {
    font-size: 12px;
    line-height: 1.35;
    color: var(--ink-3);
  }
  .opts {
    display: grid;
    gap: 8px;
    margin-top: 16px;
    padding-top: 14px;
    border-top: 1px solid var(--line);
  }
  .chk {
    display: flex;
    align-items: center;
    gap: 9px;
    font-size: 12.5px;
    color: var(--ink-2);
    cursor: pointer;
    user-select: none;
  }
  .chk input {
    accent-color: var(--ember);
    width: 15px;
    height: 15px;
    cursor: pointer;
  }
  .err {
    margin: 10px 0 0;
    font-size: 12.5px;
    color: var(--red);
  }
  .foot {
    display: flex;
    justify-content: flex-end;
    margin-top: 12px;
  }
</style>
