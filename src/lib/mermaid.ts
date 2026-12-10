// Lazy Mermaid diagram renderer with in-memory theme-aware SVG caching and strict sanitization.
// Zero boot cost: `mermaid` is dynamically imported only after a closed ```mermaid fence renders.
import DOMPurify from 'dompurify';

export interface MermaidResult {
  svg?: string;
  error?: string;
}

const CACHE_MAX = 80;
const svgCache = new Map<string, MermaidResult>();
let mermaidPromise: Promise<typeof import('mermaid').default> | null = null;
let renderSeq = 0;

/** Extracts a concise human title from a Mermaid diagram source. */
export function mermaidTitle(code: string): string {
  const fmTitle = code.match(/^\s*title\s*:\s*(.+)$/im)?.[1]?.trim();
  if (fmTitle) return fmTitle.slice(0, 80);

  const first = code
    .split('\n')
    .map((l) => l.trim())
    .find((l) => l && !l.startsWith('%%') && l !== '---');
  if (!first) return 'Mermaid diagram';

  if (/^(flowchart|graph)\b/i.test(first)) return 'Flowchart diagram';
  if (/^sequenceDiagram\b/i.test(first)) return 'Sequence diagram';
  if (/^stateDiagram/i.test(first)) return 'State diagram';
  if (/^classDiagram\b/i.test(first)) return 'Class diagram';
  if (/^erDiagram\b/i.test(first)) return 'ER diagram';
  if (/^gantt\b/i.test(first)) return 'Gantt chart';
  if (/^pie\b/i.test(first)) return 'Pie chart';
  if (/^mindmap\b/i.test(first)) return 'Mindmap';
  if (/^timeline\b/i.test(first)) return 'Timeline';
  if (/^gitGraph\b/i.test(first)) return 'Git graph';
  if (/^xychart/i.test(first)) return 'XY chart';
  return 'Mermaid diagram';
}

export function clearMermaidCache() {
  svgCache.clear();
}

function loadMermaid(): Promise<typeof import('mermaid').default> {
  if (!mermaidPromise) {
    mermaidPromise = import('mermaid').then((m) => m.default);
  }
  return mermaidPromise;
}

function sanitizeSvg(svg: string): string {
  return DOMPurify.sanitize(svg, {
    USE_PROFILES: { svg: true, svgFilters: true, html: true },
    ADD_TAGS: ['foreignObject', 'style'],
    FORBID_TAGS: ['script', 'iframe', 'object', 'embed'],
    FORBID_ATTR: ['onload', 'onerror', 'onclick', 'onmouseover'],
  });
}

/**
 * Renders Mermaid code into a sanitized SVG string, cached by theme + source.
 * Safe against concurrent calls and cleans up temporary error nodes Mermaid may insert.
 */
export async function renderMermaidSvg(code: string, dark: boolean): Promise<MermaidResult> {
  const trimmed = code.trim();
  if (!trimmed) return { error: 'Empty diagram' };

  const key = `${dark ? 'd' : 'l'}:${trimmed}`;
  const hit = svgCache.get(key);
  if (hit) return hit;

  const id = `lumen-mmd-${++renderSeq}`;
  try {
    const mermaid = await loadMermaid();
    mermaid.initialize({
      startOnLoad: false,
      securityLevel: 'strict',
      theme: dark ? 'dark' : 'neutral',
      fontFamily: 'Inter Variable, Inter, Segoe UI, system-ui, sans-serif',
      suppressErrorRendering: true,
    });
    const { svg } = await mermaid.render(id, trimmed);
    const res: MermaidResult = { svg: sanitizeSvg(svg) };
    if (svgCache.size >= CACHE_MAX) svgCache.clear();
    svgCache.set(key, res);
    return res;
  } catch (err) {
    // Mermaid may leave a temporary DOM node behind on parse errors; remove it cleanly.
    if (typeof document !== 'undefined') {
      document.getElementById(`d${id}`)?.remove();
      document.getElementById(id)?.remove();
    }
    const msg = err instanceof Error ? err.message : String(err);
    const res: MermaidResult = { error: msg.split('\n')[0] || 'Could not render Mermaid diagram' };
    if (svgCache.size >= CACHE_MAX) svgCache.clear();
    svgCache.set(key, res);
    return res;
  }
}
