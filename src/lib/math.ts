// Lazy KaTeX math tokenizer + renderer. Zero boot cost: `katex` and its CSS/woff2 fonts are
// only dynamically imported the first time a message actually contains math delimiters.
import type katexType from 'katex';

export interface MathMatch {
  raw: string;
  tex: string;
}

/** Matches block-level display math (`$$...$$` or `\[...\]`) at the start of `src`. */
export function matchDisplayMath(src: string): MathMatch | null {
  // $$ ... $$ (single-line or multi-line)
  const dollar = src.match(/^ {0,3}\$\$([\s\S]+?)\$\$[ \t]*(?:\n+|$)/);
  if (dollar) {
    const tex = dollar[1].trim();
    if (tex) return { raw: dollar[0], tex };
  }
  // \[ ... \] (standalone block)
  const bracket = src.match(/^ {0,3}\\\[([\s\S]+?)\\\][ \t]*(?:\n+|$)/);
  if (bracket) {
    const tex = bracket[1].trim();
    if (tex) return { raw: bracket[0], tex };
  }
  return null;
}

/** Hints Marked where the next potential inline math delimiter begins. */
export function findInlineMathStart(src: string): number {
  const m = src.match(/\$|\\\(/);
  return m?.index ?? -1;
}

/**
 * Matches inline math (`$...$` or `\(...\)`) at the start of `src`.
 * Carefully avoids prose currency like `$100` or `$5 to $10`.
 */
export function matchInlineMath(src: string): MathMatch | null {
  // \( ... \)
  if (src.startsWith('\\(')) {
    const end = src.indexOf('\\)', 2);
    if (end > 2) {
      const tex = src.slice(2, end).trim();
      if (tex && !tex.includes('\n\n')) {
        return { raw: src.slice(0, end + 2), tex };
      }
    }
    return null;
  }

  // $ ... $ (must not start with `$$`, must not have leading/trailing space, single line)
  if (!src.startsWith('$') || src.startsWith('$$')) return null;
  if (src.length < 3 || /\s/.test(src[1])) return null;

  for (let i = 1; i < src.length; i++) {
    const ch = src[i];
    if (ch === '\n') return null;
    if (ch === '\\') {
      i++;
      continue;
    }
    if (ch === '$') {
      if (i === 1) return null;
      // Reject trailing whitespace before closing `$` (protects `$5 to $10`)
      if (/\s/.test(src[i - 1])) return null;
      // Reject closing `$` immediately followed by a digit (protects `$5$6` / `$100`)
      if (i + 1 < src.length && /\d/.test(src[i + 1])) return null;
      const tex = src.slice(1, i);
      return { raw: src.slice(0, i + 1), tex };
    }
  }
  return null;
}

let katexMod: typeof katexType | null = null;
let katexLoading = false;
const waiting = new Set<() => void>();

function requestKatex(onReady: () => void) {
  waiting.add(onReady);
  if (katexLoading) return;
  katexLoading = true;
  Promise.all([import('katex'), import('katex/dist/katex.min.css')])
    .then(([mod]) => {
      katexMod = mod.default ?? (mod as unknown as typeof katexType);
      const callbacks = [...waiting];
      waiting.clear();
      for (const cb of callbacks) cb();
    })
    .catch(() => {
      waiting.clear();
    })
    .finally(() => {
      katexLoading = false;
    });
}

function escapeHtml(s: string): string {
  return s.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;').replace(/"/g, '&quot;');
}

/**
 * Renders LaTeX to KaTeX HTML if already loaded; otherwise triggers a lazy import and
 * returns a clean fallback element that automatically upgrades once KaTeX finishes loading.
 */
export function renderKatex(tex: string, displayMode: boolean, onReady: () => void): string {
  if (katexMod) {
    try {
      const rendered = katexMod.renderToString(tex, {
        displayMode,
        throwOnError: false,
        strict: 'ignore',
        output: 'html',
      });
      return displayMode ? `<div class="math-block">${rendered}</div>` : `<span class="math-inline">${rendered}</span>`;
    } catch {
      /* fall through to plain escaped formula */
    }
  } else {
    requestKatex(onReady);
  }
  const safe = escapeHtml(tex);
  return displayMode
    ? `<div class="math-block math-pending"><code>${safe}</code></div>`
    : `<span class="math-inline math-pending"><code>${safe}</code></span>`;
}
