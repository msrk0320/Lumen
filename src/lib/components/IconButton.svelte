<script lang="ts">
  import type { Snippet } from 'svelte';
  import Icon from './Icon.svelte';

  interface Props {
    icon: string;
    /** Tooltip and accessible name. */
    label: string;
    onclick?: (e: MouseEvent) => void;
    size?: 'sm' | 'md';
    iconSize?: number;
    on?: boolean;
    disabled?: boolean;
    tipPos?: 'top' | 'bottom' | 'right' | 'left';
    class?: string;
    children?: Snippet;
  }
  let { icon, label, onclick, size = 'md', iconSize, on = false, disabled = false, tipPos = 'top', class: cls = '', children }: Props = $props();
  let hot = $state(false);
</script>

<button
  class="icon-btn {size === 'sm' ? 'sm' : ''} {cls}"
  class:on
  aria-label={label}
  data-tip={label}
  data-tip-pos={tipPos}
  {disabled}
  {onclick}
  onmouseenter={() => (hot = true)}
  onmouseleave={() => (hot = false)}
>
  <Icon name={icon} size={iconSize ?? (size === 'sm' ? 16 : 18)} animate={hot && !disabled} />
  {@render children?.()}
</button>
