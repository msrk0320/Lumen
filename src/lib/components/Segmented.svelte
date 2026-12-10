<script lang="ts" generics="T extends string">
  // Recessed glass track with a white thumb that springs under the chosen option.
  interface Props {
    options: { value: T; label: string }[];
    value: T;
    onchange: (v: T) => void;
    size?: 'sm' | 'md';
  }
  let { options, value, onchange, size = 'md' }: Props = $props();
  const idx = $derived(Math.max(0, options.findIndex((o) => o.value === value)));
</script>

<div class="seg {size}" style:--n={options.length} style:--i={idx} role="radiogroup">
  <span class="thumb"></span>
  {#each options as o (o.value)}
    <button role="radio" aria-checked={o.value === value} class:active={o.value === value} onclick={() => onchange(o.value)}>
      {o.label}
    </button>
  {/each}
</div>

<style>
  .seg {
    position: relative;
    display: grid;
    grid-template-columns: repeat(var(--n), 1fr);
    padding: 3px;
    border-radius: 999px;
    background: var(--track);
    box-shadow: inset 0 1px 2px rgba(0, 0, 0, 0.06);
    height: 34px;
  }
  .seg.sm {
    height: 28px;
  }
  .thumb {
    position: absolute;
    top: 3px;
    bottom: 3px;
    left: 3px;
    width: calc((100% - 6px) / var(--n));
    border-radius: 999px;
    background: var(--glass-strong);
    box-shadow: var(--glass-rim), 0 2px 8px rgba(60, 40, 20, 0.14);
    transform: translateX(calc(100% * var(--i)));
    transition: transform 0.45s var(--ease-spring);
  }
  :global([data-theme='dark']) .thumb {
    background: rgba(255, 255, 255, 0.14);
  }
  button {
    position: relative;
    padding: 0 12px;
    border-radius: 999px;
    font-size: 13px;
    font-weight: 600;
    color: var(--ink-3);
    transition: color 0.2s;
    white-space: nowrap;
  }
  .sm button {
    font-size: 12px;
    padding: 0 9px;
  }
  button.active {
    color: var(--ink);
  }
</style>
