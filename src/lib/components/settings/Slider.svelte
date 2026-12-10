<script lang="ts">
  // Range input styled as an ember-filled glass track with a white thumb. `oninput` fires while
  // dragging (live preview); `onchange` fires on release or after a key step (save here).
  interface Props {
    value: number;
    min: number;
    max: number;
    step?: number;
    label: string;
    oninput?: (v: number) => void;
    onchange?: (v: number) => void;
  }
  let { value, min, max, step = 1, label, oninput, onchange }: Props = $props();
  // The thumb travels (track - thumb), so the fill is measured along that same span.
  const fill = $derived(`calc(10px + (100% - 20px) * ${(value - min) / (max - min)})`);
</script>

<input
  class="slider"
  type="range"
  {min}
  {max}
  {step}
  {value}
  aria-label={label}
  style:--fill={fill}
  oninput={(e) => oninput?.(e.currentTarget.valueAsNumber)}
  onchange={(e) => onchange?.(e.currentTarget.valueAsNumber)}
/>

<style>
  .slider {
    -webkit-appearance: none;
    appearance: none;
    width: 100%;
    height: 24px;
    margin: 0;
    background: transparent;
    cursor: pointer;
  }
  .slider:focus-visible {
    box-shadow: none;
  }
  .slider::-webkit-slider-runnable-track {
    height: 6px;
    border-radius: 999px;
    background: linear-gradient(90deg, var(--ember) var(--fill), var(--track) var(--fill));
    box-shadow: inset 0 1px 2px rgba(0, 0, 0, 0.08);
  }
  .slider::-webkit-slider-thumb {
    -webkit-appearance: none;
    width: 20px;
    height: 20px;
    margin-top: -7px;
    border-radius: 50%;
    border: 0;
    background: #fff;
    box-shadow: 0 2px 6px rgba(0, 0, 0, 0.22), 0 0 0 0.5px rgba(0, 0, 0, 0.06);
    transition: transform 0.35s var(--ease-spring), box-shadow 0.2s;
  }
  .slider:hover::-webkit-slider-thumb {
    transform: scale(1.08);
  }
  .slider:active::-webkit-slider-thumb {
    transform: scale(1.22);
  }
  .slider:focus-visible::-webkit-slider-thumb {
    box-shadow: 0 2px 6px rgba(0, 0, 0, 0.22), 0 0 0 4px var(--ember-line);
  }
</style>
