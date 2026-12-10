<script lang="ts">
  import { slide } from 'svelte/transition';
  import { cubicOut } from 'svelte/easing';
  import { fmtDuration } from '$lib/time';
  import Icon from '../Icon.svelte';

  interface Props {
    text: string;
    ms: number;
    /** Still receiving reasoning tokens. */
    live: boolean;
  }
  let { text, ms, live }: Props = $props();
  let open = $state(false);
  let hot = $state(false);
  let started = Date.now();
  let now = $state(Date.now());
  /** Measured here when the reply is still running (the stored duration arrives with the finished reply). */
  let frozen = $state(0);
  let box = $state<HTMLDivElement>();

  // Live timer while thinking; the stored duration once done.
  $effect(() => {
    if (!live) return;
    started = Date.now() - ms;
    const t = setInterval(() => (now = Date.now()), 250);
    return () => {
      clearInterval(t);
      frozen = Date.now() - started;
    };
  });

  // Keep the newest reasoning in view while it streams and the block is open.
  $effect(() => {
    text;
    if (live && open && box) box.scrollTop = box.scrollHeight;
  });

  const elapsed = $derived(live ? now - started : ms || frozen);
  const words = $derived(text.trim() ? text.trim().split(/\s+/).length : 0);
  const lastLine = $derived(text.trim().split('\n').filter(Boolean).at(-1)?.slice(-140) ?? '');
</script>

<div class="thinking" class:live>
  <button class="head" onclick={() => (open = !open)} aria-expanded={open} onmouseenter={() => (hot = true)} onmouseleave={() => (hot = false)}>
    <span class="ico" class:pulse={live}><Icon name={live ? 'sparkles' : 'lightbulb'} size={15} animate={live || hot} /></span>
    {#if live}
      <span class="shimmer">Thinking</span>
      <span class="time tnum">{fmtDuration(elapsed)}</span>
    {:else}
      <span class="label">{elapsed ? `Thought for ${fmtDuration(elapsed)}` : 'Thought'}</span>
      <span class="time tnum">{words.toLocaleString()} words</span>
    {/if}
    <span class="chev" class:open><Icon name="chevron-down" size={14} /></span>
  </button>
  {#if open}
    <div class="body" bind:this={box} transition:slide={{ duration: 260, easing: cubicOut }}>{text}</div>
  {:else if live && lastLine}
    <div class="peek"><span>{lastLine}</span></div>
  {/if}
</div>

<style>
  .thinking {
    margin: 2px 0 12px;
  }
  .head {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    height: 32px;
    padding: 0 12px 0 10px;
    border-radius: 999px;
    font-size: 13px;
    font-weight: 600;
    color: var(--ink-2);
    background: var(--glass-flat);
    box-shadow: var(--glass-rim), 0 1px 3px rgba(60, 40, 20, 0.06);
    transition: background 0.15s;
  }
  .head:hover {
    background: var(--glass-strong);
  }
  .ico {
    display: grid;
    color: var(--ember-text);
  }
  .time {
    font-weight: 500;
    color: var(--ink-4);
    font-size: 12px;
  }
  .chev {
    display: grid;
    color: var(--ink-3);
    transition: transform 0.3s var(--ease-out);
  }
  .chev.open {
    transform: rotate(180deg);
  }
  .body {
    margin: 10px 0 2px 14px;
    padding: 2px 0 2px 16px;
    border-left: 2px solid var(--line-strong);
    max-height: 340px;
    overflow-y: auto;
    white-space: pre-wrap;
    font-size: 13.5px;
    line-height: 1.6;
    color: var(--ink-3);
    user-select: text;
  }
  .peek {
    margin: 8px 0 0 14px;
    padding-left: 16px;
    border-left: 2px solid var(--line);
    font-size: 12.5px;
    color: var(--ink-4);
    display: flex;
    justify-content: flex-end;
    overflow: hidden;
    mask-image: linear-gradient(to right, transparent 0, #000 40px);
  }
  .peek span {
    flex: none;
    white-space: nowrap;
  }
</style>
