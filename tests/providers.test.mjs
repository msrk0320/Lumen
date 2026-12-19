import test from 'node:test';
import assert from 'node:assert/strict';
import {
  allAvailableModels,
  createProfileFromPreset,
  findModelInfo,
  groupedEnabledModels,
  inferPresetIdFromUrl,
  removeProviderById,
  updateProviderById,
  upsertProvider,
} from '../src/lib/providers.ts';

test('inferPresetIdFromUrl recognizes local and cloud endpoints', () => {
  assert.equal(inferPresetIdFromUrl('http://127.0.0.1:11434'), 'ollama');
  assert.equal(inferPresetIdFromUrl('http://127.0.0.1:1234'), 'lmstudio');
  assert.equal(inferPresetIdFromUrl('http://127.0.0.1:8080'), 'llamacpp-http');
  assert.equal(inferPresetIdFromUrl('https://generativelanguage.googleapis.com/v1beta/openai'), 'gemini');
  assert.equal(inferPresetIdFromUrl('https://api.groq.com/openai'), 'groq');
  assert.equal(inferPresetIdFromUrl('https://openrouter.ai/api'), 'openrouter');
  assert.equal(inferPresetIdFromUrl('https://api.openai.com'), 'openai');
  assert.equal(inferPresetIdFromUrl('https://api.anthropic.com'), 'anthropic');
  assert.equal(inferPresetIdFromUrl('https://api.deepseek.com'), 'custom');
});

test('upsert and update preserve sibling provider URLs and API keys', () => {
  const local = createProfileFromPreset('local', []);
  const gemini = createProfileFromPreset('gemini', [local], { apiKey: 'AIza-secret' });
  const groq = createProfileFromPreset('groq', [local, gemini], { apiKey: 'gsk-secret' });
  let list = upsertProvider([local], gemini);
  list = upsertProvider(list, groq);

  const updated = updateProviderById(list, 'groq', { apiKey: 'gsk-new', enabled: false });
  assert.equal(updated.find((p) => p.id === 'gemini')?.apiKey, 'AIza-secret');
  assert.equal(updated.find((p) => p.id === 'gemini')?.baseUrl, 'https://generativelanguage.googleapis.com/v1beta/openai');
  assert.equal(updated.find((p) => p.id === 'groq')?.apiKey, 'gsk-new');
  assert.equal(updated.find((p) => p.id === 'groq')?.enabled, false);

  // Removing local is a no-op; removing groq leaves gemini untouched.
  assert.equal(removeProviderById(updated, 'local').length, 3);
  const afterDel = removeProviderById(updated, 'groq');
  assert.equal(afterDel.length, 2);
  assert.equal(afterDel[1].id, 'gemini');
});

test('groupedEnabledModels and findModelInfo separate identical model IDs across providers', () => {
  const localCatalog = [
    { id: 'qwen3:8b', name: 'Qwen3 8B GGUF', alias: 'qwen3', caption: 'GGUF', kind: 'gguf', bat: '', batArgs: [], genTps: 40, promptTps: 200, vram: '5 GB', effortStyle: 'thinking' },
  ];
  const local = createProfileFromPreset('local', []);
  const ollama = createProfileFromPreset('ollama', [local], {
    models: [
      { id: 'qwen3:8b', name: 'Qwen3 8B Ollama', alias: 'qwen3:8b', caption: 'Ollama', providerId: 'ollama', kind: 'remote', bat: '', batArgs: [], genTps: 0, promptTps: 0, vram: '', effortStyle: 'thinking' },
    ],
  });
  const disabledGroq = createProfileFromPreset('groq', [local, ollama], {
    enabled: false,
    models: [
      { id: 'llama-3.3-70b', name: 'Llama 3.3 70B', alias: 'llama-3.3-70b', caption: 'Groq', providerId: 'groq', kind: 'remote', bat: '', batArgs: [], genTps: 0, promptTps: 0, vram: '', effortStyle: 'none' },
    ],
  });
  const settings = {
    userName: '',
    instructions: '',
    theme: 'light',
    animatedBackground: true,
    defaultProvider: 'local',
    defaultModel: 'qwen3:8b',
    providers: [local, ollama, disabledGroq],
    defaultEffort: 'auto',
    autoStartServer: true,
    idleStopMinutes: 15,
    stopServerOnQuit: true,
    quickEntryShortcut: 'Ctrl+Alt+Space',
    sendWithEnter: true,
    fontSize: 15,
    maxToolSteps: 25,
    temperature: null,
    closeToTray: false,
    closeBehavior: 'ask',
    backendMode: 'managed',
    apiBaseUrl: 'http://127.0.0.1:8080',
    apiKey: '',
    llamaServerPath: '',
    llamaExtraArgs: '',
    modelsDir: '',
    serverLogPath: '',
  };

  const groups = groupedEnabledModels(settings, localCatalog);
  assert.equal(groups.length, 2);
  assert.equal(allAvailableModels(settings, localCatalog).length, 2);
  assert.equal(findModelInfo(settings, localCatalog, 'local', 'qwen3:8b')?.name, 'Qwen3 8B GGUF');
  assert.equal(findModelInfo(settings, localCatalog, 'ollama', 'qwen3:8b')?.name, 'Qwen3 8B Ollama');
});
