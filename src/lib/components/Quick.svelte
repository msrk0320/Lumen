<script lang="ts">
  // The quick-entry bar (global shortcut). Its own transparent window: type, Enter sends the
  // message to a new chat in the main window, Esc or clicking away hides it.
  import { listen } from '@tauri-apps/api/event';
  import { tick } from 'svelte';
  import { api, errText } from '$lib/api';

  let text = $state('');
  let input = $state<HTMLTextAreaElement>();
  let error = $state('');
  let shownAt = $state(0);

  $effect(() => {
    document.documentElement.classList.add('quick-window');
    // Follow the main window's theme choice (stored by the main window).
    document.documentElement.dataset.theme = localStorage.getItem('lumen-theme') ?? 'light';
    const un = listen('quick-shown', () => {
      document.documentElement.dataset.theme = localStorage.getItem('lumen-theme') ?? 'light';
      error = '';
      shownAt++;
      // The bar is re-created to replay its entrance; focus the new text box once it exists.
      tick().then(() => {
        input?.focus();
        input?.select();
      });
    });
    tick().then(() => input?.focus());
    return () => {
      un.then((f) => f());
    };
  });

  $effect(() => {
    text;
    if (!input) return;
    input.style.height = 'auto';
    input.style.height = `${Math.min(input.scrollHeight, 150)}px`;
  });

  async function submit() {
    const t = text.trim();
    if (!t) return;
    try {
      await api.submitQuick(t);
      text = '';
    } catch (err) {
      error = errText(err);
    }
  }

  function onkeydown(e: KeyboardEvent) {
    if (e.key === 'Enter' && !e.shiftKey) {
      e.preventDefault();
      submit();
    } else if (e.key === 'Escape') {
      e.preventDefault();
      api.hideQuick();
    }
  }
</script>

<div class="stage">
  {#key shownAt}
    <div class="bar">
      <span class="mark" aria-hidden="true"></span>
      <textarea bind:this={input} bind:value={text} rows="1" placeholder="Ask Lumen anything…" {onkeydown} spellcheck="true"></textarea>
      <button class="send" aria-label="Send" disabled={!text.trim()} onclick={submit}>
        <svg width="17" height="17" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.4" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
          <path d="m5 12 7-7 7 7" />
          <path d="M12 19V5" />
        </svg>
      </button>
    </div>
  {/key}
  {#if error}<p class="err">{error}</p>{:else}<p class="hint"><kbd>Enter</kbd> new chat · <kbd>Shift Enter</kbd> new line · <kbd>Esc</kbd> close</p>{/if}
</div>

<style>
  :global(html.quick-window),
  :global(html.quick-window body) {
    background: transparent !important;
    overflow: hidden;
  }
  .stage {
    height: 100vh;
    display: flex;
    flex-direction: column;
    align-items: stretch;
    justify-content: flex-start;
    padding: 24px 28px;
  }
  .bar {
    display: flex;
    align-items: flex-end;
    gap: 12px;
    padding: 14px 14px 14px 18px;
    border-radius: 28px;
    background: linear-gradient(180deg, rgba(255, 255, 255, 0.82), rgba(255, 255, 255, 0.66));
    box-shadow: var(--glass-rim), 0 24px 60px -16px rgba(40, 25, 10, 0.45), 0 4px 14px rgba(40, 25, 10, 0.12);
    animation: pop 0.32s var(--ease-spring) both;
  }
  :global([data-theme='dark']) .bar {
    background: linear-gradient(180deg, rgba(44, 45, 50, 0.9), rgba(30, 31, 35, 0.86));
  }
  @keyframes pop {
    from {
      opacity: 0;
      transform: translateY(-8px) scale(0.97);
    }
  }
  .mark {
    flex: none;
    width: 26px;
    height: 26px;
    margin-bottom: 4px;
    border-radius: 9px;
    background: radial-gradient(circle at 30% 28%, #fff 0 12%, transparent 13%), conic-gradient(from 210deg, #ff5a1f, #ffb48f, #b9dfec, #ff5a1f);
    box-shadow: 0 4px 12px -3px rgba(255, 90, 31, 0.6);
  }
  textarea {
    flex: 1;
    min-height: 34px;
    padding: 5px 0;
    border: 0;
    resize: none;
    background: transparent;
    font-size: 17px;
    line-height: 1.45;
    color: var(--ink);
  }
  textarea:focus-visible {
    outline: none;
  }
  textarea::placeholder {
    color: var(--ink-4);
  }
  .send {
    flex: none;
    display: grid;
    place-items: center;
    width: 34px;
    height: 34px;
    border-radius: 50%;
    color: #fff;
    background: var(--ember);
    transition: transform 0.2s var(--ease-spring), background 0.2s;
  }
  .send:disabled {
    background: var(--track);
    color: var(--ink-4);
  }
  .send:hover:not(:disabled) {
    transform: scale(1.06);
  }
  .hint,
  .err {
    align-self: center;
    margin: 10px 0 0;
    padding: 5px 12px;
    border-radius: 999px;
    font-size: 12px;
    color: rgba(255, 255, 255, 0.92);
    /* readable on any wallpaper */
    background: rgba(24, 22, 20, 0.62);
    box-shadow: 0 4px 14px rgba(0, 0, 0, 0.18);
  }
  .err {
    color: #ffd2c4;
  }
  .hint kbd {
    background: rgba(255, 255, 255, 0.16);
    color: #fff;
    box-shadow: none;
  }
</style>
