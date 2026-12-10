import { app } from '$lib/state.svelte';
import type { Settings } from '$lib/types';

/** JS transitions ignore the CSS reduced-motion rule, so durations go through here. */
export const ms = (n: number): number =>
  typeof matchMedia === 'function' && matchMedia('(prefers-reduced-motion: reduce)').matches ? 0 : n;

/** Saves a settings patch and says whether it stuck (saveSettings toasts its own errors and returns nothing). */
export async function saveVerified(patch: Partial<Settings>): Promise<boolean> {
  await app.saveSettings(patch);
  const s = app.settings;
  return !!s && (Object.keys(patch) as (keyof Settings)[]).every((k) => s[k] === patch[k]);
}
