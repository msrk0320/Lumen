<script lang="ts">
  import { slide, scale } from 'svelte/transition';
  import { cubicOut, backOut } from 'svelte/easing';
  import { api } from '$lib/api';
  import { app } from '$lib/state.svelte';
  import { fmtDuration } from '$lib/time';
  import type { ToolStep } from '$lib/types';
  import Icon from '../Icon.svelte';

  interface Props {
    step: ToolStep;
  }
  let { step }: Props = $props();
  let open = $state(false);
  let showAll = $state(false);
  let answering = $state(false);
  let started = $state(0);
  let now = $state(Date.now());

  $effect(() => {
    if (step.status !== 'running') return;
    started = Date.now();
    const t = setInterval(() => (now = Date.now()), 200);
    return () => clearInterval(t);
  });

  const args = $derived.by(() => {
    if (!step.args.trim()) return '{}';
    try {
      return JSON.stringify(JSON.parse(step.args), null, 2);
    } catch {
      return step.args;
    }
  });
  const argSummary = $derived.by(() => {
    try {
      const v = JSON.parse(step.args || '{}');
      const parts = Object.entries(v as Record<string, unknown>)
        .slice(0, 3)
        .map(([k, x]) => `${k}: ${typeof x === 'string' ? x : JSON.stringify(x)}`);
      return parts.join(' · ').slice(0, 120);
    } catch {
      return step.args.slice(0, 120);
    }
  });
  const result = $derived(step.result ?? '');
  const LIMIT = 4000;
  const shown = $derived(showAll || result.length <= LIMIT ? result : result.slice(0, LIMIT));
  const label = $derived(step.tool.replace(/_/g, ' '));

  async function answer(decision: 'once' | 'always' | 'deny') {
    answering = true;
    try {
      await api.answerApproval(step.id, decision);
    } catch (err) {
      app.fail(err);
    } finally {
      answering = false;
    }
  }
</script>

<div class="tool {step.status}" class:open>
  <button class="head" onclick={() => (open = !open)} aria-expanded={open}>
    <span class="state">
      {#key step.status}
        <span class="state-ico" in:scale={{ duration: 320, start: 0.4, easing: backOut }}>
          {#if step.status === 'running' || step.status === 'pending'}
            <Icon name="loader-circle" size={15} />
          {:else if step.status === 'approval'}
            <Icon name="shield-check" size={15} animate />
          {:else if step.status === 'done'}
            <Icon name="check" size={15} animate />
          {:else if step.status === 'denied'}
            <Icon name="x" size={15} />
          {:else}
            <Icon name="circle-alert" size={15} animate />
          {/if}
        </span>
      {/key}
    </span>
    <span class="name">
      <span class="tool-name">{label}</span>
      {#if step.server}<span class="server">{step.server}</span>{/if}
    </span>
    <span class="summary">{argSummary}</span>
    <span class="meta tnum">
      {#if step.status === 'running'}{fmtDuration(now - started)}{:else if step.ms}{fmtDuration(step.ms)}{/if}
    </span>
    <span class="chev" class:open><Icon name="chevron-down" size={14} /></span>
  </button>

  {#if step.status === 'approval'}
    <div class="approve" transition:slide={{ duration: 240, easing: cubicOut }}>
      <p>Run <b>{label}</b>{#if step.server}{' from '}<b>{step.server}</b>{/if}? This tool can change things in your apps or files.</p>
      <div class="btns">
        <button class="btn btn-ink sm" disabled={answering} onclick={() => answer('once')}>Allow once</button>
        <button class="btn btn-glass sm" disabled={answering} onclick={() => answer('always')}>Always allow</button>
        <button class="btn btn-ghost sm deny" disabled={answering} onclick={() => answer('deny')}>Deny</button>
      </div>
    </div>
  {/if}

  {#if open}
    <div class="detail" transition:slide={{ duration: 260, easing: cubicOut }}>
      <div class="sec-title">Input</div>
      <pre>{args}</pre>
      {#if result || step.images.length}
        <div class="sec-title">{step.isError ? 'Error' : 'Result'}</div>
        {#if result}
          <pre class:err={step.isError}>{shown}</pre>
          {#if result.length > LIMIT && !showAll}
            <button class="btn btn-ghost sm more" onclick={() => (showAll = true)}>Show all {result.length.toLocaleString()} characters</button>
          {/if}
        {/if}
        {#if step.images.length}
          <div class="images">
            {#each step.images as img, i (i)}
              <img src="data:{img.mime};base64,{img.data}" alt="Tool result {i + 1}" />
            {/each}
          </div>
        {/if}
      {/if}
    </div>
  {/if}
</div>

<style>
  .tool {
    margin: 6px 0 10px;
    border-radius: 16px;
    background: var(--glass-flat);
    box-shadow: var(--glass-rim), 0 1px 3px rgba(60, 40, 20, 0.05);
    overflow: hidden;
    transition: box-shadow 0.3s;
  }
  .tool.approval {
    box-shadow: inset 0 0 0 1.5px var(--ember-line), 0 8px 24px -10px rgba(255, 90, 31, 0.45);
  }
  .head {
    display: flex;
    align-items: center;
    gap: 10px;
    width: 100%;
    height: 42px;
    padding: 0 12px;
    text-align: left;
  }
  .head:hover {
    background: var(--hover);
  }
  .state {
    display: grid;
    place-items: center;
    width: 24px;
    height: 24px;
    flex: none;
    border-radius: 8px;
    color: var(--ink-3);
    background: var(--hover);
  }
  .state-ico {
    display: grid;
  }
  .done .state {
    color: var(--green);
    background: var(--green-soft);
  }
  .error .state {
    color: var(--red);
    background: var(--red-soft);
  }
  .approval .state,
  .running .state {
    color: var(--ember-text);
    background: var(--ember-soft);
  }
  .name {
    display: flex;
    align-items: baseline;
    gap: 8px;
    flex: none;
    max-width: 50%;
    min-width: 0;
  }
  .tool-name {
    font-size: 13.5px;
    font-weight: 600;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .server {
    font-size: 12px;
    color: var(--ink-3);
    white-space: nowrap;
  }
  .summary {
    flex: 1;
    min-width: 0;
    font-family: var(--mono);
    font-size: 11.5px;
    color: var(--ink-4);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .meta {
    font-size: 12px;
    color: var(--ink-3);
    white-space: nowrap;
  }
  .chev {
    display: grid;
    color: var(--ink-3);
    transition: transform 0.3s var(--ease-out);
  }
  .chev.open {
    transform: rotate(180deg);
  }
  .approve {
    padding: 2px 14px 14px 46px;
  }
  .approve p {
    margin: 0 0 10px;
    font-size: 13px;
    color: var(--ink-2);
  }
  .btns {
    display: flex;
    gap: 8px;
  }
  .deny {
    color: var(--red);
  }
  .detail {
    padding: 4px 14px 14px;
    border-top: 1px solid var(--line);
  }
  .sec-title {
    margin: 10px 0 6px;
    font-size: 11.5px;
    font-weight: 650;
    letter-spacing: 0.02em;
    text-transform: uppercase;
    color: var(--ink-3);
  }
  pre {
    margin: 0;
    max-height: 320px;
    overflow: auto;
    padding: 10px 12px;
    border-radius: 10px;
    background: var(--code-bg);
    box-shadow: inset 0 0 0 1px var(--line);
    font-family: var(--mono);
    font-size: 12px;
    line-height: 1.55;
    white-space: pre-wrap;
    overflow-wrap: anywhere;
    user-select: text;
  }
  pre.err {
    color: var(--red);
  }
  .more {
    margin-top: 6px;
  }
  .images {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
    margin-top: 6px;
  }
  .images img {
    max-width: 100%;
    max-height: 360px;
    border-radius: 10px;
    box-shadow: inset 0 0 0 1px var(--line);
  }
</style>
