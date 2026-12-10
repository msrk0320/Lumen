<script lang="ts">
  // A glass popover anchored to its trigger. The panel is moved to <body> and placed with fixed
  // coordinates, so scroll areas and glass (backdrop-filter) ancestors can't clip it. Closes on
  // outside click, Esc, scrolling elsewhere or resizing. Real refraction (liquid glass) while open.
  import type { Snippet } from 'svelte';
  import { scale } from 'svelte/transition';
  import { cubicOut } from 'svelte/easing';
  import { liquid } from '$lib/glass';

  interface Props {
    open: boolean;
    onclose: () => void;
    /** Where the panel sits relative to the trigger. */
    placement?: 'top-start' | 'top-end' | 'bottom-start' | 'bottom-end' | 'right-end';
    width?: number;
    trigger: Snippet;
    children: Snippet;
  }
  let { open, onclose, placement = 'top-start', width = 260, trigger, children }: Props = $props();
  let root: HTMLDivElement;
  let panel = $state<HTMLDivElement>();
  let pos = $state({ left: 0, top: null as number | null, bottom: null as number | null, maxH: 560 });

  const GAP = 8;
  const EDGE = 8;

  function place() {
    const r = root.getBoundingClientRect();
    const vw = window.innerWidth;
    const vh = window.innerHeight;
    let left = placement.endsWith('end') && placement !== 'right-end' ? r.right - width : placement === 'right-end' ? r.right + GAP : r.left;
    left = Math.max(EDGE, Math.min(left, vw - width - EDGE));
    if (placement.startsWith('bottom')) {
      pos = { left, top: r.bottom + GAP, bottom: null, maxH: Math.min(560, vh - r.bottom - GAP - EDGE) };
    } else if (placement === 'right-end') {
      pos = { left, top: null, bottom: vh - r.bottom, maxH: Math.min(560, r.bottom - EDGE) };
    } else {
      pos = { left, top: null, bottom: vh - r.top + GAP, maxH: Math.min(560, r.top - GAP - EDGE) };
    }
  }

  $effect.pre(() => {
    if (open) place();
  });

  $effect(() => {
    if (!open) return;
    const inside = (t: EventTarget | null) => t instanceof Node && (root.contains(t) || !!panel?.contains(t));
    const onDown = (e: PointerEvent) => {
      if (!inside(e.target)) onclose();
    };
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        e.stopPropagation();
        onclose();
      }
    };
    // Close only when the scrolling area carries the trigger away (not on chat autoscroll).
    const onScroll = (e: Event) => {
      const t = e.target;
      if (t === document || (t instanceof Node && !inside(t) && t.contains(root))) onclose();
    };
    window.addEventListener('pointerdown', onDown, true);
    window.addEventListener('keydown', onKey, true);
    window.addEventListener('scroll', onScroll, true);
    window.addEventListener('resize', onclose);
    return () => {
      window.removeEventListener('pointerdown', onDown, true);
      window.removeEventListener('keydown', onKey, true);
      window.removeEventListener('scroll', onScroll, true);
      window.removeEventListener('resize', onclose);
    };
  });

  function portal(el: HTMLElement) {
    document.body.appendChild(el);
    return () => el.remove();
  }

  const origin = $derived(
    { 'top-start': 'bottom left', 'top-end': 'bottom right', 'bottom-start': 'top left', 'bottom-end': 'top right', 'right-end': 'bottom left' }[placement],
  );
</script>

<div class="wrap" bind:this={root}>
  {@render trigger()}
  {#if open}
    <div
      bind:this={panel}
      class="popover floating"
      role="menu"
      tabindex="-1"
      style:width="{width}px"
      style:left="{pos.left}px"
      style:top={pos.top == null ? null : `${pos.top}px`}
      style:bottom={pos.bottom == null ? null : `${pos.bottom}px`}
      style:max-height="{Math.max(160, pos.maxH)}px"
      style:transform-origin={origin}
      transition:scale={{ duration: 220, start: 0.92, easing: cubicOut }}
      {@attach portal}
      {@attach liquid({ bezelWidth: 14, refractiveIndex: 1.45 })}
    >
      {@render children()}
    </div>
  {/if}
</div>

<style>
  .wrap {
    position: relative;
    display: inline-flex;
  }
  .floating {
    position: fixed;
    z-index: 300;
    overflow-y: auto;
  }
</style>
