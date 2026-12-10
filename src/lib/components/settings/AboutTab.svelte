<script lang="ts">
  import { revealItemInDir } from '@tauri-apps/plugin-opener';
  import { app } from '$lib/state.svelte';
  import { api, errText } from '$lib/api';
  import { liquid } from '$lib/glass';
  import Icon from '../Icon.svelte';
  import PageHeader from './PageHeader.svelte';
  import Card from './Card.svelte';

  let info = $state<{ path: string; portable: boolean }>({ path: '', portable: true });

  $effect(() => {
    api.getDataDirInfo().then((d) => (info = d)).catch(() => {});
  });

  const places = $derived.by(() => {
    const dir = info.path || 'data';
    const logPath = app.settings?.serverLogPath?.trim() || `${dir}\\llama-server.log`;
    return [
      {
        id: 'data',
        label: info.portable ? 'Data folder (Portable)' : 'Data folder (AppData)',
        note: 'Chats, projects, settings and models, as plain JSON you can read or back up.',
        path: dir,
        folder: true,
      },
      {
        id: 'models',
        label: 'Models catalog',
        note: 'Local .gguf and .bat entries saved by Lumen.',
        path: `${dir}\\models.json`,
        folder: false,
      },
      {
        id: 'log',
        label: 'Server log',
        note: 'Written by llama-server. Overwritten each time a local model starts.',
        path: logPath,
        folder: false,
      },
      {
        id: 'mcp',
        label: 'Connector config',
        note: 'The MCP servers you added. Safe to edit while Lumen is closed.',
        path: `${dir}\\mcp.json`,
        folder: false,
      },
    ];
  });

  let copied = $state<string | null>(null);
  let copyTimer: ReturnType<typeof setTimeout> | undefined;

  async function copy(id: string, path: string) {
    try {
      await navigator.clipboard.writeText(path);
      copied = id;
      clearTimeout(copyTimer);
      copyTimer = setTimeout(() => (copied = null), 1400);
    } catch (err) {
      app.fail(err);
    }
  }

  async function open(path: string, folder: boolean) {
    try {
      if (folder) {
        await api.openDataDir();
      } else {
        await revealItemInDir(path);
      }
    } catch (err) {
      app.toast(`Could not open ${path}: ${errText(err)}`, 'error', 7000);
    }
  }
</script>

<PageHeader title="About" description="What Lumen is, and where your things live." />

<div class="stack">
  <section class="hero glass-flat" {@attach liquid({ bezelWidth: 20 })}>
    <span class="mark" aria-hidden="true"><i></i></span>
    <div class="who">
      <div class="line">
        <h2>Lumen</h2>
        <span class="ver">Version 0.1.0 · MIT</span>
      </div>
      <p>
        Lightweight desktop chat for local language models (llama.cpp, Ollama, LM Studio, or any OpenAI-compatible
        endpoint) with native MCP tool connectors. Chats and settings stay on your machine.
      </p>
    </div>
  </section>

  <Card title="Where things live">
    {#each places as p (p.id)}
      <div class="srow place">
        <div class="meta">
          <div class="plabel">{p.label}</div>
          <code class="path" title={p.path}>{p.path}</code>
          <p class="hint">{p.note}</p>
        </div>
        <div class="acts">
          <button
            class="btn btn-glass sm"
            type="button"
            onclick={() => open(p.path, p.folder)}
          >
            <Icon name={p.folder ? 'folder-open' : 'external-link'} size={15} />
            {p.folder ? 'Open folder' : 'Show in folder'}
          </button>
          <button class="icon-btn sm" type="button" aria-label="Copy path" data-tip={copied === p.id ? 'Copied' : 'Copy path'} onclick={() => copy(p.id, p.path)}>
            <Icon name={copied === p.id ? 'check' : 'copy'} size={15} />
          </button>
        </div>
      </div>
    {/each}
  </Card>
</div>

<style>
  .stack {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 16px;
  }
  .hero {
    display: flex;
    align-items: center;
    gap: 22px;
    padding: 26px 28px;
    border-radius: var(--radius-xl);
  }
  .mark {
    position: relative;
    flex: none;
    display: grid;
    place-items: center;
    width: 64px;
    height: 64px;
    border-radius: 20px;
    background: radial-gradient(circle at 32% 26%, #ffb48f 0%, var(--ember) 46%, #e2470d 100%);
    box-shadow: 0 14px 30px -10px rgba(255, 90, 31, 0.65), inset 0 2px 0 rgba(255, 255, 255, 0.5),
      inset 0 -3px 6px rgba(160, 40, 0, 0.35);
  }
  .mark i {
    width: 22px;
    height: 22px;
    border-radius: 50%;
    background: radial-gradient(circle at 40% 35%, #fff, rgba(255, 255, 255, 0.55) 60%, rgba(255, 255, 255, 0.2));
    box-shadow: 0 0 22px 6px rgba(255, 255, 255, 0.55);
    animation: glow 3.6s ease-in-out infinite;
  }
  @keyframes glow {
    50% {
      transform: scale(0.88);
      box-shadow: 0 0 14px 3px rgba(255, 255, 255, 0.4);
    }
  }
  .line {
    display: flex;
    align-items: baseline;
    gap: 12px;
  }
  h2 {
    margin: 0;
    font-size: 28px;
    font-weight: 750;
    letter-spacing: -0.03em;
    line-height: 1.1;
  }
  .ver {
    font-size: 12.5px;
    font-weight: 600;
    color: var(--ink-3);
  }
  .who p {
    margin: 8px 0 0;
    font-size: 14px;
    line-height: 1.55;
    color: var(--ink-2);
    max-width: 56ch;
  }

  .place {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 20px;
    padding: 15px 0;
  }
  .meta {
    min-width: 0;
  }
  .plabel {
    font-size: 14px;
    font-weight: 600;
  }
  .path {
    display: block;
    margin-top: 5px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font: 12.5px var(--mono);
    color: var(--ink-2);
    user-select: text;
    cursor: text;
  }
  .meta .hint {
    margin: 4px 0 0;
  }
  .acts {
    flex: none;
    display: flex;
    align-items: center;
    gap: 6px;
  }
</style>
