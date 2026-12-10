<script lang="ts">
  // Settings screen: a vertical tab list with a sliding highlight, and the tab's page on the right.
  // Reads and writes the global `app` store; needs no props.
  import { fly } from 'svelte/transition';
  import { cubicOut } from 'svelte/easing';
  import { tick } from 'svelte';
  import { app, type SettingsTab } from '$lib/state.svelte';
  import Icon from '../Icon.svelte';
  import GeneralTab from './GeneralTab.svelte';
  import ModelsTab from './ModelsTab.svelte';
  import ConnectorsTab from './ConnectorsTab.svelte';
  import ShortcutsTab from './ShortcutsTab.svelte';
  import AboutTab from './AboutTab.svelte';
  import { ms } from './util';

  const TABS: { id: SettingsTab; label: string; icon: string }[] = [
    { id: 'general', label: 'General', icon: 'sliders-horizontal' },
    { id: 'models', label: 'Models & server', icon: 'cpu' },
    { id: 'connectors', label: 'Connectors', icon: 'plug' },
    { id: 'shortcuts', label: 'Shortcuts', icon: 'keyboard' },
    { id: 'about', label: 'About', icon: 'info' },
  ];

  const index = $derived(Math.max(0, TABS.findIndex((t) => t.id === app.settingsTab)));
  let hot = $state<SettingsTab | null>(null);
  let scroller: HTMLDivElement | undefined = $state();
  let list: HTMLDivElement | undefined = $state();

  // A new tab starts at the top.
  $effect(() => {
    void app.settingsTab;
    scroller?.scrollTo({ top: 0 });
  });

  async function onkeydown(e: KeyboardEvent) {
    const step = { ArrowDown: 1, ArrowUp: -1 }[e.key as 'ArrowDown' | 'ArrowUp'];
    let next = -1;
    if (step) next = (index + step + TABS.length) % TABS.length;
    else if (e.key === 'Home') next = 0;
    else if (e.key === 'End') next = TABS.length - 1;
    if (next < 0) return;
    e.preventDefault();
    app.settingsTab = TABS[next].id;
    await tick();
    list?.querySelectorAll<HTMLElement>('[role=tab]')[next]?.focus();
  }
</script>

<div class="settings">
  <nav class="nav" aria-label="Settings">
    <h2>Settings</h2>
    <div class="tabs" role="tablist" aria-orientation="vertical" bind:this={list} style:--i={index}>
      <span class="hl" aria-hidden="true"></span>
      {#each TABS as t (t.id)}
        <button
          class="tab"
          class:active={t.id === app.settingsTab}
          role="tab"
          id="stab-{t.id}"
          aria-selected={t.id === app.settingsTab}
          aria-controls="spanel"
          tabindex={t.id === app.settingsTab ? 0 : -1}
          onclick={() => (app.settingsTab = t.id)}
          {onkeydown}
          onpointerenter={() => (hot = t.id)}
          onpointerleave={() => (hot = null)}
        >
          <Icon name={t.icon} size={17} animate={hot === t.id} />
          <span>{t.label}</span>
        </button>
      {/each}
    </div>
  </nav>

  <div class="scroll" bind:this={scroller}>
    <div class="page" id="spanel" role="tabpanel" aria-labelledby="stab-{app.settingsTab}">
      {#if app.settings}
        {#key app.settingsTab}
          <div class="in" in:fly={{ y: 10, duration: ms(280), easing: cubicOut }}>
            {#if app.settingsTab === 'general'}
              <GeneralTab settings={app.settings} />
            {:else if app.settingsTab === 'models'}
              <ModelsTab settings={app.settings} />
            {:else if app.settingsTab === 'connectors'}
              <ConnectorsTab />
            {:else if app.settingsTab === 'shortcuts'}
              <ShortcutsTab settings={app.settings} />
            {:else}
              <AboutTab />
            {/if}
          </div>
        {/key}
      {:else}
        <p class="loading shimmer">Loading settings…</p>
      {/if}
    </div>
  </div>
</div>

<style>
  .settings {
    position: relative;
    display: grid;
    grid-template-columns: 224px minmax(0, 1fr);
    height: 100%;
    min-height: 0;
  }

  .nav {
    padding: 30px 14px 20px 20px;
  }
  .nav h2 {
    margin: 0 0 16px 12px;
    font-size: 15px;
    font-weight: 700;
    letter-spacing: -0.01em;
  }
  .tabs {
    --h: 40px;
    --gap: 4px;
    position: relative;
    display: grid;
    gap: var(--gap);
  }
  .hl {
    position: absolute;
    inset: 0 0 auto 0;
    height: var(--h);
    border-radius: 13px;
    background: var(--glass-strong);
    box-shadow: var(--glass-rim), var(--glass-shadow-sm);
    transform: translateY(calc(var(--i) * (var(--h) + var(--gap))));
    transition: transform 0.5s var(--ease-spring);
  }
  .tab {
    position: relative;
    display: flex;
    align-items: center;
    gap: 11px;
    height: var(--h);
    padding: 0 12px;
    border-radius: 13px;
    text-align: left;
    font-size: 13.5px;
    font-weight: 600;
    color: var(--ink-2);
    transition: color 0.2s, background 0.15s;
  }
  .tab:hover:not(.active) {
    background: var(--hover);
    color: var(--ink);
  }
  .tab.active {
    color: var(--ink);
  }
  .tab :global(.icon) {
    color: var(--ink-3);
    transition: color 0.25s;
  }
  .tab.active :global(.icon) {
    color: var(--ember-text);
  }

  .scroll {
    min-width: 0;
    height: 100%;
    overflow-y: auto;
    overscroll-behavior: contain;
  }
  .page {
    max-width: 780px;
    margin: 0 auto;
    padding: 30px 36px 64px 24px;
  }
  .loading {
    margin: 0;
    font-size: 14px;
    font-weight: 600;
  }
</style>
