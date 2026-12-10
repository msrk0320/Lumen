<script lang="ts">
  // Side panel for HTML / SVG / Mermaid the model wrote: a sandboxed live preview and the code.
  import { save } from '@tauri-apps/plugin-dialog';
  import { fly } from 'svelte/transition';
  import { cubicOut } from 'svelte/easing';
  import { api } from '$lib/api';
  import { highlight, onHighlightReady } from '$lib/markdown';
  import { renderMermaidSvg } from '$lib/mermaid';
  import { app } from '$lib/state.svelte';
  import IconButton from './IconButton.svelte';
  import Segmented from './Segmented.svelte';

  let tab = $state<'preview' | 'code'>('preview');
  let copied = $state(false);
  let reloadKey = $state(0);
  let hlTick = $state(0);
  let mermaidSvg = $state<string | null>(null);
  let mermaidErr = $state<string | null>(null);
  $effect(() => onHighlightReady(() => hlTick++));

  const art = $derived(app.artifact);
  const isMermaid = $derived(art?.lang === 'mermaid');

  $effect(() => {
    void reloadKey;
    void app.settings?.theme;
    const current = art;
    if (!current || current.lang !== 'mermaid') {
      mermaidSvg = null;
      mermaidErr = null;
      return;
    }
    const dark = document.documentElement.dataset.theme === 'dark';
    let cancelled = false;
    mermaidSvg = null;
    mermaidErr = null;
    renderMermaidSvg(current.code, dark).then((res) => {
      if (cancelled) return;
      if (res.svg) mermaidSvg = res.svg;
      else mermaidErr = res.error ?? 'Could not render Mermaid diagram';
    });
    return () => {
      cancelled = true;
    };
  });

  // Scripts run, but in an opaque origin: no access to Lumen, its storage or Tauri.
  const doc = $derived.by(() => {
    if (!art || art.lang === 'mermaid') return '';
    if (art.lang === 'svg') {
      return `<!doctype html><html><head><meta charset="utf-8"><style>html,body{margin:0;height:100%;display:grid;place-items:center;background:#fff}svg{max-width:100%;max-height:100vh}</style></head><body>${art.code}</body></html>`;
    }
    return art.code;
  });
  const codeHtml = $derived.by(() => {
    void hlTick;
    if (!art) return '';
    const lang = art.lang === 'svg' ? 'xml' : art.lang === 'mermaid' ? 'markdown' : 'html';
    return highlight(art.code, lang);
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
      const saveSvg = art.lang === 'mermaid' && tab === 'preview' && !!mermaidSvg;
      const ext = saveSvg ? 'svg' : art.lang === 'mermaid' ? 'mmd' : art.lang === 'svg' ? 'svg' : 'html';
      const content = saveSvg && mermaidSvg ? mermaidSvg : art.code;
      const safe = art.title.replace(/[\\/:*?"<>|]+/g, '').trim().slice(0, 60) || 'artifact';
      const path = await save({ defaultPath: `${safe}.${ext}`, filters: [{ name: ext.toUpperCase(), extensions: [ext] }] });
      if (!path) return;
      await api.writeTextFile(path, content);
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
        <IconButton icon="download" label={isMermaid && tab === 'preview' ? 'Save as SVG' : 'Save as file'} size="sm" tipPos="bottom" onclick={saveFile} />
        <IconButton icon="x" label="Close" size="sm" tipPos="bottom" onclick={() => (app.artifact = null)} />
      </div>
    </header>
    <div class="body">
      {#if tab === 'preview'}
        {#if isMermaid}
          <div class="mermaid-preview">
            {#if mermaidSvg}
              <!-- eslint-disable-next-line svelte/no-at-html-tags -- sanitized by DOMPurify in renderMermaidSvg -->
              {@html mermaidSvg}
            {:else if mermaidErr}
              <p class="mermaid-err">{mermaidErr}</p>
            {:else}
              <span class="mermaid-loading">Rendering diagram…</span>
            {/if}
          </div>
        {:else}
          {#key reloadKey}
            <iframe title={art.title} srcdoc={doc} sandbox="allow-scripts allow-modals allow-forms allow-pointer-lock"></iframe>
          {/key}
        {/if}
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
    height: 48px;
    padding: 0 10px 0 16px;
    border-bottom: 1px solid var(--line);
    flex-shrink: 0;
  }
  .title {
    display: flex;
    align-items: center;
    gap: 8px;
    min-width: 0;
    margin-right: auto;
  }
  .kind {
    font-size: 10.5px;
    font-weight: 750;
    letter-spacing: 0.04em;
    padding: 2px 6px;
    border-radius: 6px;
    background: var(--ember-soft);
    color: var(--ember-text);
  }
  .name {
    font-size: 13.5px;
    font-weight: 600;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .tools {
    display: flex;
    align-items: center;
    gap: 2px;
  }
  .body {
    flex: 1;
    min-height: 0;
    position: relative;
  }
  iframe {
    width: 100%;
    height: 100%;
    border: 0;
    background: #fff;
    display: block;
  }
  .mermaid-preview {
    width: 100%;
    height: 100%;
    overflow: auto;
    display: grid;
    place-items: center;
    padding: 24px;
    background: var(--code-bg);
  }
  .mermaid-preview :global(svg) {
    max-width: 100%;
    height: auto;
  }
  .mermaid-err {
    margin: 0;
    max-width: 420px;
    padding: 12px 14px;
    border-radius: 12px;
    background: var(--ember-soft);
    color: var(--ember-text);
    font-size: 13px;
    line-height: 1.5;
  }
  .mermaid-loading {
    font-size: 13px;
    color: var(--ink-3);
  }
  .code {
    height: 100%;
    overflow: auto;
    background: var(--code-bg);
  }
  .code :global(pre) {
    margin: 0;
    padding: 16px 20px;
    font-family: var(--mono);
    font-size: 12.8px;
    line-height: 1.6;
    background: transparent !important;
    user-select: text;
    cursor: text;
  }
</style>
