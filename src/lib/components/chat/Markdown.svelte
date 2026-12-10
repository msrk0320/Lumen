<script lang="ts">
  import { openUrl } from '@tauri-apps/plugin-opener';
  import { app } from '$lib/state.svelte';
  import { artifactTitle, onHighlightReady, renderMarkdown } from '$lib/markdown';

  interface Props {
    text: string;
    streaming?: boolean;
  }
  let { text, streaming = false }: Props = $props();

  let hlTick = $state(0);
  $effect(() => onHighlightReady(() => hlTick++));

  const html = $derived.by(() => {
    void hlTick;
    return renderMarkdown(text, streaming);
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
      } else if (btn.dataset.act === 'preview') {
        const lang = (block?.getAttribute('data-lang') ?? 'html').toLowerCase() === 'svg' || /^\s*<svg/i.test(code) ? 'svg' : 'html';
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
<div class="md" class:streaming {onclick} role="presentation">{@html html}</div>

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
