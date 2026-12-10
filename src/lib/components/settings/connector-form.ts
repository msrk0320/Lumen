// Pure helpers for the connector form: text <-> config. No runtime imports, so it runs under plain node.
import type { McpServerConfig } from '../../types';

export type Kind = 'command' | 'url';

export interface FormValues {
  kind: Kind;
  command: string;
  args: string;
  env: string;
  cwd: string;
  timeout: string;
  url: string;
  headers: string;
}

export type FormErrors = Partial<Record<'command' | 'url' | 'env' | 'headers' | 'timeout', string>>;

const unquote = (v: string) => (/^(["']).*\1$/.test(v) && v.length >= 2 ? v.slice(1, -1) : v);

/** "KEY=VALUE" (or "Name: value") per line. Blank lines and #comments are skipped. */
export function parsePairs(text: string, sep: '=' | ':'): { value: Record<string, string>; error?: string } {
  const value: Record<string, string> = {};
  const lines = text.split(/\r?\n/);
  for (let i = 0; i < lines.length; i++) {
    const line = lines[i].trim();
    if (!line || line.startsWith('#')) continue;
    const at = line.indexOf(sep);
    const key = at > 0 ? line.slice(0, at).trim() : '';
    if (!key) return { value, error: `Line ${i + 1}: expected ${sep === '=' ? 'KEY=VALUE' : 'Name: value'}.` };
    value[key] = unquote(line.slice(at + 1).trim());
  }
  return { value };
}

export const parseArgs = (text: string): string[] =>
  text.split(/\r?\n/).map((l) => l.trim()).filter(Boolean);

export const pairsToText = (o: Record<string, string>, sep: '=' | ':'): string =>
  Object.entries(o).map(([k, v]) => (sep === '=' ? `${k}=${v}` : `${k}: ${v}`)).join('\n');

export function formFromConfig(c: McpServerConfig): FormValues {
  return {
    kind: c.command || !c.url ? 'command' : 'url',
    command: c.command ?? '',
    args: (c.args ?? []).join('\n'),
    env: pairsToText(c.env ?? {}, '='),
    cwd: c.cwd ?? '',
    timeout: c.timeoutMs ? String(c.timeoutMs / 1000) : '',
    url: c.url ?? '',
    headers: pairsToText(c.headers ?? {}, ':'),
  };
}

/** `base` carries what the form does not edit (enabled, toolPolicies, an odd transport type). */
export function configFromForm(f: FormValues, base?: McpServerConfig): { config?: McpServerConfig; errors: FormErrors } {
  const errors: FormErrors = {};

  let timeoutMs: number | null = null;
  if (f.timeout.trim()) {
    const sec = Number(f.timeout);
    if (!Number.isFinite(sec) || sec <= 0 || sec > 86400) errors.timeout = 'Use a number of seconds above 0.';
    else timeoutMs = Math.round(sec * 1000);
  }

  const config: McpServerConfig = {
    command: null, args: [], env: {}, cwd: null, type: null, url: null, headers: {},
    enabled: base?.enabled ?? true, timeoutMs, toolPolicies: base?.toolPolicies ?? {},
  };

  if (f.kind === 'command') {
    if (!f.command.trim()) errors.command = 'Required.';
    const env = parsePairs(f.env, '=');
    if (env.error) errors.env = env.error;
    config.command = f.command.trim();
    config.args = parseArgs(f.args);
    config.env = env.value;
    config.cwd = f.cwd.trim() || null;
    config.type = 'stdio';
  } else {
    let ok = false;
    try {
      ok = /^https?:$/.test(new URL(f.url.trim()).protocol);
    } catch {
      /* not a URL */
    }
    if (!ok) errors.url = 'Enter a full http:// or https:// address.';
    const headers = parsePairs(f.headers, ':');
    if (headers.error) errors.headers = headers.error;
    config.url = f.url.trim();
    config.headers = headers.value;
    config.type = base?.type && base.type !== 'stdio' ? base.type : 'http';
  }
  return Object.keys(errors).length ? { errors } : { config, errors };
}

/** One-line summary of a config: the command line, or the URL. */
export function summarize(c: McpServerConfig): string {
  if (!c.command) return c.url ?? '';
  const q = (s: string) => (/\s/.test(s) ? `"${s}"` : s);
  return [c.command, ...(c.args ?? [])].map(q).join(' ');
}
