<script lang="ts">
  // Side panel for HTML / SVG the model wrote: a sandboxed live preview and the code.
  import { save } from '@tauri-apps/plugin-dialog';
  import { fly } from 'svelte/transition';
  import { cubicOut } from 'svelte/easing';
  import { api } from '$lib/api';
  import { highlight, onHighlightReady } from '$lib/markdown';
  import { app } from '$lib/state.svelte';
  import IconButton from './IconButton.svelte';
  import Segmented from './Segmented.svelte';

  let tab = $state<'preview' | 'code'>('preview');
  let copied = $state(false);
  let reloadKey = $state(0);
  let hlTick = $state(0);
  $effect(() => onHighlightReady(() => hlTick++));

  const art = $derived(app.artifact);
  // Scripts run, but in an opaque origin: no access to Lumen, its storage or Tauri.
  const doc = $derived.by(() => {
    if (!art) return '';
    if (art.lang === 'svg') {
      return `<!doctype html><html><head><meta charset="utf-8"><style>html,body{margin:0;height:100%;display:grid;place-items:center;background:#fff}svg{max-width:100%;max-height:100vh}</style></head><body>${art.code}</body></html>`;
    }
    return art.code;
  });
  const codeHtml = $derived.by(() => {
    void hlTick;
    return art ? highlight(art.code, art.lang === 'svg' ? 'xml' : 'html') : '';
  });

  function copy() {
    if (!art) return;
    navigator.clipboard.writeText(art.code);
    copied = true;
    setTimeout(() => (copied = false), 1400);
  }

  async function saveFile() {
    if (!art) return;
    try {
      const ext = art.lang === 'svg' ? 'svg' : 'html';
      const safe = art.title.replace(/[\\/:*?"<>|]+/g, '').trim().slice(0, 60) || 'artifact';
      const path = await save({ defaultPath: `${safe}.${ext}`, filters: [{ name: ext.toUpperCase(), extensions: [ext] }] });
      if (!path) return;
      await api.writeTextFile(path, art.code);
      app.toast(`Saved ${path.split(/[\\/]/).pop()}`, 'ok');
    } catch (err) {
      app.fail(err);
    }
  }
</script>

{#if art}
  <section class="panel glass" transition:fly={{ x: 40, duration: 320, easing: cubicOut }}>
    <header>
      <div class="title">
        <span class="kind">{art.lang.toUpperCase()}</span>
        <span class="name">{art.title}</span>
      </div>
      <Segmented
        options={[
          { value: 'preview', label: 'Preview' },
          { value: 'code', label: 'Code' },
        ]}
        value={tab}
        onchange={(v) => (tab = v)}
        size="sm"
      />
      <div class="tools">
        {#if tab === 'preview'}
          <IconButton icon="rotate-ccw" label="Reload" size="sm" tipPos="bottom" onclick={() => reloadKey++} />
        {/if}
        <IconButton icon={copied ? 'check' : 'copy'} label={copied ? 'Copied' : 'Copy code'} size="sm" tipPos="bottom" onclick={copy} />
        <IconButton icon="download" label="Save as file" size="sm" tipPos="bottom" onclick={saveFile} />
        <IconButton icon="x" label="Close" size="sm" tipPos="bottom" onclick={() => (app.artifact = null)} />
      </div>
    </header>
    <div class="body">
      {#if tab === 'preview'}
        {#key reloadKey}
          <iframe title={art.title} srcdoc={doc} sandbox="allow-scripts allow-modals allow-forms allow-pointer-lock"></iframe>
        {/key}
      {:else}
        <!-- eslint-disable-next-line svelte/no-at-html-tags -- Shiki output from our own highlighter -->
        <div class="code">{@html codeHtml}</div>
      {/if}
    </div>
  </section>
{/if}

<style>
  .panel {
    display: flex;
    flex-direction: column;
    height: 100%;
    border-radius: 24px;
    overflow: hidden;
  }
  header {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 10px 10px 10px 16px;
    border-bottom: 1px solid var(--line);
  }
  .title {
    display: flex;
    align-items: center;
    gap: 8px;
    flex: 1;
    min-width: 0;
  }
  .kind {
    flex: none;
    padding: 2px 7px;
    border-radius: 6px;
    font-size: 10.5px;
    font-weight: 750;
    letter-spacing: 0.04em;
    color: var(--ember-text);
    background: var(--ember-soft);
  }
  .name {
    font-size: 13.5px;
    font-weight: 650;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .tools {
    display: flex;
    gap: 2px;
  }
  .body {
    flex: 1;
    min-height: 0;
    background: #fff;
  }
  iframe {
    width: 100%;
    height: 100%;
    border: 0;
    display: block;
    background: #fff;
  }
  .code {
    height: 100%;
    overflow: auto;
    background: var(--code-bg);
    font-family: var(--mono);
    font-size: 12.5px;
    user-select: text;
  }
  .code :global(pre) {
    margin: 0;
    padding: 16px 18px;
    background: transparent !important;
    line-height: 1.6;
  }
</style>
