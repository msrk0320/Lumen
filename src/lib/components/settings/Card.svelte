<script lang="ts">
  import type { Snippet } from 'svelte';

  interface Props {
    title?: string;
    hint?: string;
    children: Snippet;
  }
  let { title, hint, children }: Props = $props();
</script>

<section class="card glass-flat">
  {#if title}
    <header>
      <h2>{title}</h2>
      {#if hint}<p>{hint}</p>{/if}
    </header>
  {/if}
  {@render children()}
</section>

<style>
  .card {
    padding: 4px 22px;
    border-radius: var(--radius-lg);
  }
  header {
    padding: 16px 0 2px;
  }
  h2 {
    margin: 0;
    font-size: 12px;
    font-weight: 650;
    letter-spacing: 0.04em;
    text-transform: uppercase;
    color: var(--ink-3);
  }
  p {
    margin: 4px 0 0;
    font-size: 12.5px;
    line-height: 1.45;
    color: var(--ink-3);
  }
</style>
