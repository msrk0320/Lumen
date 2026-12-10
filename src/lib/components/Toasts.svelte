<script lang="ts">
  import { flip } from 'svelte/animate';
  import { fly, scale } from 'svelte/transition';
  import { backOut } from 'svelte/easing';
  import { app } from '$lib/state.svelte';
  import Icon from './Icon.svelte';
</script>

<div class="toasts" aria-live="polite">
  {#each app.toasts as t (t.id)}
    <div class="toast {t.kind}" animate:flip={{ duration: 260 }} in:fly={{ y: 16, duration: 320, easing: backOut }} out:scale={{ duration: 180, start: 0.94 }}>
      <span class="ico">
        {#if t.kind === 'error'}<Icon name="circle-alert" size={16} animate />{:else if t.kind === 'ok'}<Icon name="circle-check" size={16} animate />{:else}<Icon name="info" size={16} />{/if}
      </span>
      <span class="text">{t.text}</span>
      <button class="x" aria-label="Dismiss" onclick={() => (app.toasts = app.toasts.filter((x) => x.id !== t.id))}>
        <Icon name="x" size={13} />
      </button>
    </div>
  {/each}
</div>

<style>
  .toasts {
    position: fixed;
    z-index: 400;
    left: 50%;
    bottom: 22px;
    translate: -50% 0;
    display: flex;
    flex-direction: column-reverse;
    align-items: center;
    gap: 8px;
    pointer-events: none;
  }
  .toast {
    display: flex;
    align-items: flex-start;
    gap: 10px;
    max-width: min(560px, 80vw);
    padding: 10px 10px 10px 14px;
    border-radius: 16px;
    background: var(--ink);
    color: var(--on-ink);
    font-size: 13px;
    line-height: 1.45;
    box-shadow: 0 18px 40px -12px rgba(0, 0, 0, 0.45);
    pointer-events: auto;
  }
  .ico {
    display: grid;
    margin-top: 1px;
  }
  .error .ico {
    color: #ff8a80;
  }
  .ok .ico {
    color: #6fdc9a;
  }
  .text {
    flex: 1;
    user-select: text;
    overflow-wrap: anywhere;
  }
  .x {
    display: grid;
    place-items: center;
    width: 22px;
    height: 22px;
    border-radius: 7px;
    opacity: 0.6;
  }
  .x:hover {
    opacity: 1;
    background: rgba(255, 255, 255, 0.12);
  }
</style>
