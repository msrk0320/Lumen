<script lang="ts">
  // "Saved" with a drawn tick. Pass a new `stamp` (e.g. Date.now()) each time something was saved.
  import { fade } from 'svelte/transition';
  import { ms } from './util';

  let { stamp }: { stamp: number } = $props();
  let visible = $state(false);

  $effect(() => {
    if (!stamp) return;
    visible = true;
    const t = setTimeout(() => (visible = false), 1900);
    return () => clearTimeout(t);
  });
</script>

<span class="slot" aria-live="polite">
  {#if visible}
    {#key stamp}
      <span class="saved" transition:fade={{ duration: ms(180) }}>
        <svg viewBox="0 0 24 24" width="14" height="14" fill="none" stroke="currentColor" stroke-width="2.6" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
          <path class="tick" d="M5 12.5l4.5 4.5L19 7.5" />
        </svg>
        Saved
      </span>
    {/key}
  {/if}
</span>

<style>
  .slot {
    display: inline-flex;
    min-width: 62px;
  }
  .saved {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    font-size: 12px;
    font-weight: 600;
    color: var(--green);
    animation: pop 0.45s var(--ease-spring) both;
  }
  .tick {
    stroke-dasharray: 22;
    stroke-dashoffset: 22;
    animation: draw 0.42s var(--ease-out) 0.06s forwards;
  }
  @keyframes draw {
    to {
      stroke-dashoffset: 0;
    }
  }
  @keyframes pop {
    from {
      opacity: 0;
      transform: translateY(3px) scale(0.92);
    }
  }
</style>
