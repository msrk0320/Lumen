export const BYTES_PER_GIB = 1024 * 1024 * 1024;

export type VramTone = 'ok' | 'warn' | 'hot';

export function bytesToGib(bytes: number): number {
  return bytes > 0 ? bytes / BYTES_PER_GIB : 0;
}

export function vramFraction(usedBytes: number | null, totalBytes: number): number {
  if (usedBytes == null || totalBytes <= 0) return 0;
  return Math.min(1, Math.max(0, usedBytes / totalBytes));
}

export function vramToneFor(fraction: number): VramTone {
  if (fraction >= 0.9) return 'hot';
  if (fraction >= 0.75) return 'warn';
  return 'ok';
}
