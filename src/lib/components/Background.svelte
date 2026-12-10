<script lang="ts">
  // The light ground with three drifting blobs (the liquid-glass look). Transform-only animation on
  // pre-blurred gradients; paused while a reply streams, when the window is hidden or unfocused,
  // and when the user turns it off, so it never competes with the model for the GPU.
  import { app } from '$lib/state.svelte';

  let visible = $state(true);
  let focused = $state(true);

  $effect(() => {
    const vis = () => (visible = !document.hidden);
    const foc = () => (focused = document.hasFocus());
    document.addEventListener('visibilitychange', vis);
    window.addEventListener('focus', foc);
    window.addEventListener('blur', foc);
    return () => {
      document.removeEventListener('visibilitychange', vis);
      window.removeEventListener('focus', foc);
      window.removeEventListener('blur', foc);
    };
  });

  const moving = $derived((app.settings?.animatedBackground ?? true) && visible && focused && app.running.size === 0);
</script>

<div class="ground" class:paused={!moving} aria-hidden="true">
  <div class="blob a"></div>
  <div class="blob b"></div>
  <div class="blob c"></div>
</div>

<style>
  .ground {
    position: fixed;
    inset: 0;
    z-index: 0;
    overflow: hidden;
    background: var(--ground);
    pointer-events: none;
    contain: strict;
  }
  .blob {
    position: absolute;
    border-radius: 50%;
    will-change: transform;
    animation-timing-function: ease-in-out;
    animation-iteration-count: infinite;
    animation-direction: alternate;
  }
  .a {
    width: 62vw;
    height: 70vh;
    left: -18vw;
    top: -30vh;
    background: radial-gradient(closest-side, var(--blob-a), transparent);
    animation-name: drift-a;
    animation-duration: 38s;
  }
  .b {
    width: 64vw;
    height: 72vh;
    right: -20vw;
    top: -34vh;
    background: radial-gradient(closest-side, var(--blob-b), transparent);
    animation-name: drift-b;
    animation-duration: 44s;
  }
  .c {
    width: 74vw;
    height: 62vh;
    left: 14vw;
    bottom: -30vh;
    background: radial-gradient(closest-side, var(--blob-c), transparent);
    animation-name: drift-c;
    animation-duration: 52s;
  }
  .paused .blob {
    animation-play-state: paused;
  }
  @keyframes drift-a {
    to {
      transform: translate(12vw, 8vh) scale(1.08);
    }
  }
  @keyframes drift-b {
    to {
      transform: translate(-12vw, 9vh) scale(0.94);
    }
  }
  @keyframes drift-c {
    to {
      transform: translate(10vw, -8vh) scale(1.06);
    }
  }
</style>
