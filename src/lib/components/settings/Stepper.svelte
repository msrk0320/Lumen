<script lang="ts">
  // Whole-number input with minus / plus buttons. Commits on a button, Enter or blur; clamps to min..max.
  import Icon from '../Icon.svelte';

  interface Props {
    value: number;
    min: number;
    max: number;
    label: string;
    onchange: (v: number) => void;
  }
  let { value, min, max, label, onchange }: Props = $props();

  let text = $derived(String(value));

  function commit(raw: number) {
    if (!Number.isFinite(raw)) {
      text = String(value);
      return;
    }
    const v = Math.min(max, Math.max(min, Math.round(raw)));
    text = String(v);
    if (v !== value) onchange(v);
  }

  function onkeydown(e: KeyboardEvent) {
    if (e.key === 'ArrowUp' || e.key === 'ArrowDown') {
      e.preventDefault();
      commit(value + (e.key === 'ArrowUp' ? 1 : -1) * (e.shiftKey ? 10 : 1));
    } else if (e.key === 'Enter') {
      commit(Number(text));
    }
  }
</script>

<div class="stepper" role="group" aria-label={label}>
  <button type="button" aria-label="Fewer" disabled={value <= min} onclick={() => commit(value - 1)}>
    <Icon name="minus" size={14} />
  </button>
  <input
    class="tnum"
    type="text"
    inputmode="numeric"
    aria-label={label}
    value={text}
    oninput={(e) => (text = e.currentTarget.value)}
    onblur={() => commit(Number(text))}
    {onkeydown}
  />
  <button type="button" aria-label="More" disabled={value >= max} onclick={() => commit(value + 1)}>
    <Icon name="plus" size={14} />
  </button>
</div>

<style>
  .stepper {
    display: inline-flex;
    align-items: center;
    height: 34px;
    padding: 3px;
    border-radius: 999px;
    background: var(--track);
    box-shadow: inset 0 1px 2px rgba(0, 0, 0, 0.06);
  }
  button {
    display: grid;
    place-items: center;
    width: 28px;
    height: 28px;
    border-radius: 50%;
    color: var(--ink-2);
    transition: background 0.15s, transform 0.18s var(--ease-out), opacity 0.15s;
  }
  button:hover:not(:disabled) {
    background: var(--glass-strong);
    box-shadow: var(--glass-rim), 0 1px 4px rgba(60, 40, 20, 0.12);
  }
  button:active:not(:disabled) {
    transform: scale(0.9);
  }
  button:disabled {
    opacity: 0.35;
  }
  input {
    width: 44px;
    height: 28px;
    border: 0;
    background: transparent;
    text-align: center;
    font-size: 14px;
    font-weight: 650;
    color: var(--ink);
  }
  input:focus-visible {
    box-shadow: none;
    border-radius: 999px;
    background: var(--glass-strong);
  }
</style>
