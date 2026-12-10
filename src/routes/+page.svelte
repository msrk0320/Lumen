<script lang="ts">
  import type { Component } from 'svelte';
  import { getCurrentWindow } from '@tauri-apps/api/window';

  // Code-split main vs quick-entry so the quick launcher never parses Shell, Shiki or settings.
  const isQuick = new URLSearchParams(window.location.search).has('quick') || getCurrentWindow().label === 'quick';
  const loader: Promise<{ default: Component }> = isQuick
    ? import('$lib/components/Quick.svelte')
    : import('$lib/components/Shell.svelte');
</script>

{#await loader then { default: Root }}
  <Root />
{/await}
