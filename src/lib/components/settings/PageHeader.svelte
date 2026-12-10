<script lang="ts">
  import type { Snippet } from 'svelte';

  interface Props {
    title: string;
    description: string;
    /** Buttons under the description. */
    children?: Snippet;
  }
  let { title, description, children }: Props = $props();
</script>

<header class="ph">
  <h1>{title}</h1>
  <p>{description}</p>
  {#if children}<div class="actions">{@render children()}</div>{/if}
</header>

<style>
  .ph {
    margin: 0 2px 22px;
  }
  h1 {
    margin: 0;
    font-size: 25px;
    line-height: 1.2;
    font-weight: 700;
    letter-spacing: -0.022em;
  }
  p {
    margin: 6px 0 0;
    font-size: 14px;
    color: var(--ink-3);
    max-width: 62ch;
  }
  .actions {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
    margin-top: 18px;
  }
</style>
