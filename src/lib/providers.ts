import type { ModelInfo, ProviderKind, ProviderProfile, Settings } from './types';

export interface ProviderPreset {
  id: string;
  name: string;
  kind: ProviderKind;
  mode: 'managed' | 'external';
  category: 'local' | 'cloud';
  defaultUrl: string;
  needsKey: boolean;
  keyUrl?: string;
  placeholder?: string;
  badge?: string;
  note: string;
}

export const PROVIDER_PRESETS: ProviderPreset[] = [
  {
    id: 'local',
    name: 'Local llama.cpp',
    kind: 'llamacpp',
    mode: 'managed',
    category: 'local',
    defaultUrl: 'http://127.0.0.1:8080',
    needsKey: false,
    badge: 'Private GGUF',
    note: 'Run downloaded .gguf files directly on your PC.',
  },
  {
    id: 'ollama',
    name: 'Ollama',
    kind: 'ollama',
    mode: 'external',
    category: 'local',
    defaultUrl: 'http://127.0.0.1:11434',
    needsKey: false,
    badge: 'Local app',
    note: 'Connect to Ollama running on this PC or LAN.',
  },
  {
    id: 'lmstudio',
    name: 'LM Studio',
    kind: 'lmstudio',
    mode: 'external',
    category: 'local',
    defaultUrl: 'http://127.0.0.1:1234',
    needsKey: false,
    badge: 'Local app',
    note: 'Connect to LM Studio local server.',
  },
  {
    id: 'llamacpp-http',
    name: 'llama.cpp Server',
    kind: 'llamacpp',
    mode: 'external',
    category: 'local',
    defaultUrl: 'http://127.0.0.1:8080',
    needsKey: false,
    badge: 'Local HTTP',
    note: 'Connect to an already-running llama-server HTTP endpoint.',
  },
  {
    id: 'gemini',
    name: 'Google Gemini',
    kind: 'gemini',
    mode: 'external',
    category: 'cloud',
    defaultUrl: 'https://generativelanguage.googleapis.com/v1beta/openai',
    needsKey: true,
    keyUrl: 'https://aistudio.google.com/apikey',
    placeholder: 'AIza...',
    badge: 'Free tier',
    note: 'Generous free tier with Gemini 2.5 Flash & Pro.',
  },
  {
    id: 'groq',
    name: 'Groq',
    kind: 'groq',
    mode: 'external',
    category: 'cloud',
    defaultUrl: 'https://api.groq.com/openai',
    needsKey: true,
    keyUrl: 'https://console.groq.com/keys',
    placeholder: 'gsk_...',
    badge: 'Fast & free tier',
    note: 'Ultra-fast Llama & Qwen models with free daily quota.',
  },
  {
    id: 'openrouter',
    name: 'OpenRouter',
    kind: 'openrouter',
    mode: 'external',
    category: 'cloud',
    defaultUrl: 'https://openrouter.ai/api',
    needsKey: true,
    keyUrl: 'https://openrouter.ai/keys',
    placeholder: 'sk-or-...',
    badge: 'Free models',
    note: 'Access dozens of free (:free) and paid models with one key.',
  },
  {
    id: 'openai',
    name: 'OpenAI',
    kind: 'openai',
    mode: 'external',
    category: 'cloud',
    defaultUrl: 'https://api.openai.com',
    needsKey: true,
    keyUrl: 'https://platform.openai.com/api-keys',
    placeholder: 'sk-...',
    badge: 'Paid API',
    note: 'Official GPT & o-series models using your OpenAI API balance.',
  },
  {
    id: 'anthropic',
    name: 'Anthropic',
    kind: 'anthropic',
    mode: 'external',
    category: 'cloud',
    defaultUrl: 'https://api.anthropic.com',
    needsKey: true,
    keyUrl: 'https://console.anthropic.com/settings/keys',
    placeholder: 'sk-ant-...',
    badge: 'Claude API',
    note: 'Official Claude models via Anthropic OpenAI-compatible API.',
  },
  {
    id: 'custom',
    name: 'Custom API',
    kind: 'custom',
    mode: 'external',
    category: 'cloud',
    defaultUrl: '',
    needsKey: false,
    placeholder: 'sk-...',
    badge: 'OpenAI-compat',
    note: 'Any OpenAI-compatible server (DeepSeek, Together, vLLM, etc.).',
  },
];

export function presetById(id: string): ProviderPreset | undefined {
  return PROVIDER_PRESETS.find((p) => p.id === id);
}

export function inferPresetIdFromUrl(url: string): string {
  const low = url.trim().toLowerCase();
  if (low.includes('generativelanguage.googleapis.com')) return 'gemini';
  if (low.includes('api.groq.com')) return 'groq';
  if (low.includes('openrouter.ai')) return 'openrouter';
  if (low.includes('api.openai.com')) return 'openai';
  if (low.includes('api.anthropic.com')) return 'anthropic';
  if (low.includes(':11434') || low.includes('ollama')) return 'ollama';
  if (low.includes(':1234') || low.includes('lmstudio')) return 'lmstudio';
  if (low.includes('127.0.0.1:8080') || low.includes('localhost:8080')) return 'llamacpp-http';
  return 'custom';
}

export function createProfileFromPreset(
  presetId: string,
  existing: ProviderProfile[],
  overrides: Partial<ProviderProfile> = {},
): ProviderProfile {
  const preset = presetById(presetId) ?? PROVIDER_PRESETS[PROVIDER_PRESETS.length - 1];
  let id = overrides.id ?? preset.id;
  if (id !== 'local' && existing.some((p) => p.id === id)) {
    let n = 2;
    while (existing.some((p) => p.id === `${preset.id}-${n}`)) n++;
    id = `${preset.id}-${n}`;
  }
  return {
    id,
    name: overrides.name ?? preset.name,
    kind: overrides.kind ?? preset.kind,
    mode: overrides.mode ?? preset.mode,
    baseUrl: overrides.baseUrl ?? preset.defaultUrl,
    apiKey: overrides.apiKey ?? '',
    enabled: overrides.enabled ?? true,
    models: overrides.models ?? [],
  };
}

/** Updates one provider profile by id or appends it without mutating other profiles. */
export function upsertProvider(providers: ProviderProfile[], next: ProviderProfile): ProviderProfile[] {
  const idx = providers.findIndex((p) => p.id === next.id);
  if (idx < 0) return [...providers, next];
  return providers.map((p, i) => (i === idx ? next : p));
}

export function updateProviderById(
  providers: ProviderProfile[],
  id: string,
  patch: Partial<ProviderProfile>,
): ProviderProfile[] {
  return providers.map((p) => (p.id === id ? { ...p, ...patch } : p));
}

export function removeProviderById(providers: ProviderProfile[], id: string): ProviderProfile[] {
  if (id === 'local') return providers;
  return providers.filter((p) => p.id !== id);
}

export function providerModelsFor(provider: ProviderProfile, localCatalog: ModelInfo[]): ModelInfo[] {
  if (provider.mode === 'managed') {
    return localCatalog.map((m) => (m.providerId ? m : { ...m, providerId: provider.id }));
  }
  return provider.models.map((m) => (m.providerId ? m : { ...m, providerId: provider.id }));
}

export function groupedEnabledModels(
  settings: Settings | null,
  localCatalog: ModelInfo[],
): { provider: ProviderProfile; models: ModelInfo[] }[] {
  const providers = settings?.providers ?? [];
  if (!providers.length) {
    return localCatalog.length
      ? [{
          provider: {
            id: 'local',
            name: 'Local llama.cpp',
            kind: 'llamacpp',
            mode: 'managed',
            baseUrl: 'http://127.0.0.1:8080',
            apiKey: '',
            enabled: true,
            models: [],
          },
          models: localCatalog,
        }]
      : [];
  }
  return providers
    .filter((p) => p.enabled)
    .map((p) => ({ provider: p, models: providerModelsFor(p, localCatalog) }));
}

export function allAvailableModels(settings: Settings | null, localCatalog: ModelInfo[]): ModelInfo[] {
  return groupedEnabledModels(settings, localCatalog).flatMap((g) => g.models);
}

export function findModelInfo(
  settings: Settings | null,
  localCatalog: ModelInfo[],
  providerId: string,
  modelId: string,
): ModelInfo | undefined {
  if (!modelId) return undefined;
  const providers = settings?.providers ?? [];
  if (providerId) {
    const p = providers.find((x) => x.id === providerId);
    if (p) {
      const hit = providerModelsFor(p, localCatalog).find((m) => m.id === modelId);
      if (hit) return hit;
    }
  }
  for (const p of providers) {
    const hit = providerModelsFor(p, localCatalog).find((m) => m.id === modelId);
    if (hit) return hit;
  }
  return localCatalog.find((m) => m.id === modelId);
}
