<script lang="ts">
  import { openUrl } from '@tauri-apps/plugin-opener';
  import { app } from '$lib/state.svelte';
  import { artifactTitle, onHighlightReady, renderMarkdown } from '$lib/markdown';
  import { renderMermaidSvg } from '$lib/mermaid';

  interface Props {
    text: string;
    streaming?: boolean;
  }
  let { text, streaming = false }: Props = $props();

  let root = $state<HTMLDivElement>();
  let hlTick = $state(0);
  $effect(() => onHighlightReady(() => hlTick++));

  const html = $derived.by(() => {
    void hlTick;
    return renderMarkdown(text, streaming);
  });

  // Lazily hydrate closed Mermaid diagram blocks once rendered in the DOM (never mid-fence).
  $effect(() => {
    void html;
    void app.settings?.theme;
    const container = root;
    if (!container) return;

    const blocks = container.querySelectorAll<HTMLElement>('.codeblock.mermaid-block');
    if (!blocks.length) return;

    const dark = document.documentElement.dataset.theme === 'dark';
    const themeKey = dark ? 'dark' : 'light';
    let cancelled = false;

    for (const block of blocks) {
      const stage = block.querySelector<HTMLElement>('.mermaid-stage');
      const pre = block.querySelector<HTMLElement>('pre.mermaid-source');
      const code = pre?.textContent ?? '';
      if (!stage || !code.trim()) continue;
      if (stage.dataset.mermaidTheme === themeKey && !stage.dataset.mermaidPending) continue;

      renderMermaidSvg(code, dark).then((res) => {
        if (cancelled || !stage.isConnected) return;
        stage.removeAttribute('data-mermaid-pending');
        stage.dataset.mermaidTheme = themeKey;
        if (res.svg) {
          stage.classList.remove('is-error');
          stage.innerHTML = res.svg;
        } else {
          stage.classList.add('is-error');
          stage.textContent = `Mermaid syntax error: ${res.error ?? 'Unable to render diagram'}`;
          // Reveal the source so the user can still read or copy the diagram code.
          if (pre) pre.hidden = false;
        }
      });
    }

    return () => {
      cancelled = true;
    };
  });

  // Code-block buttons and links are plain HTML from the renderer: handle them by delegation.
  function onclick(e: MouseEvent) {
    const target = e.target as HTMLElement;
    const btn = target.closest<HTMLButtonElement>('button[data-act]');
    if (btn) {
      const block = btn.closest('.codeblock');
      const code = block?.querySelector('pre')?.textContent ?? '';
      if (btn.dataset.act === 'copy') {
        navigator.clipboard.writeText(code).then(() => {
          btn.classList.add('done');
          const label = btn.querySelector('span');
          if (label) label.textContent = 'Copied';
          setTimeout(() => {
            btn.classList.remove('done');
            if (label) label.textContent = 'Copy';
          }, 1400);
        });
      } else if (btn.dataset.act === 'toggle-mermaid') {
        const stage = block?.querySelector<HTMLElement>('.mermaid-stage');
        const pre = block?.querySelector<HTMLElement>('pre.mermaid-source');
        const label = btn.querySelector('span');
        if (stage && pre) {
          const showingCode = !pre.hidden;
          pre.hidden = showingCode;
          stage.hidden = !showingCode;
          if (label) label.textContent = showingCode ? 'Code' : 'Diagram';
        }
      } else if (btn.dataset.act === 'preview') {
        const rawLang = (block?.getAttribute('data-lang') ?? 'html').toLowerCase();
        const lang =
          rawLang === 'mermaid'
            ? 'mermaid'
            : rawLang === 'svg' || /^\s*<svg/i.test(code)
              ? 'svg'
              : 'html';
        app.artifact = { title: artifactTitle(code, lang), lang, code };
      }
      return;
    }
    const a = target.closest('a');
    if (a?.href) {
      e.preventDefault();
      if (/^https?:|^mailto:/i.test(a.href)) openUrl(a.href).catch((err) => app.fail(err));
    }
  }
</script>

<!-- eslint-disable-next-line svelte/no-at-html-tags -- sanitized by DOMPurify in renderMarkdown -->
<div bind:this={root} class="md" class:streaming {onclick} role="presentation">{@html html}</div>

<style>
  .streaming :global(> :last-child::after) {
    content: '';
    display: inline-block;
    width: 7px;
    height: 1.05em;
    margin-left: 3px;
    vertical-align: -0.16em;
    border-radius: 2px;
    background: var(--ember);
    animation: caret 1s steps(1) infinite;
  }
  .streaming :global(> .codeblock:last-child::after),
  .streaming :global(> .math-block:last-child::after),
  .streaming :global(> ul:last-child::after),
  .streaming :global(> ol:last-child::after),
  .streaming :global(> table:last-child::after) {
    display: none;
  }
  @keyframes caret {
    50% {
      opacity: 0;
    }
  }
</style>
