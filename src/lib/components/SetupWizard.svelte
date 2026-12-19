<script lang="ts">
  // 1-click guided setup for brand-new users:
  // - 'local': detects GPU/RAM, downloads official llama.cpp runtime + starter GGUF model
  // - 'cloud': free-tier cloud presets (Google Gemini, Groq, OpenRouter) with key paste
  import { openUrl } from '@tauri-apps/plugin-opener';
  import { fade, scale } from 'svelte/transition';
  import { cubicOut } from 'svelte/easing';
  import { api, errText, events } from '$lib/api';
  import { createProfileFromPreset, upsertProvider } from '$lib/providers';
  import { app } from '$lib/state.svelte';
  import type { HardwareInfo, SetupProgress, StarterModel } from '$lib/types';
  import Icon from './Icon.svelte';
  import Segmented from './Segmented.svelte';

  interface Props {
    initialTab?: 'local' | 'cloud';
    hasEngine?: boolean;
    onclose: () => void;
  }
  let { initialTab = 'local', hasEngine = false, onclose }: Props = $props();

  const CLOUD_PROVIDERS = [
    {
      id: 'gemini',
      name: 'Google Gemini',
      badge: 'Free tier',
      url: 'https://generativelanguage.googleapis.com/v1beta/openai',
      keyUrl: 'https://aistudio.google.com/apikey',
      placeholder: 'AIza...',
      note: 'Generous free tier with Gemini 2.5 Flash & Pro.',
    },
    {
      id: 'groq',
      name: 'Groq',
      badge: 'Fast & free tier',
      url: 'https://api.groq.com/openai',
      keyUrl: 'https://console.groq.com/keys',
      placeholder: 'gsk_...',
      note: 'Ultra-fast Llama & Qwen models with free daily quota.',
    },
    {
      id: 'openrouter',
      name: 'OpenRouter',
      badge: 'Free models',
      url: 'https://openrouter.ai/api',
      keyUrl: 'https://openrouter.ai/keys',
      placeholder: 'sk-or-...',
      note: 'Access dozens of free (:free) and paid models with one key.',
    },
    {
      id: 'openai',
      name: 'OpenAI',
      badge: 'Paid API',
      url: 'https://api.openai.com',
      keyUrl: 'https://platform.openai.com/api-keys',
      placeholder: 'sk-...',
      note: 'Official GPT models using your OpenAI API balance.',
    },
    {
      id: 'anthropic',
      name: 'Anthropic',
      badge: 'Claude API',
      url: 'https://api.anthropic.com',
      keyUrl: 'https://console.anthropic.com/settings/keys',
      placeholder: 'sk-ant-...',
      note: 'Claude Sonnet, Haiku & Opus using your Anthropic API key.',
    },
  ];

  let tab = $state<'local' | 'cloud'>('local');
  let hw = $state<HardwareInfo | null>(null);
  let starters = $state<StarterModel[]>([]);
  let runtime = $state<'vulkan' | 'cuda' | 'cpu'>('vulkan');
  let selectedModel = $state('qwen3-4b');
  let downloading = $state(false);
  let progress = $state<SetupProgress | null>(null);
  let error = $state('');

  let cloudId = $state('gemini');
  let apiKey = $state('');
  let connectingCloud = $state(false);

  const cloudProvider = $derived(CLOUD_PROVIDERS.find((p) => p.id === cloudId) ?? CLOUD_PROVIDERS[0]);

  $effect(() => {
    tab = initialTab;
  });

  $effect(() => {
    Promise.all([api.getHardwareInfo(), api.listStarterModels()])
      .then(([h, s]) => {
        hw = h;
        starters = s;
        runtime = h.recommendedRuntime;
        selectedModel = h.recommendedModel;
      })
      .catch(() => {});

    const un = events.setupProgress((p) => {
      progress = p;
    });
    return () => {
      un.then((f) => f());
    };
  });

  function onkeydown(e: KeyboardEvent) {
    if (e.key === 'Escape' && !downloading && !connectingCloud) {
      e.preventDefault();
      e.stopPropagation();
      onclose();
    }
  }

  function fmtMb(bytes: number): string {
    if (bytes >= 1024 * 1024 * 1024) return `${(bytes / (1024 * 1024 * 1024)).toFixed(2)} GB`;
    return `${Math.round(bytes / (1024 * 1024))} MB`;
  }

  async function startLocalSetup() {
    if (downloading) return;
    downloading = true;
    error = '';
    progress = { stage: 'runtime', label: 'Starting setup…', downloadedBytes: 0, totalBytes: null, percent: null };
    try {
      const models = await api.setupLocalAi(runtime, selectedModel);
      app.catalog = models;
      const fresh = await api.getSettings();
      app.settings = fresh;
      app.toast('Local AI is ready — type anything to start chatting!', 'ok', 4000);
      onclose();
    } catch (err) {
      const msg = errText(err);
      if (!/cancel/i.test(msg)) error = msg;
    } finally {
      downloading = false;
    }
  }

  async function cancelDownload() {
    await api.cancelSetup();
    downloading = false;
    progress = null;
  }

  async function connectCloud() {
    if (connectingCloud || !app.settings) return;
    const key = apiKey.trim();
    if (!key) {
      error = `Paste your ${cloudProvider.name} API key first.`;
      return;
    }
    connectingCloud = true;
    error = '';
    try {
      const existing = app.settings.providers.find((p) => p.id === cloudProvider.id);
      const profile = existing
        ? { ...existing, baseUrl: cloudProvider.url, apiKey: key, enabled: true }
        : createProfileFromPreset(cloudProvider.id, app.settings.providers, {
            name: cloudProvider.name,
            baseUrl: cloudProvider.url,
            apiKey: key,
            enabled: true,
          });
      const providers = upsertProvider(app.settings.providers, profile);
      await app.saveSettings({ providers, defaultProvider: profile.id });
      const updated = await app.refreshProvider(profile.id);
      const models = updated?.providers.find((p) => p.id === profile.id)?.models ?? [];
      if (models.length) {
        await app.saveSettings({ defaultProvider: profile.id, defaultModel: models[0].id });
        app.toast(`Connected to ${cloudProvider.name} (${models.length} models)`, 'ok', 3500);
        onclose();
      } else {
        error = `${cloudProvider.name} connected, but returned no models for this key.`;
      }
    } catch (err) {
      error = errText(err);
    } finally {
      connectingCloud = false;
    }
  }
</script>

<svelte:window {onkeydown} />

<div
  class="backdrop"
  role="presentation"
  transition:fade={{ duration: 150 }}
  onclick={(e) => e.target === e.currentTarget && !downloading && !connectingCloud && onclose()}
>
  <div
    class="modal glass-strong"
    role="dialog"
    aria-modal="true"
    aria-labelledby="setup-title"
    tabindex="-1"
    transition:scale={{ start: 0.96, duration: 180, easing: cubicOut }}
  >
    <header>
      <div>
        <h2 id="setup-title">Quick AI Setup</h2>
        <p class="sub">Run privately on your PC with zero tools pre-installed, or connect a free cloud key.</p>
      </div>
      <Segmented
        size="sm"
        options={[
          { value: 'local', label: 'Local AI (Private)' },
          { value: 'cloud', label: 'Cloud Free Tier' },
        ]}
        value={tab}
        onchange={(v) => {
          if (!downloading && !connectingCloud) {
            tab = v;
            error = '';
          }
        }}
      />
    </header>

    {#if tab === 'local'}
      {#if hw}
        <div class="hw">
          <Icon name="cpu" size={14} />
          <span>
            {#if hw.gpuName}
              Detected <strong>{hw.gpuName}</strong>{hw.vramGb ? ` (${hw.vramGb} GB VRAM)` : ''} · {hw.ramGb} GB RAM
            {:else}
              Detected <strong>{hw.ramGb} GB RAM</strong> (CPU / integrated graphics)
            {/if}
          </span>
        </div>
      {/if}

      {#if !hasEngine}
        <div class="sec">
          <div class="lbl">1. AI Engine (downloaded once into Lumen's folder)</div>
          <div class="engines">
            <button class="eng" class:on={runtime === 'vulkan'} type="button" disabled={downloading} onclick={() => (runtime = 'vulkan')}>
              <strong>GPU — Universal (Recommended)</strong>
              <span>~37 MB · Works on NVIDIA, AMD & Intel</span>
            </button>
            <button class="eng" class:on={runtime === 'cuda'} type="button" disabled={downloading} onclick={() => (runtime = 'cuda')}>
              <strong>NVIDIA CUDA (Max speed)</strong>
              <span>~730 MB · Fastest on GeForce RTX</span>
            </button>
            <button class="eng" class:on={runtime === 'cpu'} type="button" disabled={downloading} onclick={() => (runtime = 'cpu')}>
              <strong>CPU Only</strong>
              <span>~25 MB · Works on any PC</span>
            </button>
          </div>
        </div>
      {/if}

      <div class="sec">
        <div class="lbl">{hasEngine ? 'Choose a starter model to download' : '2. Pick a starter model'}</div>
        <div class="models">
          {#each starters as m (m.id)}
            <button
              class="mcard"
              class:on={selectedModel === m.id}
              type="button"
              disabled={downloading}
              onclick={() => (selectedModel = m.id)}
            >
              <div class="mtop">
                <strong>{m.name}</strong>
                {#if hw?.recommendedModel === m.id}
                  <span class="rec">Recommended</span>
                {/if}
                <span class="sz tnum">{m.sizeGb.toFixed(1)} GB</span>
              </div>
              <span class="mcap">{m.caption}</span>
            </button>
          {/each}
        </div>
      </div>

      {#if downloading && progress}
        <div class="prog">
          <div class="p-row">
            <span>{progress.label}</span>
            <span class="tnum">
              {#if progress.totalBytes}
                {fmtMb(progress.downloadedBytes)} / {fmtMb(progress.totalBytes)}
                {#if progress.percent != null}({Math.round(progress.percent)}%){/if}
              {:else if progress.downloadedBytes > 0}
                {fmtMb(progress.downloadedBytes)}
              {/if}
            </span>
          </div>
          <div class="track">
            <div class="fill" style:width="{progress.percent ?? 15}%"></div>
          </div>
        </div>
      {/if}

      {#if error}
        <p class="err">{error}</p>
      {/if}

      <footer>
        {#if downloading}
          <button class="btn btn-glass sm" type="button" onclick={cancelDownload}>Cancel download</button>
        {:else}
          <button class="btn btn-ghost sm" type="button" onclick={onclose}>Close</button>
          <button class="btn btn-ink" type="button" onclick={startLocalSetup}>
            <Icon name="download" size={15} />
            Download & Start Chatting
          </button>
        {/if}
      </footer>
    {:else}
      <div class="sec">
        <div class="lbl">1. Choose a provider (no local GPU needed)</div>
        <div class="clouds">
          {#each CLOUD_PROVIDERS as p (p.id)}
            <button
              class="mcard"
              class:on={cloudId === p.id}
              type="button"
              disabled={connectingCloud}
              onclick={() => {
                cloudId = p.id;
                error = '';
              }}
            >
              <div class="mtop">
                <strong>{p.name}</strong>
                <span class="rec">{p.badge}</span>
              </div>
              <span class="mcap">{p.note}</span>
            </button>
          {/each}
        </div>
      </div>

      <div class="sec">
        <div class="key-head">
          <span class="lbl">2. Paste your {cloudProvider.name} API key</span>
          <button class="link-btn" type="button" onclick={() => openUrl(cloudProvider.keyUrl)}>
            Get a free key <Icon name="external-link" size={12} />
          </button>
        </div>
        <input
          class="field"
          type="password"
          bind:value={apiKey}
          placeholder={cloudProvider.placeholder}
          onkeydown={(e) => e.key === 'Enter' && connectCloud()}
        />
      </div>

      {#if error}
        <p class="err">{error}</p>
      {/if}

      <footer>
        <button class="btn btn-ghost sm" type="button" disabled={connectingCloud} onclick={onclose}>Close</button>
        <button class="btn btn-ink" type="button" disabled={connectingCloud} onclick={connectCloud}>
          <Icon name={connectingCloud ? 'loader-circle' : 'zap'} size={15} />
          {connectingCloud ? 'Connecting…' : `Connect ${cloudProvider.name}`}
        </button>
      </footer>
    {/if}
  </div>
</div>

<style>
  .backdrop {
    position: fixed;
    inset: 0;
    z-index: 90;
    display: grid;
    place-items: center;
    padding: 20px;
    background: rgba(12, 12, 14, 0.44);
    backdrop-filter: blur(6px);
  }
  .modal {
    width: 100%;
    max-width: 620px;
    max-height: 90vh;
    overflow-y: auto;
    padding: 22px 24px 18px;
    border-radius: var(--radius-xl);
    box-shadow: var(--glass-rim), var(--glass-shadow);
  }
  header {
    display: flex;
    flex-wrap: wrap;
    align-items: flex-start;
    justify-content: space-between;
    gap: 12px;
  }
  h2 {
    margin: 0;
    font-size: 18px;
    font-weight: 750;
    letter-spacing: -0.02em;
    color: var(--ink);
  }
  .sub {
    margin: 4px 0 0;
    font-size: 12.5px;
    color: var(--ink-2);
  }
  .hw {
    display: flex;
    align-items: center;
    gap: 8px;
    margin-top: 14px;
    padding: 8px 12px;
    border-radius: var(--radius-sm);
    font-size: 12.5px;
    color: var(--ink-2);
    background: var(--glass-flat);
    box-shadow: inset 0 0 0 1px var(--line);
  }
  .sec {
    margin-top: 16px;
  }
  .lbl {
    font-size: 12.5px;
    font-weight: 650;
    color: var(--ink-2);
    margin-bottom: 8px;
  }
  .engines {
    display: grid;
    grid-template-columns: repeat(3, minmax(0, 1fr));
    gap: 8px;
  }
  .eng,
  .mcard {
    display: flex;
    flex-direction: column;
    gap: 3px;
    padding: 10px 12px;
    border-radius: var(--radius-md);
    text-align: left;
    background: var(--glass-flat);
    box-shadow: inset 0 0 0 1px var(--line);
    transition: background 0.16s, box-shadow 0.16s, transform 0.14s var(--ease-out);
  }
  .eng:hover:not(:disabled),
  .mcard:hover:not(:disabled) {
    background: var(--glass-strong);
    box-shadow: inset 0 0 0 1px var(--line-strong);
  }
  .eng.on,
  .mcard.on {
    background: linear-gradient(var(--ember-soft), var(--ember-soft)), var(--glass-flat);
    box-shadow: inset 0 0 0 1.5px var(--ember), 0 0 0 3px var(--ember-soft);
  }
  .eng strong,
  .mtop strong {
    font-size: 13px;
    font-weight: 650;
    color: var(--ink);
  }
  .eng span,
  .mcap {
    font-size: 11.5px;
    line-height: 1.35;
    color: var(--ink-3);
  }
  .models,
  .clouds {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: 8px;
  }
  .mtop {
    display: flex;
    align-items: center;
    gap: 6px;
  }
  .rec {
    padding: 1px 6px;
    border-radius: 999px;
    font-size: 10.5px;
    font-weight: 650;
    color: var(--ember-text);
    background: var(--ember-soft);
  }
  .sz {
    margin-left: auto;
    font-size: 11.5px;
    font-weight: 600;
    color: var(--ink-3);
  }
  .key-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    margin-bottom: 6px;
  }
  .key-head .lbl {
    margin: 0;
  }
  .link-btn {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    font-size: 12px;
    font-weight: 650;
    color: var(--ember-text);
  }
  .field {
    width: 100%;
    padding: 9px 12px;
    border: 0;
    border-radius: var(--radius-sm);
    font: 13px var(--mono);
    color: var(--ink);
    background: var(--glass-flat);
    box-shadow: inset 0 0 0 1px var(--line);
  }
  .field:focus {
    outline: none;
    box-shadow: inset 0 0 0 1.5px var(--ember);
  }
  .prog {
    margin-top: 14px;
    padding: 10px 12px;
    border-radius: var(--radius-md);
    background: var(--glass-flat);
    box-shadow: inset 0 0 0 1px var(--line);
  }
  .p-row {
    display: flex;
    justify-content: space-between;
    gap: 8px;
    font-size: 12px;
    font-weight: 600;
    color: var(--ink-2);
    margin-bottom: 6px;
  }
  .track {
    height: 6px;
    border-radius: 999px;
    background: var(--track);
    overflow: hidden;
  }
  .fill {
    height: 100%;
    border-radius: inherit;
    background: var(--ember);
    transition: width 0.2s linear;
  }
  .err {
    margin: 12px 0 0;
    font-size: 12.5px;
    color: var(--red);
  }
  footer {
    display: flex;
    justify-content: flex-end;
    align-items: center;
    gap: 8px;
    margin-top: 18px;
  }
</style>
