<script lang="ts">
  // One setting: title and hint on the left, the control on the right (or underneath with `stack`).
  import type { Snippet } from 'svelte';

  interface Props {
    title: string;
    hint?: string;
    /** Control goes under the text, full width. */
    stack?: boolean;
    /** id of the input the title labels; without it the control is a labelled group. */
    labelFor?: string;
    /** Small content beside the title (a Saved tick, a value). */
    aside?: Snippet;
    /** Full-width content under the row. */
    below?: Snippet;
    children: Snippet;
  }
  let { title, hint, stack = false, labelFor, aside, below, children }: Props = $props();
  const uid = $props.id();
</script>

<div class="srow">
  <div class="main" class:stack>
    <div class="text">
      <div class="title">
        {#if labelFor}
          <label id="{uid}-t" for={labelFor}>{title}</label>
        {:else}
          <span id="{uid}-t">{title}</span>
        {/if}
        {@render aside?.()}
      </div>
      {#if hint}<p class="hint">{hint}</p>{/if}
    </div>
    <div class="control" role={labelFor ? undefined : 'group'} aria-labelledby={labelFor ? undefined : `${uid}-t`}>
      {@render children()}
    </div>
  </div>
  {@render below?.()}
</div>

<style>
  :global(.srow + .srow) {
    border-top: 1px solid var(--line);
  }
  .srow {
    padding: 15px 0;
  }
  .main {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 28px;
  }
  .main.stack {
    flex-direction: column;
    align-items: stretch;
    gap: 12px;
  }
  .text {
    flex: 1;
    min-width: 0;
  }
  .title {
    display: flex;
    align-items: center;
    gap: 10px;
    min-height: 20px;
    font-size: 14px;
    font-weight: 600;
    color: var(--ink);
  }
  .title label {
    cursor: inherit;
  }
  .text .hint {
    margin: 3px 0 0;
    max-width: 58ch;
  }
  .control {
    flex: none;
    display: flex;
    align-items: center;
    gap: 12px;
  }
  .stack .control {
    flex: 1;
    flex-direction: column;
    align-items: stretch;
    gap: 10px;
  }
</style>
