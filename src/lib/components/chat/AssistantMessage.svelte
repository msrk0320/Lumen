<script lang="ts">
  import { fade, slide } from 'svelte/transition';
  import { cubicOut } from 'svelte/easing';
  import { app } from '$lib/state.svelte';
  import { findArtifact } from '$lib/markdown';
  import { fmtDuration, fmtTokens } from '$lib/time';
  import type { AssistantMsg, Phase, ToolStep } from '$lib/types';
  import Icon from '../Icon.svelte';
  import IconButton from '../IconButton.svelte';
  import Markdown from './Markdown.svelte';
  import ThinkingBlock from './ThinkingBlock.svelte';
  import ToolCard from './ToolCard.svelte';

  interface Props {
    msg: AssistantMsg;
    /** This reply is being written now. */
    live: boolean;
    isLast: boolean;
    phase?: Phase;
  }
  let { msg, live, isLast, phase }: Props = $props();
  let copied = $state(false);

  const modelName = $derived(app.allModels.find((m) => m.id === msg.model)?.name ?? msg.model);
  const fullText = $derived(msg.steps.filter((s) => s.type === 'text').map((s) => (s as { text: string }).text).join('\n\n'));
  const lastStep = $derived(msg.steps.at(-1));
  const artifact = $derived(live ? null : findArtifact(fullText));
  const stats = $derived(msg.stats);

  // What to show before the first token arrives (or between tool rounds).
  const waiting = $derived.by(() => {
    if (!live) return null;
    if (phase === 'server') {
      const name = app.allModels.find((m) => m.id === msg.model)?.name ?? 'the model';
      return { text: app.server.state === 'stopping' ? 'Switching models…' : `Starting ${name}…`, progress: null as number | null };
    }
    const streaming = lastStep && ((lastStep.type === 'text' && phase === 'writing') || (lastStep.type === 'thinking' && phase === 'thinking') || (lastStep.type === 'tool' && phase === 'tool'));
    if (streaming) return null;
    if (phase === 'reading' || !phase) {
      const p = app.server.stats.promptProgress;
      return { text: p != null ? 'Reading the conversation' : 'Reading…', progress: p };
    }
    return null;
  });

  function copy() {
    navigator.clipboard.writeText(fullText);
    copied = true;
    setTimeout(() => (copied = false), 1400);
  }

  const tip = $derived.by(() => {
    if (!stats) return '';
    const parts = [`Prompt ${fmtTokens(stats.promptTokens)} tok at ${Math.round(stats.promptTps)} tok/s`];
    if (stats.cachedTokens) parts.push(`${fmtTokens(stats.cachedTokens)} reused from cache`);
    if (stats.draftAcceptance != null) parts.push(`MTP drafts ${Math.round(stats.draftAcceptance * 100)}% accepted`);
    return parts.join(' · ');
  });
</script>

<div class="assistant" in:fade={{ duration: 200 }}>
  <div class="who">
    <span class="mark" class:live aria-hidden="true"></span>
    <span class="model">{modelName}</span>
  </div>

  <div class="steps">
    {#each msg.steps as step, i (step.type === 'tool' ? (step as ToolStep).id : `${step.type}-${i}`)}
      {#if step.type === 'thinking'}
        <ThinkingBlock text={step.text} ms={step.ms} live={live && i === msg.steps.length - 1 && phase === 'thinking'} />
      {:else if step.type === 'text'}
        <Markdown text={step.text} streaming={live && i === msg.steps.length - 1 && phase === 'writing'} />
      {:else}
        <ToolCard step={step as ToolStep} />
      {/if}
    {/each}

    {#if waiting}
      <div class="waiting" transition:slide={{ duration: 200, easing: cubicOut }}>
        <span class="orb"></span>
        <span class="shimmer">{waiting.text}</span>
        {#if waiting.progress != null}
          <span class="bar"><span style:width="{Math.round(waiting.progress * 100)}%"></span></span>
          <span class="pct tnum">{Math.round(waiting.progress * 100)}%</span>
        {/if}
      </div>
    {/if}

    {#if msg.stopped}
      <div class="note"><Icon name="square" size={11} /> Stopped</div>
    {/if}
    {#if msg.error}
      <div class="error"><Icon name="circle-alert" size={15} /> <span>{msg.error}</span></div>
    {/if}
  </div>

  {#if !live && (fullText || msg.error || msg.stopped)}
    <div class="actions" class:always={isLast}>
      <IconButton icon={copied ? 'check' : 'copy'} label={copied ? 'Copied' : 'Copy'} size="sm" onclick={copy} />
      {#if isLast}
        <IconButton icon="refresh-cw" label="Retry" size="sm" onclick={() => app.regenerate()} />
      {/if}
      {#if artifact}
        <button class="btn btn-ghost sm open-art" onclick={() => (app.artifact = artifact)}>
          <Icon name="eye" size={14} /> Open preview
        </button>
      {/if}
      {#if stats && stats.genTokens}
        <span class="stats tnum" data-tip={tip}>
          {stats.genTps.toFixed(1)} tok/s · {fmtTokens(stats.genTokens)} tokens · {fmtDuration(stats.ms)}
        </span>
      {/if}
    </div>
  {/if}
</div>

<style>
  .assistant {
    margin: 14px 0 8px;
  }
  .who {
    display: flex;
    align-items: center;
    gap: 8px;
    margin-bottom: 8px;
  }
  .mark {
    width: 16px;
    height: 16px;
    border-radius: 5px;
    background: radial-gradient(circle at 30% 28%, #fff 0 12%, transparent 13%), conic-gradient(from 210deg, #ff5a1f, #ffb48f, #b9dfec, #ff5a1f);
    box-shadow: 0 2px 6px rgba(255, 90, 31, 0.3);
  }
  .mark.live {
    animation: turn 2.4s linear infinite;
  }
  @keyframes turn {
    to {
      filter: hue-rotate(360deg);
    }
  }
  .model {
    font-size: 12.5px;
    font-weight: 650;
    color: var(--ink-3);
  }
  .waiting {
    display: flex;
    align-items: center;
    gap: 10px;
    height: 32px;
    font-size: 13.5px;
    font-weight: 550;
  }
  .orb {
    width: 10px;
    height: 10px;
    border-radius: 50%;
    background: var(--ember);
    box-shadow: 0 0 0 4px var(--ember-soft);
    animation: pulse 1.3s ease-in-out infinite;
  }
  .bar {
    width: 140px;
    height: 4px;
    border-radius: 4px;
    background: var(--track);
    overflow: hidden;
  }
  .bar span {
    display: block;
    height: 100%;
    background: var(--ember);
    border-radius: 4px;
    transition: width 0.4s var(--ease-out);
  }
  .pct {
    font-size: 12px;
    color: var(--ink-3);
  }
  .note {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    margin-top: 4px;
    font-size: 12.5px;
    color: var(--ink-3);
  }
  .error {
    display: flex;
    align-items: flex-start;
    gap: 8px;
    margin-top: 8px;
    padding: 10px 14px;
    border-radius: 14px;
    background: var(--red-soft);
    color: var(--red);
    font-size: 13.5px;
    line-height: 1.5;
    user-select: text;
  }
  .error :global(.icon) {
    margin-top: 2px;
  }
  .actions {
    display: flex;
    align-items: center;
    gap: 2px;
    margin-top: 6px;
    opacity: 0;
    transition: opacity 0.15s;
  }
  .assistant:hover .actions,
  .actions.always {
    opacity: 1;
  }
  .open-art {
    color: var(--ember-text);
    margin-left: 4px;
  }
  .stats {
    margin-left: 8px;
    font-size: 12px;
    color: var(--ink-4);
    cursor: default;
  }
  .stats:hover {
    color: var(--ink-3);
  }
</style>
