<script lang="ts">
  import { app } from '$lib/state.svelte';
  import type { Settings } from '$lib/types';
  import PageHeader from './PageHeader.svelte';
  import Card from './Card.svelte';
  import Row from './Row.svelte';
  import ShortcutCapture from './ShortcutCapture.svelte';

  let { settings }: { settings: Settings } = $props();

  interface Item {
    label: string;
    keys: string[];
  }
  const GROUPS: { title: string; items: Item[] }[] = [
    {
      title: 'Chats',
      items: [
        { label: 'New chat', keys: ['Ctrl', 'N'] },
        { label: 'Search chats', keys: ['Ctrl', 'K'] },
        { label: 'Edit last message', keys: ['Ctrl', '↑'] },
        { label: 'Copy last reply', keys: ['Ctrl', 'Shift', 'C'] },
      ],
    },
    {
      title: 'Window',
      items: [
        { label: 'Toggle sidebar', keys: ['Ctrl', 'B'] },
        { label: 'Settings', keys: ['Ctrl', ','] },
        { label: 'Server & logs', keys: ['Ctrl', 'Shift', 'L'] },
        { label: 'Stop the reply, or close the open panel', keys: ['Esc'] },
      ],
    },
  ];

  const send = $derived(settings.sendWithEnter ? ['Enter'] : ['Ctrl', 'Enter']);
  const newline = $derived(settings.sendWithEnter ? ['Shift', 'Enter'] : ['Enter']);
</script>

{#snippet keys(list: string[])}
  <span class="keys">
    {#each list as k (k)}<kbd>{k}</kbd>{/each}
  </span>
{/snippet}

<PageHeader title="Shortcuts" description="Everything you can do without the mouse." />

<div class="stack">
  <Card title="Quick entry" hint="Works from any app, even when Lumen is hidden. A small prompt box appears where you are.">
    <Row title="Global shortcut" hint="Click the field and press the keys you want. Esc cancels.">
      <ShortcutCapture value={settings.quickEntryShortcut} fallback="Ctrl+Alt+Space" />
    </Row>
  </Card>

  {#each GROUPS as g (g.title)}
    <Card title={g.title}>
      {#each g.items as item (item.label)}
        <div class="srow line">
          <span>{item.label}</span>
          {@render keys(item.keys)}
        </div>
      {/each}
    </Card>
  {/each}

  <Card title="Composer">
    <div class="srow line">
      <span>Send message</span>
      {@render keys(send)}
    </div>
    <div class="srow line">
      <span>New line</span>
      {@render keys(newline)}
    </div>
    <div class="srow foot">
      <span class="hint">Which one sends is a setting.</span>
      <button class="btn btn-ghost sm" type="button" onclick={() => app.openSettings('general')}>Change in General</button>
    </div>
  </Card>
</div>

<style>
  .stack {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 16px;
  }
  .line {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 24px;
    padding: 11px 0;
    font-size: 14px;
    color: var(--ink);
  }
  .keys {
    display: inline-flex;
    gap: 5px;
  }
  .foot {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 8px 0 10px;
  }
  .foot .hint {
    margin: 0;
  }
</style>
