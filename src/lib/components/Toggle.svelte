<script lang="ts">
  interface Props {
    checked: boolean;
    onchange?: (checked: boolean) => void;
    disabled?: boolean;
    label?: string;
    size?: 'sm' | 'md';
  }
  let { checked, onchange, disabled = false, label = '', size = 'md' }: Props = $props();
</script>

<button
  class="toggle {size}"
  class:on={checked}
  role="switch"
  aria-checked={checked}
  aria-label={label}
  {disabled}
  onclick={(e) => {
    e.stopPropagation();
    onchange?.(!checked);
  }}
>
  <span class="knob"></span>
</button>

<style>
  .toggle {
    position: relative;
    flex: none;
    width: 42px;
    height: 25px;
    border-radius: 999px;
    background: var(--track);
    box-shadow: inset 0 1px 2px rgba(0, 0, 0, 0.08);
    transition: background 0.3s var(--ease-out);
  }
  .toggle.sm {
    width: 34px;
    height: 20px;
  }
  .toggle.on {
    background: var(--green);
  }
  .toggle:disabled {
    opacity: 0.45;
  }
  .knob {
    position: absolute;
    top: 2.5px;
    left: 2.5px;
    width: 20px;
    height: 20px;
    border-radius: 50%;
    background: #fff;
    box-shadow: 0 2px 6px rgba(0, 0, 0, 0.18), 0 0 0 0.5px rgba(0, 0, 0, 0.04);
    transition: transform 0.42s var(--ease-spring), width 0.2s var(--ease-out);
  }
  .sm .knob {
    top: 2px;
    left: 2px;
    width: 16px;
    height: 16px;
  }
  .toggle:active:not(:disabled) .knob {
    width: 24px;
  }
  .sm:active:not(:disabled) .knob {
    width: 19px;
  }
  .on .knob {
    transform: translateX(17px);
  }
  .sm.on .knob {
    transform: translateX(14px);
  }
  .on:active:not(:disabled) .knob {
    transform: translateX(13px);
  }
  .sm.on:active:not(:disabled) .knob {
    transform: translateX(11px);
  }
</style>
