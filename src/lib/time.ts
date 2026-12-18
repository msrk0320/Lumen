// Small formatting helpers shared by the UI.

export function dayGroup(ts: number, now = Date.now()): string {
  const d = new Date(ts);
  const today = new Date(now);
  today.setHours(0, 0, 0, 0);
  const diffDays = Math.floor((today.getTime() - new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime()) / 86_400_000);
  if (diffDays <= 0) return 'Today';
  if (diffDays === 1) return 'Yesterday';
  if (diffDays < 7) return 'Previous 7 days';
  if (diffDays < 30) return 'Previous 30 days';
  return d.toLocaleDateString(undefined, { month: 'long', year: 'numeric' });
}

export function fmtDuration(ms: number): string {
  if (ms < 1000) return `${Math.max(0, Math.round(ms))} ms`;
  const s = ms / 1000;
  if (s < 60) return `${s < 10 ? s.toFixed(1) : Math.round(s)} s`;
  const m = Math.floor(s / 60);
  return `${m} min ${Math.round(s % 60)} s`;
}

export function fmtTokens(n: number): string {
  if (n >= 10_000) return `${Math.round(n / 1000)}K`;
  if (n >= 1000) return `${(n / 1000).toFixed(1)}K`;
  return `${n}`;
}

export function fmtChars(n: number): string {
  const safe = Math.max(0, Math.round(n));
  if (safe >= 10_000) return `${Math.round(safe / 1000)}K chars`;
  if (safe >= 1000) return `${(safe / 1000).toFixed(1)}K chars`;
  return `${safe} chars`;
}

export function estimateTokensFromChars(chars: number): number {
  return Math.max(0, Math.round(chars / 4));
}

export function attachmentEstimate(
  kind: 'text' | 'image',
  textLength: number | null | undefined,
  sizeBytes: number,
): string {
  if (kind === 'text' && textLength != null) {
    return `${fmtChars(textLength)} · ~${fmtTokens(estimateTokensFromChars(textLength))} tok`;
  }
  return fmtBytes(sizeBytes);
}

export function fmtBytes(n: number): string {
  if (n >= 1_048_576) return `${(n / 1_048_576).toFixed(1)} MB`;
  if (n >= 1024) return `${Math.round(n / 1024)} KB`;
  return `${n} B`;
}

export function greeting(now = new Date()): string {
  const h = now.getHours();
  if (h < 5) return 'Up late';
  if (h < 12) return 'Good morning';
  if (h < 17) return 'Good afternoon';
  return 'Good evening';
}
