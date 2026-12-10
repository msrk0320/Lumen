// Markdown for chat messages. Streaming-friendly: the text is split into top-level blocks and every
// finished block is cached, so only the last block is re-rendered as tokens arrive. Shiki and each
// language grammar are loaded lazily on first use so boot JS and V8 heap stay tiny.
import DOMPurify from 'dompurify';
import { Marked, type Tokens } from 'marked';
import type { HighlighterCore, LanguageRegistration } from 'shiki/core';
import { findInlineMathStart, matchDisplayMath, matchInlineMath, renderKatex } from './math';
import { clearMermaidCache, mermaidTitle } from './mermaid';

type LangModule = { default: LanguageRegistration[] };

const LANG_LOADERS: Record<string, () => Promise<LangModule>> = {
  shellscript: () => import('@shikijs/langs/shellscript'),
  bat: () => import('@shikijs/langs/bat'),
  c: () => import('@shikijs/langs/c'),
  cpp: () => import('@shikijs/langs/cpp'),
  csharp: () => import('@shikijs/langs/csharp'),
  css: () => import('@shikijs/langs/css'),
  diff: () => import('@shikijs/langs/diff'),
  glsl: () => import('@shikijs/langs/glsl'),
  hlsl: () => import('@shikijs/langs/hlsl'),
  html: () => import('@shikijs/langs/html'),
  ini: () => import('@shikijs/langs/ini'),
  javascript: () => import('@shikijs/langs/javascript'),
  json: () => import('@shikijs/langs/json'),
  jsx: () => import('@shikijs/langs/jsx'),
  lua: () => import('@shikijs/langs/lua'),
  markdown: () => import('@shikijs/langs/markdown'),
  powershell: () => import('@shikijs/langs/powershell'),
  python: () => import('@shikijs/langs/python'),
  rust: () => import('@shikijs/langs/rust'),
  sql: () => import('@shikijs/langs/sql'),
  svelte: () => import('@shikijs/langs/svelte'),
  toml: () => import('@shikijs/langs/toml'),
  typescript: () => import('@shikijs/langs/typescript'),
  tsx: () => import('@shikijs/langs/tsx'),
  xml: () => import('@shikijs/langs/xml'),
  yaml: () => import('@shikijs/langs/yaml'),
  go: () => import('@shikijs/langs/go'),
  java: () => import('@shikijs/langs/java'),
};

const ALIASES: Record<string, string> = {
  js: 'javascript', mjs: 'javascript', cjs: 'javascript', ts: 'typescript', py: 'python', python3: 'python',
  sh: 'shellscript', bash: 'shellscript', zsh: 'shellscript', shell: 'shellscript', console: 'shellscript',
  ps: 'powershell', ps1: 'powershell', pwsh: 'powershell', yml: 'yaml', md: 'markdown', rs: 'rust',
  cs: 'csharp', 'c#': 'csharp', 'c++': 'cpp', cc: 'cpp', hpp: 'cpp', h: 'c', svg: 'xml', cmd: 'bat',
  batch: 'bat', jsonc: 'json', json5: 'json', golang: 'go', frag: 'glsl', vert: 'glsl', shader: 'hlsl',
};

let highlighter: HighlighterCore | null = null;
let coreInit: Promise<HighlighterCore> | null = null;
const loaded = new Set<string>();
const loading = new Set<string>();
const listeners = new Set<() => void>();

/** Subscribe to re-render when a lazily loaded syntax grammar finishes loading. */
export function onHighlightReady(cb: () => void): () => void {
  listeners.add(cb);
  return () => listeners.delete(cb);
}

function notifyHighlightReady() {
  for (const cb of listeners) cb();
}

function ensureCore(): Promise<HighlighterCore> {
  if (highlighter) return Promise.resolve(highlighter);
  if (!coreInit) {
    coreInit = Promise.all([
      import('shiki/core'),
      import('shiki/engine/javascript'),
      import('@shikijs/themes/vitesse-light'),
      import('@shikijs/themes/vitesse-dark'),
    ]).then(([core, engineMod, light, dark]) => {
      highlighter = core.createHighlighterCoreSync({
        themes: [light.default, dark.default],
        langs: [],
        engine: engineMod.createJavaScriptRegexEngine(),
      });
      return highlighter;
    });
  }
  return coreInit;
}

function requestLanguage(lang: string) {
  if (!lang || loaded.has(lang) || loading.has(lang)) return;
  const load = LANG_LOADERS[lang];
  if (!load) return;
  loading.add(lang);
  Promise.all([ensureCore(), load()])
    .then(async ([hl, mod]) => {
      await hl.loadLanguage(mod.default);
      loaded.add(lang);
      cache.clear();
      notifyHighlightReady();
    })
    .catch(() => {
      /* keep plain fallback on load error */
    })
    .finally(() => {
      loading.delete(lang);
    });
}

export function normLang(lang: string | undefined): string {
  const l = (lang ?? '').trim().split(/\s+/)[0].toLowerCase();
  return ALIASES[l] ?? l;
}

/** Languages the artifact panel can show as a live preview. */
export function previewable(lang: string): boolean {
  return ['html', 'svg', 'xml', 'mermaid'].includes(lang.toLowerCase()) || lang.toLowerCase() === 'markdown';
}

function escapeHtml(s: string): string {
  return s.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;').replace(/"/g, '&quot;');
}

export function highlight(code: string, lang: string): string {
  const l = normLang(lang);
  if (highlighter && loaded.has(l)) {
    try {
      return highlighter.codeToHtml(code, { lang: l, themes: { light: 'vitesse-light', dark: 'vitesse-dark' }, defaultColor: 'light' });
    } catch {
      /* fall through to plain */
    }
  } else if (l in LANG_LOADERS) {
    requestLanguage(l);
  }
  return `<pre class="shiki plain"><code>${escapeHtml(code)}</code></pre>`;
}

const ICON_COPY =
  '<svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect width="14" height="14" x="8" y="8" rx="2"/><path d="M4 16c-1.1 0-2-.9-2-2V4c0-1.1.9-2 2-2h10c1.1 0 2 .9 2 2"/></svg>';
const ICON_EYE =
  '<svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M2.06 12.35a1 1 0 0 1 0-.7 10.75 10.75 0 0 1 19.88 0 1 1 0 0 1 0 .7 10.75 10.75 0 0 1-19.88 0"/><circle cx="12" cy="12" r="3"/></svg>';
const ICON_CODE =
  '<svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><polyline points="16 18 22 12 16 6"/><polyline points="8 6 2 12 8 18"/></svg>';

function codeBlock(code: string, rawLang: string | undefined, closed: boolean): string {
  const lang = (rawLang ?? '').trim().split(/\s+/)[0];
  const n = normLang(lang);
  const isMermaid = lang.toLowerCase() === 'mermaid';
  const canPreview = closed && (isMermaid || n === 'html' || (n === 'xml' && /<svg[\s>]/i.test(code)) || lang.toLowerCase() === 'svg');
  const body =
    isMermaid && closed
      ? `<div class="mermaid-stage" data-mermaid-pending="1"><span class="mermaid-loading">Rendering diagram…</span></div>` +
        `<pre class="shiki plain mermaid-source" hidden><code>${escapeHtml(code)}</code></pre>`
      : closed
        ? highlight(code, n)
        : `<pre class="shiki plain"><code>${escapeHtml(code)}</code></pre>`;
  return (
    `<div class="codeblock${isMermaid && closed ? ' mermaid-block' : ''}" data-lang="${escapeHtml(lang || 'text')}">` +
    `<div class="codeblock-head"><span class="lang">${escapeHtml(lang || 'text')}</span>` +
    (isMermaid && closed ? `<button class="mermaid-toggle" data-act="toggle-mermaid">${ICON_CODE}<span>Code</span></button>` : '') +
    (canPreview ? `<button class="preview" data-act="preview">${ICON_EYE}<span>Preview</span></button>` : '') +
    `<button data-act="copy">${ICON_COPY}<span>Copy</span></button></div>` +
    body +
    `</div>`
  );
}

const md = new Marked({ gfm: true, breaks: false });
let closedFlag = true;
const onMathReady = () => {
  cache.clear();
  notifyHighlightReady();
};
md.use({
  extensions: [
    {
      name: 'blockMath',
      level: 'block',
      start(src: string) {
        const m = src.match(/\$\$|\\\[/);
        return m?.index;
      },
      tokenizer(src: string) {
        const hit = matchDisplayMath(src);
        if (!hit) return undefined;
        return { type: 'blockMath', raw: hit.raw, tex: hit.tex };
      },
      renderer(token) {
        return renderKatex(String((token as { tex?: string }).tex ?? ''), true, onMathReady);
      },
    },
    {
      name: 'inlineMath',
      level: 'inline',
      start(src: string) {
        const idx = findInlineMathStart(src);
        return idx >= 0 ? idx : undefined;
      },
      tokenizer(src: string) {
        const hit = matchInlineMath(src);
        if (!hit) return undefined;
        return { type: 'inlineMath', raw: hit.raw, tex: hit.tex };
      },
      renderer(token) {
        return renderKatex(String((token as { tex?: string }).tex ?? ''), false, onMathReady);
      },
    },
  ],
  renderer: {
    code(token: Tokens.Code) {
      return codeBlock(token.text, token.lang, closedFlag);
    },
  },
});

DOMPurify.addHook('afterSanitizeAttributes', (node) => {
  if (node.tagName === 'A') {
    node.setAttribute('rel', 'noopener noreferrer');
  }
});

const cache = new Map<string, string>();
const CACHE_MAX = 400;

/** Drop cached rendered HTML blocks (e.g., on chat switch or window hide) to keep heap small. */
export function clearMarkdownCache() {
  cache.clear();
  clearMermaidCache();
}

function renderBlock(token: Tokens.Generic | ReturnType<typeof md.lexer>[number], closed: boolean): string {
  closedFlag = closed;
  const html = md.parser([token as never]);
  closedFlag = true;
  return DOMPurify.sanitize(html, { ADD_ATTR: ['data-act', 'data-lang', 'data-mermaid-pending', 'aria-hidden', 'hidden'] });
}

/** A fence that is still being written: no closing ``` yet. */
function isOpenFence(raw: string): boolean {
  const t = raw.replace(/\s+$/, '');
  const open = t.match(/^ {0,3}(`{3,}|~{3,})/);
  if (!open) return false;
  const fence = open[1];
  const lines = t.split('\n');
  if (lines.length < 2) return true;
  const last = lines[lines.length - 1].trim();
  return !(last.startsWith(fence[0].repeat(fence.length)) && last.replace(new RegExp(`^\\${fence[0]}+`), '') === '');
}

/** Renders markdown to sanitized HTML. While streaming, the last block is never cached. */
export function renderMarkdown(text: string, streaming = false): string {
  if (!text) return '';
  const tokens = md.lexer(text);
  let out = '';
  for (let i = 0; i < tokens.length; i++) {
    const t = tokens[i];
    const isLast = i === tokens.length - 1;
    if (streaming && isLast) {
      const open = t.type === 'code' && isOpenFence(t.raw);
      out += renderBlock(t, !open);
      continue;
    }
    let html = cache.get(t.raw);
    if (html === undefined) {
      html = renderBlock(t, true);
      if (cache.size > CACHE_MAX) cache.clear();
      cache.set(t.raw, html);
    }
    out += html;
  }
  return out;
}

export interface FoundArtifact {
  title: string;
  lang: string;
  code: string;
}

/** The last previewable fenced block in a reply (html / svg), for opening the artifact panel. */
export function findArtifact(text: string, minChars = 200): FoundArtifact | null {
  const tokens = md.lexer(text);
  for (let i = tokens.length - 1; i >= 0; i--) {
    const t = tokens[i];
    if (t.type !== 'code') continue;
    const c = t as Tokens.Code;
    const lang = normLang(c.lang);
    const isSvg = lang === 'xml' ? /<svg[\s>]/i.test(c.text) : (c.lang ?? '').toLowerCase() === 'svg';
    if ((lang === 'html' || isSvg) && c.text.length >= minChars && !isOpenFence(c.raw)) {
      return { title: artifactTitle(c.text, isSvg ? 'svg' : 'html'), lang: isSvg ? 'svg' : 'html', code: c.text };
    }
  }
  return null;
}

export function artifactTitle(code: string, lang: string): string {
  if (lang.toLowerCase() === 'mermaid') return mermaidTitle(code);
  const t = code.match(/<title[^>]*>([^<]{1,80})<\/title>/i)?.[1] ?? code.match(/<h1[^>]*>([^<]{1,80})<\/h1>/i)?.[1];
  return t?.trim() || (lang === 'svg' ? 'SVG image' : 'Web page');
}
