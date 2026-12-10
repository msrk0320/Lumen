<script lang="ts">
  // "Press keys" field for the global quick-entry shortcut. Records modifiers + one key into the
  // "Ctrl+Alt+Space" format that Tauri's global-shortcut plugin parses, then saves through the app store.
  import Icon from '../Icon.svelte';
  import SavedTick from './SavedTick.svelte';
  import { saveVerified } from './util';

  interface Props {
    value: string;
    fallback: string;
  }
  let { value, fallback }: Props = $props();

  let listening = $state(false);
  let held = $state<string[]>([]);
  let notice = $state('');
  let saving = $state(false);
  let saved = $state(0);

  const MODIFIER_CODES = /^(Control|Shift|Alt|Meta|OS)(Left|Right)$/;
  const NAMED: Record<string, string> = {
    Space: 'Space', Enter: 'Enter', Tab: 'Tab', Backspace: 'Backspace', Delete: 'Delete', Insert: 'Insert',
    Home: 'Home', End: 'End', PageUp: 'PageUp', PageDown: 'PageDown',
    ArrowUp: 'Up', ArrowDown: 'Down', ArrowLeft: 'Left', ArrowRight: 'Right',
    Backquote: '`', Minus: '-', Equal: '=', BracketLeft: '[', BracketRight: ']', Backslash: '\\',
    Semicolon: ';', Quote: "'", Comma: ',', Period: '.', Slash: '/',
  };

  function keyName(code: string): string | null {
    if (/^Key[A-Z]$/.test(code)) return code.slice(3);
    if (/^Digit\d$/.test(code)) return code.slice(5);
    if (/^F([1-9]|1\d|2[0-4])$/.test(code)) return code;
    return NAMED[code] ?? null;
  }

  const modsOf = (e: KeyboardEvent) =>
    [e.ctrlKey && 'Ctrl', e.altKey && 'Alt', e.shiftKey && 'Shift', e.metaKey && 'Super'].filter((m): m is string => !!m);

  const SHOWN: Record<string, string> = { Super: 'Win', Up: '↑', Down: '↓', Left: '←', Right: '→' };
  const pretty = (t: string) => SHOWN[t] ?? t;
  const parts = $derived(value ? value.split('+').filter(Boolean) : []);

  function start() {
    listening = true;
    held = [];
    notice = '';
  }
  function stop() {
    listening = false;
    held = [];
  }

  async function commit(combo: string) {
    stop();
    if (combo === value) return;
    saving = true;
    // On failure the app store has already toasted the error and `value` keeps the old shortcut.
    const ok = await saveVerified({ quickEntryShortcut: combo });
    saving = false;
    if (ok) saved = Date.now();
  }

  function onkeydown(e: KeyboardEvent) {
    if (!listening) {
      if (e.key === 'Enter' || e.key === ' ') {
        e.preventDefault();
        start();
      }
      return;
    }
    // Swallow everything so Ctrl+N and friends do not fire the app's own shortcuts while recording.
    e.preventDefault();
    e.stopPropagation();
    if (e.repeat) return;
    if (e.key === 'Escape') return stop();
    held = modsOf(e);
    if (MODIFIER_CODES.test(e.code)) return;
    const key = keyName(e.code);
    if (!key) {
      notice = "That key can't be used in a global shortcut.";
      return;
    }
    if (!held.length && !/^F\d+$/.test(key)) {
      notice = 'Add Ctrl, Alt, Shift or Win. A plain key would stop working everywhere else.';
      return;
    }
    notice = '';
    void commit([...held, key].join('+'));
  }

  function onkeyup(e: KeyboardEvent) {
    if (!listening) return;
    e.preventDefault();
    held = modsOf(e);
  }
</script>

<div class="wrap">
  <div class="line">
    <div
      class="capture"
      class:listening
      role="button"
      tabindex="0"
      data-shortcut-capture
      aria-label={listening ? 'Recording: press the new shortcut, or Escape to cancel' : `Quick entry shortcut: ${value || 'not set'}. Press Enter to change.`}
      onclick={start}
      onblur={stop}
      {onkeydown}
      {onkeyup}
    >
      {#if listening}
        {#if held.length}
          {#each held as m (m)}<kbd>{pretty(m)}</kbd>{/each}
          <span class="more">+ a key</span>
        {:else}
          <span class="prompt">Press the new shortcut…</span>
        {/if}
      {:else if parts.length}
        {#each parts as p (p)}<kbd>{pretty(p)}</kbd>{/each}
        <span class="edit">Change</span>
      {:else}
        <span class="prompt">Off. Click to set one.</span>
      {/if}
    </div>

    {#if value !== fallback}
      <button class="icon-btn sm" type="button" aria-label="Reset to {fallback}" data-tip="Reset to {fallback}" disabled={saving} onclick={() => commit(fallback)}>
        <Icon name="rotate-ccw" size={15} />
      </button>
    {/if}
    {#if value}
      <button class="icon-btn sm" type="button" aria-label="Turn the shortcut off" data-tip="Turn off" disabled={saving} onclick={() => commit('')}>
        <Icon name="x" size={15} />
      </button>
    {/if}
    <SavedTick stamp={saved} />
  </div>
  <p class="notice" aria-live="polite">{notice}</p>
</div>

<style>
  .wrap {
    display: grid;
    gap: 6px;
  }
  .line {
    display: flex;
    align-items: center;
    gap: 6px;
  }
  .capture {
    display: flex;
    align-items: center;
    gap: 5px;
    min-width: 240px;
    height: 38px;
    padding: 0 14px;
    border-radius: var(--radius-md);
    background: var(--glass-flat);
    box-shadow: inset 0 0 0 1px var(--line), inset 0 1px 2px rgba(60, 40, 20, 0.05);
    cursor: pointer;
    transition: box-shadow 0.2s, background 0.2s;
  }
  .capture:hover {
    background: var(--glass-strong);
  }
  .capture.listening {
    background: var(--glass-strong);
    box-shadow: inset 0 0 0 1.5px var(--ember), 0 0 0 4px var(--ember-soft);
    animation: breathe 1.6s ease-in-out infinite;
  }
  @keyframes breathe {
    50% {
      box-shadow: inset 0 0 0 1.5px var(--ember), 0 0 0 7px var(--ember-soft);
    }
  }
  kbd {
    animation: key-in 0.3s var(--ease-spring) both;
  }
  @keyframes key-in {
    from {
      transform: scale(0.7);
      opacity: 0;
    }
  }
  .prompt,
  .more,
  .edit {
    font-size: 13px;
    color: var(--ink-3);
  }
  .more {
    margin-left: 2px;
  }
  .edit {
    margin-left: auto;
    padding-left: 12px;
    font-weight: 600;
    opacity: 0;
    transition: opacity 0.15s;
  }
  .capture:hover .edit,
  .capture:focus-visible .edit {
    opacity: 1;
  }
  .notice {
    margin: 0;
    min-height: 16px;
    font-size: 12px;
    color: var(--red);
  }
</style>
