<script lang="ts">
  // macOS-style traffic lights for the frameless window (the user's liquid-glass look).
  import { getCurrentWindow } from '@tauri-apps/api/window';
  const win = getCurrentWindow();
</script>

<div class="lights" role="group" aria-label="Window">
  <button class="l close" aria-label="Close" onclick={() => win.close()}>
    <svg viewBox="0 0 10 10"><path d="M2.5 2.5l5 5M7.5 2.5l-5 5" /></svg>
  </button>
  <button class="l min" aria-label="Minimise" onclick={() => win.minimize()}>
    <svg viewBox="0 0 10 10"><path d="M2 5h6" /></svg>
  </button>
  <button class="l max" aria-label="Maximise" onclick={() => win.toggleMaximize()}>
    <svg viewBox="0 0 10 10"><path d="M3 7V3h4M7 3v4H3" /></svg>
  </button>
</div>

<style>
  .lights {
    display: flex;
    gap: 8px;
    padding: 2px;
  }
  .l {
    width: 13px;
    height: 13px;
    border-radius: 50%;
    display: grid;
    place-items: center;
    box-shadow: inset 0 0 0 0.6px rgba(0, 0, 0, 0.18);
    transition: transform 0.2s var(--ease-spring), filter 0.15s;
  }
  .l:active {
    transform: scale(0.88);
    filter: brightness(0.9);
  }
  .close {
    background: #ff5f57;
  }
  .min {
    background: #febc2e;
  }
  .max {
    background: #28c840;
  }
  svg {
    width: 8px;
    height: 8px;
    fill: none;
    stroke: rgba(0, 0, 0, 0.55);
    stroke-width: 1.4;
    stroke-linecap: round;
    opacity: 0;
    transition: opacity 0.12s;
  }
  .lights:hover svg {
    opacity: 1;
  }
</style>
