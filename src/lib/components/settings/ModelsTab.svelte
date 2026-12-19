<script lang="ts">
  import { open as openDialog } from '@tauri-apps/plugin-dialog';
  import { openUrl } from '@tauri-apps/plugin-opener';
  import { untrack } from 'svelte';
  import { fade, slide } from 'svelte/transition';
  import { cubicOut } from 'svelte/easing';
  import { api, errText } from '$lib/api';
  import {
    PROVIDER_PRESETS,
    createProfileFromPreset,
    inferPresetIdFromUrl,
    presetById,
    providerModelsFor,
    removeProviderById,
    updateProviderById,
    upsertProvider,
  } from '$lib/providers';
  import { app } from '$lib/state.svelte';
  import type { DetectedEnvironment, Effort, ModelInfo, ProviderProfile, Settings } from '$lib/types';
  import Icon from '../Icon.svelte';
  import Segmented from '../Segmented.svelte';
  import Toggle from '../Toggle.svelte';
  import PageHeader from './PageHeader.svelte';
  import Card from './Card.svelte';
  import Row from './Row.svelte';
  import Slider from './Slider.svelte';
  import Stepper from './Stepper.svelte';
  import { ms } from './util';

  const loadSetupWizard = () => import('../SetupWizard.svelte');

  let { settings }: { settings: Settings } = $props();

  const CTX_OPTIONS = [
    { value: '8192', label: '8K' },
    { value: '32768', label: '32K' },
    { value: '65536', label: '64K' },
    { value: '131072', label: '128K' },
  ];
  const HW_OPTIONS = [
    { value: '99', label: 'GPU (Fastest)' },
    { value: '20', label: 'Balanced' },
    { value: '0', label: 'CPU Only' },
  ];
  const EFFORTS: { value: Effort; label: string }[] = [
    { value: 'auto', label: 'Auto' },
    { value: 'off', label: 'Off' },
    { value: 'low', label: 'Low' },
    { value: 'high', label: 'High' },
    { value: 'max', label: 'Max' },
  ];
  const EFFORT_TEXT: Record<Effort, string> = {
    auto: 'The model decides how long to think.',
    off: 'Answers straight away, with no thinking.',
    low: 'A short think. Fast, fine for most questions.',
    high: 'A long think. Slower, better on hard problems.',
    max: 'Thinks as long as it can. Slowest, for the hardest problems.',
  };

  const IDLE_PRESETS = [0, 5, 10, 15, 30, 60];
  const idleLabel = (m: number) => (m === 0 ? 'Never' : m === 60 ? '1h' : `${m}m`);
  const idleOptions = $derived(
    (IDLE_PRESETS.includes(settings.idleStopMinutes) ? IDLE_PRESETS : [...IDLE_PRESETS, settings.idleStopMinutes].sort((a, b) => a - b)).map((m) => ({
      value: String(m),
      label: idleLabel(m),
    })),
  );

  const providers = $derived(settings.providers ?? []);
  let selectedId = $state(untrack(() => settings.defaultProvider || settings.providers?.[0]?.id || 'local'));
  const selectedProvider = $derived(
    providers.find((p) => p.id === selectedId) ?? providers.find((p) => p.id === settings.defaultProvider) ?? providers[0],
  );
  const selectedModels = $derived(selectedProvider ? providerModelsFor(selectedProvider, app.catalog) : []);
  const selectedPreset = $derived(selectedProvider ? presetById(selectedProvider.kind === 'llamacpp' && selectedProvider.mode === 'external' ? 'llamacpp-http' : selectedProvider.kind) : undefined);
  const isExternal = $derived(selectedProvider?.mode === 'external');

  let draftName = $state('');
  let draftUrl = $state('');
  let draftKey = $state('');
  let showKey = $state(false);
  let manualModelId = $state('');

  // Keep input drafts aligned whenever the user selects a different provider profile.
  $effect(() => {
    const p = selectedProvider;
    if (!p) return;
    draftName = p.name;
    draftUrl = p.baseUrl;
    draftKey = p.apiKey;
    showKey = false;
  });

  const maxGen = $derived(Math.max(1, ...selectedModels.map((m) => m.genTps)));
  const maxPrompt = $derived(Math.max(1, ...selectedModels.map((m) => m.promptTps)));
  const speed = (n: number) => (n > 0 ? String(Math.round(n)) : '–');
  const hasThinkingOnly = $derived(app.allModels.some((m) => m.effortStyle === 'thinking'));

  const overriding = $derived(settings.temperature !== null);
  let temp = $derived(settings.temperature ?? 0.7);

  let llamaPath = $derived(settings.llamaServerPath);
  let extraArgs = $derived(settings.llamaExtraArgs);
  let modelsDir = $derived(settings.modelsDir);
  let scanning = $state(false);
  let refreshingId = $state<string | null>(null);
  let detecting = $state(false);
  let detected = $state<DetectedEnvironment | null>(null);
  let showAdvanced = $state(false);
  let showAddMenu = $state(false);
  let setupTab = $state<'local' | 'cloud' | null>(null);

  const availablePresets = $derived(
    PROVIDER_PRESETS.filter((preset) => preset.id !== 'local' && (preset.id === 'custom' || !providers.some((p) => p.id === preset.id))),
  );

  const ctxChoice = $derived.by(() => {
    const m = extraArgs.match(/(?:^|\s)(?:-c|--ctx-size)\s+(\d+)/);
    const val = m ? m[1] : '32768';
    return CTX_OPTIONS.some((o) => o.value === val) ? val : '32768';
  });
  const hwChoice = $derived.by(() => {
    const m = extraArgs.match(/(?:^|\s)(?:-ngl|--n-gpu-layers)\s+(\d+)/);
    const n = m ? Number(m[1]) : 99;
    return n === 0 ? '0' : n <= 25 ? '20' : '99';
  });

  function replaceFlag(args: string, flagRe: RegExp, replacement: string): string {
    const cleaned = args.replace(flagRe, ' ').replace(/\s+/g, ' ').trim();
    return cleaned ? `${cleaned} ${replacement}` : replacement;
  }

  async function setCtxChoice(val: string) {
    const next = replaceFlag(extraArgs, /(?:^|\s)(?:-c|--ctx-size)\s+\d+/g, `-c ${val}`);
    extraArgs = next;
    await app.saveSettings({ llamaExtraArgs: next });
  }

  async function setHwChoice(val: string) {
    const next = replaceFlag(extraArgs, /(?:^|\s)(?:-ngl|--n-gpu-layers)\s+\d+/g, `-ngl ${val}`);
    extraArgs = next;
    await app.saveSettings({ llamaExtraArgs: next });
  }

  async function saveProviderPatch(id: string, patch: Partial<ProviderProfile>, extraSettings: Partial<Settings> = {}) {
    const nextProviders = updateProviderById(providers, id, patch);
    await app.saveSettings({ ...extraSettings, providers: nextProviders });
  }

  async function addProviderPreset(presetId: string) {
    const profile = createProfileFromPreset(presetId, providers);
    const nextProviders = upsertProvider(providers, profile);
    showAddMenu = false;
    selectedId = profile.id;
    await app.saveSettings({ providers: nextProviders });
  }

  async function toggleProviderEnabled(e: MouseEvent, p: ProviderProfile) {
    e.stopPropagation();
    const enabled = !p.enabled;
    await saveProviderPatch(p.id, { enabled });
  }

  async function deleteProvider(e: MouseEvent, id: string) {
    e.stopPropagation();
    if (id === 'local') return;
    const nextProviders = removeProviderById(providers, id);
    const nextDefault = settings.defaultProvider === id ? 'local' : settings.defaultProvider;
    if (selectedId === id) selectedId = nextDefault;
    await app.saveSettings({ providers: nextProviders, defaultProvider: nextDefault });
  }

  async function setDefaultProvider(id: string) {
    const p = providers.find((x) => x.id === id);
    if (!p) return;
    const models = providerModelsFor(p, app.catalog);
    const nextModel = models.some((m) => m.id === settings.defaultModel) ? settings.defaultModel : (models[0]?.id ?? '');
    await saveProviderPatch(id, { enabled: true }, { defaultProvider: id, defaultModel: nextModel });
  }

  async function autoDetect() {
    detecting = true;
    try {
      detected = await api.detectEnvironment();
      if (detected.llamaServerPath && !llamaPath.trim()) {
        llamaPath = detected.llamaServerPath;
        await app.saveSettings({ llamaServerPath: detected.llamaServerPath });
      }
      if (!detected.endpoints.length && !detected.ggufFolders.length) {
        app.toast('No running AI apps or GGUF folders found automatically.', 'info', 4000);
      } else {
        const parts: string[] = [];
        if (detected.endpoints.length) parts.push(detected.endpoints.map((e) => e.name).join(', '));
        if (detected.ggufFolders.length) parts.push(`${detected.ggufFolders.length} model folder(s)`);
        app.toast(`Detected: ${parts.join(' · ')}`, 'ok', 3500);
      }
    } catch (err) {
      app.fail(err);
    } finally {
      detecting = false;
    }
  }

  async function connectDetected(name: string, url: string) {
    const presetId = inferPresetIdFromUrl(url);
    const existing = providers.find((p) => p.id === presetId || p.baseUrl === url);
    const profile = existing
      ? { ...existing, baseUrl: url, enabled: true }
      : createProfileFromPreset(presetId, providers, { name, baseUrl: url, enabled: true });
    const nextProviders = upsertProvider(providers, profile);
    selectedId = profile.id;
    await app.saveSettings({ providers: nextProviders });
    await refreshProvider(profile.id);
  }

  async function scanDetectedFolder(folder: string) {
    modelsDir = folder;
    selectedId = 'local';
    await saveProviderPatch('local', { enabled: true }, { modelsDir: folder });
    await scanFolder(folder);
  }

  async function commitExternalFields() {
    if (!selectedProvider || selectedProvider.mode !== 'external') return;
    const name = draftName.trim() || selectedProvider.name;
    const baseUrl = draftUrl.trim();
    if (name === selectedProvider.name && baseUrl === selectedProvider.baseUrl && draftKey === selectedProvider.apiKey) {
      return;
    }
    await saveProviderPatch(selectedProvider.id, { name, baseUrl, apiKey: draftKey });
  }

  async function refreshProvider(id = selectedProvider?.id) {
    if (!id || refreshingId) return;
    refreshingId = id;
    try {
      await commitExternalFields();
      const updated = await app.refreshProvider(id);
      const models = updated?.providers.find((p) => p.id === id)?.models ?? [];
      app.toast(`Loaded ${models.length} model${models.length === 1 ? '' : 's'}`, 'ok', 2800);
    } catch (err) {
      app.toast(`Connection failed: ${errText(err)}`, 'error', 6000);
    } finally {
      refreshingId = null;
    }
  }

  async function addManualModel() {
    if (!selectedProvider || selectedProvider.mode !== 'external') return;
    const id = manualModelId.trim();
    if (!id) return;
    manualModelId = '';
    const entry: ModelInfo = {
      id,
      name: id,
      alias: id,
      caption: selectedProvider.name,
      providerId: selectedProvider.id,
      kind: 'remote',
      bat: '',
      batArgs: [],
      genTps: 0,
      promptTps: 0,
      vram: '',
      effortStyle: 'none',
    };
    const nextModels = [...selectedProvider.models.filter((m) => m.id !== id), entry];
    const extra: Partial<Settings> = settings.defaultModel ? {} : { defaultProvider: selectedProvider.id, defaultModel: id };
    await saveProviderPatch(selectedProvider.id, { models: nextModels, enabled: true }, extra);
  }

  async function removeExternalModel(e: MouseEvent, modelId: string) {
    e.stopPropagation();
    if (!selectedProvider || selectedProvider.mode !== 'external') return;
    const nextModels = selectedProvider.models.filter((m) => m.id !== modelId);
    const extra: Partial<Settings> =
      settings.defaultProvider === selectedProvider.id && settings.defaultModel === modelId
        ? { defaultModel: nextModels[0]?.id ?? '' }
        : {};
    await saveProviderPatch(selectedProvider.id, { models: nextModels }, extra);
  }

  async function pickLlamaExe() {
    const picked = await openDialog({
      title: 'Select llama-server.exe',
      filters: [{ name: 'Executable', extensions: ['exe'] }],
    });
    if (typeof picked === 'string') {
      llamaPath = picked;
      await app.saveSettings({ llamaServerPath: picked });
    }
  }

  async function pickAndScanFolder() {
    const picked = await openDialog({ title: 'Select folder with .gguf models', directory: true });
    if (typeof picked === 'string') {
      modelsDir = picked;
      await app.saveSettings({ modelsDir: picked });
      await scanFolder(picked);
    }
  }

  async function scanFolder(dir = modelsDir) {
    if (!dir.trim()) return;
    scanning = true;
    try {
      const models = await api.scanGgufFolder(dir.trim());
      app.catalog = models;
      if (models.length && !settings.defaultModel) {
        await app.saveSettings({ defaultProvider: 'local', defaultModel: models[0].id });
      }
      const ggufCount = models.filter((m) => m.kind === 'gguf').length;
      app.toast(`Scanned ${ggufCount} GGUF model${ggufCount === 1 ? '' : 's'}`, 'ok', 3000);
    } catch (err) {
      app.fail(err);
    } finally {
      scanning = false;
    }
  }

  async function addBatLauncher() {
    const picked = await openDialog({
      title: 'Select a .bat model launcher script',
      filters: [{ name: 'Batch script', extensions: ['bat', 'cmd'] }],
    });
    if (typeof picked !== 'string') return;
    const file = picked.split(/[\\/]/).pop() ?? 'model';
    const name = file.replace(/\.(bat|cmd)$/i, '').replace(/^Start[-_]?/i, '') || file;
    const id = name.toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-|-$/g, '') || `model-${Date.now()}`;
    const entry: ModelInfo = {
      id,
      name,
      alias: id,
      caption: 'Custom .bat launcher',
      providerId: 'local',
      kind: 'bat',
      bat: picked,
      batArgs: [],
      ggufPath: '',
      mmprojPath: '',
      genTps: 0,
      promptTps: 0,
      vram: '',
      effortStyle: 'thinking',
    };
    const next = [...app.catalog.filter((m) => m.id !== id), entry];
    app.catalog = await api.saveModels(next);
    if (!settings.defaultModel) await app.saveSettings({ defaultProvider: 'local', defaultModel: id });
    app.toast(`Added ${name}`, 'ok', 2500);
  }

  async function removeLocalModel(e: MouseEvent, id: string) {
    e.stopPropagation();
    const next = app.catalog.filter((m) => m.id !== id);
    app.catalog = await api.saveModels(next);
    if (settings.defaultProvider === 'local' && settings.defaultModel === id) {
      await app.saveSettings({ defaultModel: next[0]?.id ?? '' });
    }
  }

  async function pickDefaultModel(providerId: string, modelId: string) {
    await saveProviderPatch(providerId, { enabled: true }, { defaultProvider: providerId, defaultModel: modelId });
  }
</script>

<PageHeader title="Models & server" description="Save multiple local apps and cloud APIs side by side, and switch providers per chat." />

<div class="stack">
  <Card title="Providers" hint="Each provider keeps its own URL, API key, and model list.">
    <Row title="Saved AI providers" hint="Select a provider to configure it, toggle it in the composer, or add a new one.">
      <div class="conn-actions">
        <button class="btn btn-glass sm" type="button" disabled={detecting} onclick={autoDetect}>
          <Icon name="search" size={13} />
          {detecting ? 'Checking…' : 'Find AI on this PC'}
        </button>
        <button class="btn btn-ink sm" type="button" onclick={() => (showAddMenu = !showAddMenu)}>
          <Icon name={showAddMenu ? 'x' : 'plus'} size={13} />
          {showAddMenu ? 'Close' : 'Add provider'}
        </button>
      </div>
    </Row>

    {#if showAddMenu}
      <div class="add-strip" transition:slide={{ duration: ms(180), easing: cubicOut }}>
        <span class="det-lbl">Add a provider profile:</span>
        <div class="presets">
          {#each availablePresets as preset (preset.id)}
            <button class="chip" type="button" onclick={() => addProviderPreset(preset.id)}>
              <Icon name="plus" size={11} />
              {preset.name}
            </button>
          {/each}
        </div>
      </div>
    {/if}

    {#if detected && (detected.endpoints.length || detected.ggufFolders.length)}
      <div class="detected" transition:slide={{ duration: ms(200), easing: cubicOut }}>
        <span class="det-lbl">Found on your PC:</span>
        <div class="presets">
          {#each detected.endpoints as ep (ep.id)}
            <button class="chip found" type="button" onclick={() => connectDetected(ep.name, ep.url)}>
              <span class="dot ready"></span>
              {ep.name} ({ep.models.length})
            </button>
          {/each}
          {#each detected.ggufFolders as f (f.path)}
            <button class="chip found" type="button" onclick={() => scanDetectedFolder(f.path)}>
              <Icon name="folder-open" size={12} />
              {f.path.split(/[\\/]/).pop()} ({f.count})
            </button>
          {/each}
        </div>
      </div>
    {/if}

    <div class="prov-grid">
      {#each providers as p (p.id)}
        {@const active = selectedProvider?.id === p.id}
        {@const isDef = settings.defaultProvider === p.id}
        {@const count = providerModelsFor(p, app.catalog).length}
        <div
          class="prov-card"
          class:active
          class:disabled={!p.enabled}
          role="button"
          tabindex="0"
          aria-pressed={active}
          onclick={() => (selectedId = p.id)}
          onkeydown={(e) => (e.key === 'Enter' || e.key === ' ') && (selectedId = p.id)}
        >
          <div class="prov-top">
            <span class="dot {p.enabled ? (p.mode === 'managed' ? (app.server.state === 'ready' ? 'ready' : '') : count > 0 ? 'ready' : '') : ''}"></span>
            <span class="prov-title">{p.name}</span>
            {#if isDef}
              <span class="def-badge">Default</span>
            {/if}
            {#if p.id !== 'local'}
              <button class="del" type="button" aria-label="Remove {p.name}" onclick={(e) => deleteProvider(e, p.id)}>
                <Icon name="x" size={12} />
              </button>
            {/if}
          </div>
          <div class="prov-sub">
            <span>{p.mode === 'managed' ? 'Local GGUF / .bat' : p.baseUrl ? p.baseUrl.replace(/^https?:\/\//, '').split('/')[0] : 'URL not set'}</span>
            <span class="tnum">{count} model{count === 1 ? '' : 's'}</span>
          </div>
          <div class="prov-foot">
            {#if p.mode === 'external' && p.apiKey.trim()}
              <span class="key-pill"><Icon name="check" size={10} /> Key saved</span>
            {:else if p.mode === 'external'}
              <span class="key-pill muted">{presetById(p.kind)?.needsKey ? 'Needs key' : 'No key'}</span>
            {:else}
              <span class="key-pill">{app.server.state === 'ready' ? 'Server ready' : 'On-demand'}</span>
            {/if}
            <button
              class="vis-btn"
              type="button"
              title={p.enabled ? 'Hide from composer' : 'Show in composer'}
              onclick={(e) => toggleProviderEnabled(e, p)}
            >
              {p.enabled ? 'Enabled' : 'Hidden'}
            </button>
          </div>
        </div>
      {/each}
    </div>

    {#if selectedProvider}
      <div class="prov-detail">
        <div class="detail-head">
          <div>
            <strong>{selectedProvider.name}</strong>
            <span class="detail-kind">{selectedProvider.mode === 'managed' ? 'Local llama-server' : selectedProvider.kind}</span>
          </div>
          {#if settings.defaultProvider !== selectedProvider.id}
            <button class="btn btn-glass sm" type="button" onclick={() => setDefaultProvider(selectedProvider.id)}>
              Set as default provider
            </button>
          {/if}
        </div>

        {#if isExternal}
          <Row stack title="Profile name" hint="Shown in the chat model switcher.">
            <input
              class="field"
              type="text"
              bind:value={draftName}
              placeholder="Provider name"
              onblur={commitExternalFields}
            />
          </Row>
          <Row stack title="Provider API URL" hint="Any OpenAI-compatible base URL (for example http://127.0.0.1:11434 or https://api.openai.com).">
            <div class="field-row">
              <input
                class="field"
                type="text"
                bind:value={draftUrl}
                placeholder={selectedPreset?.defaultUrl || 'https://api.example.com'}
                onblur={commitExternalFields}
              />
              <button
                class="btn btn-ink sm"
                type="button"
                disabled={refreshingId === selectedProvider.id || !draftUrl.trim()}
                onclick={() => refreshProvider(selectedProvider.id)}
              >
                <Icon name="refresh-cw" size={14} />
                {refreshingId === selectedProvider.id ? 'Checking…' : 'Load models'}
              </button>
            </div>
          </Row>
          <Row stack title="API key" hint="Stored only on this provider profile. Leave blank for Ollama, LM Studio, or local servers.">
            {#snippet below()}
              {#if selectedPreset?.keyUrl}
                <div class="key-link-row">
                  <button class="link-btn" type="button" onclick={() => openUrl(selectedPreset.keyUrl!)}>
                    Get {selectedProvider.name} API key <Icon name="external-link" size={12} />
                  </button>
                </div>
              {/if}
            {/snippet}
            <div class="field-row">
              <input
                class="field"
                type={showKey ? 'text' : 'password'}
                bind:value={draftKey}
                placeholder={selectedPreset?.placeholder || 'sk-...'}
                onblur={commitExternalFields}
              />
              <button class="btn btn-glass sm" type="button" onclick={() => (showKey = !showKey)}>
                <Icon name="eye" size={13} />
                {showKey ? 'Hide' : 'Show'}
              </button>
            </div>
          </Row>
          <Row stack title="Add a model ID manually" hint="Optional: add a model name directly if your endpoint doesn't expose /v1/models.">
            <div class="field-row">
              <input
                class="field"
                type="text"
                bind:value={manualModelId}
                placeholder="e.g. claude-sonnet-4-20250514 or deepseek-chat"
                onkeydown={(e) => e.key === 'Enter' && addManualModel()}
              />
              <button class="btn btn-glass sm" type="button" disabled={!manualModelId.trim()} onclick={addManualModel}>
                + Add model
              </button>
            </div>
          </Row>
        {:else}
          <Row stack title="Models folder (.gguf)" hint="Choose the folder where you downloaded your AI model files.">
            <div class="field-row">
              <input
                class="field"
                type="text"
                bind:value={modelsDir}
                placeholder="Select a folder containing .gguf files"
                onblur={() => app.saveSettings({ modelsDir: modelsDir.trim() })}
              />
              <button class="btn btn-glass sm" type="button" onclick={pickAndScanFolder}>Browse</button>
              <button class="btn btn-ink sm" type="button" disabled={scanning || !modelsDir.trim()} onclick={() => scanFolder()}>
                {scanning ? 'Scanning…' : 'Scan'}
              </button>
              <button class="btn btn-glass sm" type="button" onclick={() => (setupTab = 'local')}>
                <Icon name="download" size={13} /> Get model
              </button>
            </div>
          </Row>
          <Row title="Conversation memory" hint="How much of a long chat the AI can remember at once. Larger uses more GPU memory.">
            <Segmented size="sm" options={CTX_OPTIONS} value={ctxChoice} onchange={setCtxChoice} />
          </Row>
          <Row title="Hardware speed" hint="Use GPU for fastest replies. Switch to Balanced or CPU Only if a big model doesn't fit.">
            <Segmented size="sm" options={HW_OPTIONS} value={hwChoice} onchange={setHwChoice} />
          </Row>
          <div class="adv-toggle">
            <button class="btn btn-ghost sm" type="button" onclick={() => (showAdvanced = !showAdvanced)}>
              <Icon name={showAdvanced ? 'chevron-down' : 'chevron-right'} size={14} />
              Advanced options (llama-server path, custom flags, .bat scripts)
            </button>
          </div>
          {#if showAdvanced}
            <div class="adv-box" transition:slide={{ duration: ms(220), easing: cubicOut }}>
              <Row stack title="llama-server.exe" hint="Leave blank to auto-detect on PATH or next to Lumen.">
                <div class="field-row">
                  <input
                    class="field"
                    type="text"
                    bind:value={llamaPath}
                    placeholder="Auto-detect llama-server.exe"
                    onblur={() => app.saveSettings({ llamaServerPath: llamaPath.trim() })}
                  />
                  <button class="btn btn-glass sm" type="button" onclick={pickLlamaExe}>Browse</button>
                </div>
              </Row>
              <Row stack title="Extra llama-server flags" hint="Raw command-line flags for .gguf models (not used for .bat scripts).">
                <div class="field-row">
                  <input
                    class="field"
                    type="text"
                    bind:value={extraArgs}
                    placeholder="-ngl 99 -c 32768 --jinja"
                    onblur={() => app.saveSettings({ llamaExtraArgs: extraArgs.trim() })}
                  />
                  <button class="btn btn-glass sm" type="button" onclick={addBatLauncher}>+ Add .bat</button>
                </div>
              </Row>
            </div>
          {/if}
        {/if}
      </div>
    {/if}
  </Card>

  <Card
    title={selectedProvider ? `Models in ${selectedProvider.name}` : 'Default model'}
    hint="Click any model to make it your default for new chats. You can still switch provider & model per chat in the composer."
  >
    {#if selectedModels.length === 0}
      <p class="empty">
        {#if isExternal}
          No models loaded for {selectedProvider?.name} yet. Enter your URL/key above and click <strong>Load models</strong> (or add a model ID manually).
        {:else}
          No local models configured yet. Pick a <strong>GGUF models folder</strong> above or click <strong>+ Add .bat</strong> to add a launcher script.
        {/if}
      </p>
    {:else}
      <div class="models">
        {#each selectedModels as m (m.id)}
          {@const on = settings.defaultProvider === selectedProvider?.id && settings.defaultModel === m.id}
          {@const live = !isExternal && app.server.modelId === m.id ? app.server.state : null}
          <div
            class="model"
            class:on
            role="button"
            tabindex="0"
            aria-pressed={on}
            onclick={() => selectedProvider && pickDefaultModel(selectedProvider.id, m.id)}
            onkeydown={(e) => (e.key === 'Enter' || e.key === ' ') && selectedProvider && pickDefaultModel(selectedProvider.id, m.id)}
          >
            <span class="head">
              <span class="name">{m.name}</span>
              {#if live === 'ready'}
                <span class="run"><i class="dot ready"></i>Running</span>
              {:else if live === 'starting'}
                <span class="run"><i class="dot busy"></i>Starting</span>
              {/if}
              <button
                class="del"
                type="button"
                aria-label="Remove {m.name}"
                onclick={(e) => (isExternal ? removeExternalModel(e, m.id) : removeLocalModel(e, m.id))}
              >
                <Icon name="x" size={13} />
              </button>
              <span class="tick" aria-hidden="true">
                <Icon name="check" size={13} stroke={3} />
              </span>
            </span>
            <span class="cap">{m.id !== m.name ? `${m.id} · ` : ''}{m.caption}</span>
            {#if m.genTps > 0 || m.promptTps > 0}
              <span class="meters">
                <span class="meter">
                  <span class="lbl">Writes</span>
                  <span class="bar"><i style:--w={m.genTps / maxGen}></i></span>
                  <span class="num tnum">{speed(m.genTps)}<small>tok/s</small></span>
                </span>
                <span class="meter">
                  <span class="lbl">Reads</span>
                  <span class="bar"><i style:--w={m.promptTps / maxPrompt}></i></span>
                  <span class="num tnum">{speed(m.promptTps)}<small>tok/s</small></span>
                </span>
              </span>
            {/if}
            {#if m.vram}<span class="vram">{m.vram}</span>{/if}
          </div>
        {/each}
      </div>
    {/if}
  </Card>

  <Card title="Thinking">
    <Row
      stack
      title="Default effort"
      hint="Effort is how long the model thinks before it answers. More effort is slower but better on hard problems. Each chat can override it."
    >
      <div class="effort">
        <Segmented options={EFFORTS} value={settings.defaultEffort} onchange={(defaultEffort) => app.saveSettings({ defaultEffort })} />
      </div>
      {#key settings.defaultEffort}
        <p class="effort-text" in:fade={{ duration: ms(160) }}>
          {EFFORT_TEXT[settings.defaultEffort]}
        </p>
      {/key}
      {#if hasThinkingOnly}
        <p class="fine">Qwen3.6 and Gemma only have thinking on or off: Low, High and Max all turn it on.</p>
      {/if}
    </Row>
  </Card>

  <Card title="Server">
    <Row title="Start the server when you send" hint="If no model is running, Lumen starts the default one first. The first reply waits while it loads.">
      <Toggle label="Start the server when you send" checked={settings.autoStartServer} onchange={(autoStartServer) => app.saveSettings({ autoStartServer })} />
    </Row>

    <Row title="Stop after idle time" hint="Frees the GPU after this many minutes without activity. The next message starts it again.">
      <Segmented
        size="sm"
        options={idleOptions}
        value={String(settings.idleStopMinutes)}
        onchange={(v) => app.saveSettings({ idleStopMinutes: Number(v) })}
      />
    </Row>

    <Row title="Stop the server when Lumen quits" hint="Leave it on unless you share the server with another app.">
      <Toggle label="Stop the server when Lumen quits" checked={settings.stopServerOnQuit} onchange={(stopServerOnQuit) => app.saveSettings({ stopServerOnQuit })} />
    </Row>
  </Card>

  <Card title="Replies">
    <Row title="Max tool steps per reply" hint="How many rounds of thinking and tool calls one reply may take before Lumen stops it. A guard against loops.">
      <Stepper label="Max tool steps per reply" value={settings.maxToolSteps} min={1} max={100} onchange={(maxToolSteps) => app.saveSettings({ maxToolSteps })} />
    </Row>

    <Row
      title="Temperature"
      hint="Higher is more varied, lower is more predictable. The sampling in each .bat file was tuned for its model, so Model default is usually best."
    >
      <span class="state" class:muted={!overriding}>{overriding ? 'Override' : 'Model default'}</span>
      <Toggle
        label="Override temperature"
        checked={overriding}
        onchange={(on) => app.saveSettings({ temperature: on ? temp : null })}
      />
      {#snippet below()}
        {#if overriding}
          <div class="temp" transition:slide={{ duration: ms(260), easing: cubicOut }}>
            <span class="end tnum">0</span>
            <Slider
              value={temp}
              min={0}
              max={2}
              step={0.05}
              label="Temperature"
              oninput={(v) => (temp = v)}
              onchange={(temperature) => app.saveSettings({ temperature })}
            />
            <span class="end tnum">2</span>
            <span class="read tnum">{temp.toFixed(2)}</span>
          </div>
        {/if}
      {/snippet}
    </Row>
  </Card>
</div>

{#if setupTab}
  {#await loadSetupWizard() then { default: SetupWizard }}
    <SetupWizard initialTab={setupTab} hasEngine={!!llamaPath.trim()} onclose={() => (setupTab = null)} />
  {/await}
{/if}

<style>
  .stack {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 16px;
  }
  .presets {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 6px;
    margin-bottom: 6px;
  }
  .conn-actions {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
  }
  .add-strip,
  .detected {
    display: flex;
    flex-direction: column;
    gap: 6px;
    padding: 10px 0 4px;
    border-top: 1px solid var(--line);
  }
  .det-lbl {
    font-size: 12px;
    font-weight: 600;
    color: var(--ink-2);
  }
  .prov-grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(210px, 1fr));
    gap: 10px;
    padding: 10px 0 12px;
  }
  .prov-card {
    display: flex;
    flex-direction: column;
    gap: 6px;
    padding: 11px 13px;
    border-radius: var(--radius-md);
    cursor: pointer;
    background: var(--glass-flat);
    box-shadow: inset 0 0 0 1px var(--line);
    transition: background 0.2s, box-shadow 0.2s, opacity 0.2s;
  }
  .prov-card:hover {
    background: var(--glass-strong);
    box-shadow: inset 0 0 0 1px var(--line-strong);
  }
  .prov-card.active {
    background: linear-gradient(var(--ember-soft), var(--ember-soft)), var(--glass-flat);
    box-shadow: inset 0 0 0 1.5px var(--ember), 0 0 0 3px var(--ember-soft);
  }
  .prov-card.disabled {
    opacity: 0.62;
  }
  .prov-top {
    display: flex;
    align-items: center;
    gap: 7px;
    min-height: 22px;
  }
  .prov-title {
    font-size: 13.5px;
    font-weight: 650;
    color: var(--ink);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .def-badge {
    margin-left: auto;
    padding: 1px 7px;
    border-radius: 999px;
    font-size: 10.5px;
    font-weight: 650;
    color: var(--ember-text);
    background: var(--ember-soft);
  }
  .prov-top .del {
    margin-left: auto;
  }
  .def-badge + .del {
    margin-left: 2px;
  }
  .prov-sub {
    display: flex;
    justify-content: space-between;
    gap: 8px;
    font-size: 11.5px;
    color: var(--ink-3);
  }
  .prov-sub span:first-child {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .prov-foot {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    margin-top: 2px;
  }
  .key-pill {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    font-size: 11px;
    font-weight: 600;
    color: var(--green);
  }
  .key-pill.muted {
    color: var(--ink-3);
  }
  .vis-btn {
    padding: 2px 8px;
    border-radius: 999px;
    font-size: 11px;
    font-weight: 600;
    color: var(--ink-2);
    background: var(--hover);
  }
  .vis-btn:hover {
    color: var(--ink);
  }
  .prov-detail {
    padding-top: 10px;
    border-top: 1px solid var(--line);
  }
  .detail-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    margin-bottom: 4px;
  }
  .detail-head strong {
    font-size: 14px;
    font-weight: 700;
    color: var(--ink);
  }
  .detail-kind {
    margin-left: 8px;
    padding: 1px 7px;
    border-radius: 999px;
    font-size: 11px;
    font-weight: 600;
    color: var(--ink-3);
    background: var(--hover);
  }
  .key-link-row {
    margin-top: 6px;
  }
  .link-btn {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    font-size: 12px;
    font-weight: 650;
    color: var(--ember-text);
  }
  .adv-toggle {
    padding: 8px 0 4px;
  }
  .adv-box {
    padding-top: 4px;
    border-top: 1px dashed var(--line);
  }
  .chip {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    padding: 4px 10px;
    border-radius: 999px;
    font-size: 12px;
    font-weight: 600;
    color: var(--ink-2);
    background: var(--glass-flat);
    box-shadow: inset 0 0 0 1px var(--line);
    transition: background 0.18s, box-shadow 0.18s, color 0.18s;
  }
  .chip.found {
    color: var(--ink);
    box-shadow: inset 0 0 0 1px var(--ember-line);
  }
  .chip:hover {
    background: var(--glass-strong);
    color: var(--ink);
  }
  .field-row {
    display: flex;
    gap: 8px;
    align-items: center;
  }
  .field {
    flex: 1;
    min-width: 0;
    padding: 8px 11px;
    border: 0;
    border-radius: var(--radius-sm);
    font: 12.5px var(--mono);
    color: var(--ink);
    background: var(--glass-flat);
    box-shadow: inset 0 0 0 1px var(--line);
  }
  .field:focus {
    outline: none;
    box-shadow: inset 0 0 0 1.5px var(--ember);
  }
  .del {
    display: grid;
    place-items: center;
    width: 22px;
    height: 22px;
    border-radius: 50%;
    color: var(--ink-3);
    opacity: 0;
    transition: opacity 0.16s, background 0.16s, color 0.16s;
  }
  .prov-card:hover .del,
  .model:hover .del,
  .del:focus-visible {
    opacity: 1;
  }
  .del:hover {
    color: var(--red);
    background: var(--red-soft);
  }
  .empty {
    margin: 0;
    padding: 18px 0;
    font-size: 13px;
    color: var(--ink-3);
  }

  .models {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(260px, 1fr));
    gap: 12px;
    padding: 14px 0 18px;
  }
  .model {
    position: relative;
    display: flex;
    flex-direction: column;
    gap: 3px;
    padding: 14px 16px 13px;
    border-radius: var(--radius-md);
    text-align: left;
    cursor: pointer;
    background: var(--glass-flat);
    box-shadow: inset 0 0 0 1px var(--line);
    transition: box-shadow 0.28s var(--ease-out), background 0.28s, transform 0.22s var(--ease-out);
  }
  .model:hover {
    background: var(--glass-strong);
    box-shadow: inset 0 0 0 1px var(--line-strong);
  }
  .model:active {
    transform: scale(0.985);
  }
  .model.on,
  .model.on:hover {
    background: linear-gradient(var(--ember-soft), var(--ember-soft)), var(--glass-flat);
    box-shadow: inset 0 0 0 1.5px var(--ember), 0 0 0 4px var(--ember-soft);
  }
  .head {
    display: flex;
    align-items: center;
    gap: 8px;
    min-height: 22px;
  }
  .name {
    font-size: 14.5px;
    font-weight: 650;
    letter-spacing: -0.005em;
    color: var(--ink);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .run {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    padding: 1px 8px 1px 6px;
    border-radius: 999px;
    font-size: 11.5px;
    font-weight: 600;
    color: var(--ink-2);
    background: var(--hover);
  }
  .tick {
    display: grid;
    place-items: center;
    width: 20px;
    height: 20px;
    margin-left: auto;
    border-radius: 50%;
    color: #fff;
    background: var(--ember);
    transform: scale(0);
    transition: transform 0.4s var(--ease-spring);
  }
  .on .tick {
    transform: scale(1);
  }
  .cap {
    font-size: 12.5px;
    color: var(--ink-3);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .meters {
    display: grid;
    gap: 5px;
    margin-top: 10px;
  }
  .meter {
    display: grid;
    grid-template-columns: 44px minmax(0, 1fr) 82px;
    align-items: center;
    gap: 10px;
    font-size: 12px;
  }
  .lbl {
    color: var(--ink-3);
    font-weight: 550;
  }
  .bar {
    height: 5px;
    border-radius: 999px;
    background: var(--track);
    overflow: hidden;
  }
  .bar i {
    display: block;
    width: 100%;
    height: 100%;
    border-radius: inherit;
    background: var(--ink-2);
    transform-origin: left;
    transform: scaleX(var(--w));
    animation: grow 0.7s var(--ease-out) both;
  }
  .on .bar i {
    background: var(--ember);
  }
  @keyframes grow {
    from {
      transform: scaleX(0);
    }
  }
  .num {
    text-align: right;
    font-weight: 650;
    color: var(--ink);
  }
  .num small {
    margin-left: 3px;
    font-weight: 500;
    color: var(--ink-3);
  }
  .vram {
    margin-top: 8px;
    font-size: 11.5px;
    font-weight: 600;
    color: var(--ink-3);
  }

  .effort {
    max-width: 360px;
  }
  .effort-text {
    margin: 0;
    font-size: 13px;
    color: var(--ink-2);
  }
  .fine {
    margin: -4px 0 0;
    font-size: 12px;
    color: var(--ink-3);
  }

  .state {
    font-size: 12.5px;
    font-weight: 600;
    color: var(--ember-text);
  }
  .state.muted {
    color: var(--ink-3);
  }
  .temp {
    display: grid;
    grid-template-columns: auto minmax(0, 1fr) auto 48px;
    align-items: center;
    gap: 12px;
    padding-top: 12px;
  }
  .end {
    font-size: 12px;
    font-weight: 600;
    color: var(--ink-4);
  }
  .read {
    text-align: right;
    font-size: 13px;
    font-weight: 650;
    color: var(--ink-2);
  }
</style>
