<script lang="ts">
  // Ctrl+K palette: commands and chat search. Open state is app.searchOpen.
  import { untrack } from 'svelte';
  import { fade, scale } from 'svelte/transition';
  import { cubicOut } from 'svelte/easing';
  import { Spring } from 'svelte/motion';
  import { app } from '$lib/state.svelte';
  import { api, errText } from '$lib/api';
  import { createProject } from '$lib/projects';
  import type { SearchHit } from '$lib/types';
  import Icon from './Icon.svelte';

  type Item =
    | { kind: 'cmd'; key: string; label: string; sub: string; icon: string; words: string; run: () => void | Promise<unknown> }
    | { kind: 'chat'; key: string; id: string; title: string; snippet: string; at: number };

  const RECENT = 8;

  // ---------- state ----------

  let query = $state('');
  let active = $state(0);
  let hits = $state<SearchHit[]>([]);
  let searching = $state(false);
  let searchError = $state('');
  let inputEl = $state<HTMLInputElement | null>(null);
  let listEl = $state<HTMLDivElement | null>(null);

  const q = $derived(query.trim());
  const words = $derived(
    [...new Set(q.toLowerCase().split(/\s+/).filter(Boolean))].sort((a, b) => b.length - a.length),
  );

  // Fresh palette every time it opens.
  $effect(() => {
    if (!app.searchOpen) return;
    untrack(() => {
      query = '';
      active = 0;
      hits = [];
      searching = false;
      searchError = '';
    });
  });

  // Debounced full-text search; a newer query makes any older answer irrelevant.
  let seq = 0;
  $effect(() => {
    const text = q;
    const mine = ++seq;
    if (!app.searchOpen || !text) {
      hits = [];
      searching = false;
      searchError = '';
      return;
    }
    searching = true;
    const timer = setTimeout(async () => {
      try {
        const found = await api.searchConversations(text);
        if (mine !== seq) return;
        hits = found;
        searchError = '';
      } catch (err) {
        if (mine !== seq) return;
        hits = [];
        searchError = errText(err);
      } finally {
        if (mine === seq) searching = false;
      }
    }, 120);
    return () => clearTimeout(timer);
  });

  // ---------- items ----------

  const commands = $derived.by<Item[]>(() => {
    const st = app.server.state;
    const list: Item[] = [
      { kind: 'cmd', key: 'new-chat', label: 'New chat', sub: '', icon: 'square-pen', words: 'new chat conversation', run: () => app.newChat() },
      { kind: 'cmd', key: 'new-project', label: 'New project', sub: '', icon: 'folder-plus', words: 'new project folder create', run: () => createProject() },
      { kind: 'cmd', key: 'settings', label: 'Settings', sub: '', icon: 'settings', words: 'settings preferences options theme', run: () => app.openSettings('general') },
      { kind: 'cmd', key: 'connectors', label: 'Connectors', sub: '', icon: 'plug', words: 'connectors mcp tools servers plugins', run: () => app.openSettings('connectors') },
      { kind: 'cmd', key: 'server', label: 'Model server & logs', sub: '', icon: 'server', words: 'model server logs llama status stats', run: () => (app.serverPanelOpen = true) },
    ];
    for (const m of app.catalog) {
      // A model that is already up or on its way has nothing to start.
      if (app.server.modelId === m.id && (st === 'ready' || st === 'starting')) continue;
      list.push({
        kind: 'cmd', key: `start-${m.id}`, label: `Start ${m.name}`, sub: m.caption, icon: 'play',
        words: `start run load model ${m.name} ${m.alias} ${m.id}`,
        run: async () => {
          app.toast(`Starting ${m.name}…`);
          await api.serverStart(m.id);
        },
      });
    }
    if (st === 'ready' || st === 'starting') {
      list.push({ kind: 'cmd', key: 'stop', label: 'Stop server', sub: '', icon: 'power', words: 'stop server unload kill off', run: () => api.serverStop() });
    }
    // Untyped, keep the list short so Recent stays in view; "Start <model>" shows up as soon as you type.
    if (!words.length) return list.filter((c) => c.kind !== 'cmd' || !c.key.startsWith('start-'));
    return list.filter((c) => {
      const hay = c.kind === 'cmd' ? `${c.label} ${c.words}`.toLowerCase() : '';
      return words.every((w) => hay.includes(w));
    });
  });

  const chats = $derived.by<Item[]>(() => {
    if (q) return hits.map((h) => ({ kind: 'chat', key: `hit-${h.id}`, id: h.id, title: h.title, snippet: h.snippet, at: h.updatedAt }));
    return [...app.convs]
      .sort((a, b) => b.updatedAt - a.updatedAt)
      .slice(0, RECENT)
      .map((c) => ({ kind: 'chat', key: `recent-${c.id}`, id: c.id, title: c.title, snippet: '', at: c.updatedAt }));
  });

  const items = $derived([...commands, ...chats]);
  const sig = $derived(items.map((i) => i.key).join('|'));
  const cur = $derived(Math.min(active, items.length - 1));

  // ---------- actions ----------

  function close() {
    app.searchOpen = false;
  }

  async function run(item: Item | undefined) {
    if (!item) return;
    close();
    try {
      if (item.kind === 'chat') await app.openConversation(item.id);
      else await item.run();
    } catch (err) {
      app.fail(err);
    }
  }

  let byKey = false; // true when the last move came from the arrow keys (so the row is scrolled into view)

  function onKey(e: KeyboardEvent) {
    const n = items.length;
    if (e.key === 'Tab') {
      e.preventDefault(); // the input is the only stop
    } else if (e.key === 'Escape') {
      e.preventDefault();
      e.stopPropagation();
      close();
    } else if (e.key === 'ArrowDown' && n) {
      e.preventDefault();
      byKey = true;
      active = (cur + 1) % n;
    } else if (e.key === 'ArrowUp' && n) {
      e.preventDefault();
      byKey = true;
      active = (cur - 1 + n) % n;
    } else if (e.key === 'Enter' && !e.isComposing) {
      e.preventDefault();
      run(items[cur]);
    }
  }

  // ---------- highlight bar: one element that springs to the active row ----------

  const bar = new Spring({ y: 0, h: 0 }, { stiffness: 0.22, damping: 0.8 });
  let barOn = $state(false);
  let placed = false;
  let prevSig = '';

  $effect(() => {
    const i = cur;
    const s = sig;
    if (!listEl || i < 0) {
      barOn = false;
      placed = false;
      return;
    }
    const row = listEl.querySelector<HTMLElement>(`[data-i="${i}"]`);
    if (!row) return;
    // Snap when the list itself changed (typing); spring only for moving between rows.
    const fresh = s !== prevSig;
    bar.set({ y: row.offsetTop, h: row.offsetHeight }, { instant: !placed || fresh });
    if (fresh || (byKey && i === 0)) listEl.scrollTop = 0;
    else if (byKey) row.scrollIntoView({ block: 'nearest' });
    byKey = false;
    placed = true;
    prevSig = s;
    barOn = true;
  });

  // ---------- text helpers ----------

  const escapeRe = (s: string) => s.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');

  /** Splits text into plain and matched runs. Rendered as text nodes, so nothing needs HTML escaping. */
  function runs(text: string, ws: string[]): { t: string; hit: boolean }[] {
    if (!ws.length || !text) return [{ t: text, hit: false }];
    const re = new RegExp(`(${ws.map(escapeRe).join('|')})`, 'gi');
    return text
      .split(re)
      .map((t, i) => ({ t, hit: i % 2 === 1 }))
      .filter((r) => r.t);
  }

  function ago(ms: number): string {
    const m = (Date.now() - ms) / 60_000;
    if (m < 1) return 'just now';
    if (m < 60) return `${Math.floor(m)} min ago`;
    if (m < 60 * 24) return `${Math.floor(m / 60)} h ago`;
    if (m < 60 * 24 * 7) return `${Math.floor(m / 60 / 24)} d ago`;
    const d = new Date(ms);
    return d.toLocaleDateString(undefined, { month: 'short', day: 'numeric', year: d.getFullYear() === new Date().getFullYear() ? undefined : 'numeric' });
  }

  const focusEl = (el: HTMLElement) => el.focus();
  // Keep the caret in the input when the pointer lands anywhere else in the palette.
  const keepFocus = (e: MouseEvent) => {
    if (e.target !== inputEl) e.preventDefault();
  };
</script>

{#snippet row(item: Item, i: number)}
  <button
    class="row"
    class:active={i === cur}
    id="pal-opt-{i}"
    role="option"
    aria-selected={i === cur}
    tabindex="-1"
    data-i={i}
    onmousemove={() => (active = i)}
    onclick={() => run(item)}
  >
    <span class="tile"><Icon name={item.kind === 'cmd' ? item.icon : 'message-circle'} size={16} /></span>
    {#if item.kind === 'cmd'}
      <span class="body">
        <span class="title">{item.label}</span>
        {#if item.sub}<span class="snip">{item.sub}</span>{/if}
      </span>
    {:else}
      <span class="body">
        <span class="title">
          {#each runs(item.title || 'New chat', words) as r}{#if r.hit}<mark>{r.t}</mark>{:else}{r.t}{/if}{/each}
        </span>
        {#if item.snippet}
          <span class="snip">
            {#each runs(item.snippet, words) as r}{#if r.hit}<mark>{r.t}</mark>{:else}{r.t}{/if}{/each}
          </span>
        {/if}
      </span>
      <span class="when tnum">{ago(item.at)}</span>
    {/if}
  </button>
{/snippet}

{#if app.searchOpen}
  <button class="scrim" aria-label="Close search" tabindex="-1" onclick={close} transition:fade={{ duration: 160 }}></button>

  <!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
  <div
    class="pal glass-strong"
    role="dialog"
    aria-modal="true"
    aria-label="Search and commands"
    tabindex="-1"
    onkeydown={onKey}
    onmousedown={keepFocus}
    in:scale={{ start: 0.95, duration: 220, easing: cubicOut }}
    out:scale={{ start: 0.98, duration: 130, easing: cubicOut }}
  >
    <div class="inputrow">
      <Icon name="search" size={18} class="mag" />
      <input
        bind:this={inputEl}
        bind:value={query}
        oninput={() => (active = 0)}
        role="combobox"
        aria-expanded="true"
        aria-controls="pal-list"
        aria-activedescendant={cur >= 0 ? `pal-opt-${cur}` : undefined}
        aria-label="Search chats or type a command"
        placeholder="Search chats or type a command"
        autocomplete="off"
        spellcheck="false"
        {@attach focusEl}
      />
      <kbd>Esc</kbd>
    </div>

    <div class="list" id="pal-list" role="listbox" bind:this={listEl}>
      <div class="bar" class:on={barOn} style:transform="translateY({bar.current.y}px)" style:height="{Math.max(0, bar.current.h)}px"></div>

      {#if commands.length}
        <div class="menu-title">Commands</div>
        {#each commands as c, i (c.key)}
          {@render row(c, i)}
        {/each}
      {/if}

      {#if chats.length}
        <div class="menu-title">{q ? 'Chats' : 'Recent'}</div>
      {/if}
      <div class="chats" class:stale={searching && !!q}>
        {#each chats as c, j (c.key)}
          {@render row(c, commands.length + j)}
        {/each}
      </div>

      {#if !q && !chats.length}
        <div class="note">
          <div class="menu-title">Recent</div>
          <p>No chats yet. Your conversations will be listed here.</p>
        </div>
      {:else if q && searchError}
        <p class="note err">Search failed: {searchError}</p>
      {:else if q && searching && !chats.length}
        <p class="note">Searching your chats…</p>
      {:else if q && !chats.length && !commands.length}
        <p class="note">Nothing matches “{q}”. Search reads every message, so try a different word.</p>
      {:else if q && !chats.length}
        <p class="note">No chats match “{q}”.</p>
      {/if}
    </div>

    <div class="foot">
      <span><kbd>↑</kbd><kbd>↓</kbd>move</span>
      <span><kbd>↵</kbd>open</span>
      <span><kbd>Esc</kbd>close</span>
    </div>
  </div>
{/if}

<style>
  .scrim {
    position: fixed;
    inset: 0;
    z-index: 80;
    width: 100%;
    height: 100%;
    background: rgba(24, 14, 6, 0.16);
    cursor: default;
  }
  :global([data-theme='dark']) .scrim {
    background: rgba(0, 0, 0, 0.4);
  }

  .pal {
    position: fixed;
    z-index: 81;
    top: 14vh;
    left: 0;
    right: 0;
    margin: 0 auto;
    width: min(640px, calc(100vw - 32px));
    display: flex;
    flex-direction: column;
    border-radius: 22px;
    overflow: hidden;
  }
  .pal:focus-visible {
    box-shadow: var(--glass-rim), var(--glass-shadow);
  }

  /* ---------- input ---------- */
  .inputrow {
    display: flex;
    align-items: center;
    gap: 12px;
    height: 58px;
    padding: 0 16px 0 20px;
    border-bottom: 1px solid var(--line);
    color: var(--ink-3);
  }
  input {
    flex: 1;
    min-width: 0;
    height: 100%;
    border: 0;
    background: transparent;
    font-size: 16px;
    font-weight: 500;
    color: var(--ink);
  }
  input::placeholder {
    color: var(--ink-4);
  }
  input:focus-visible {
    box-shadow: none;
  }

  /* ---------- list ---------- */
  .list {
    position: relative;
    max-height: min(440px, 56vh);
    overflow-y: auto;
    padding: 4px 6px 8px;
  }
  .bar {
    position: absolute;
    left: 6px;
    right: 6px;
    top: 0;
    border-radius: 13px;
    background: var(--ember-soft);
    box-shadow: inset 0 0 0 1px color-mix(in srgb, var(--ember) 18%, transparent);
    opacity: 0;
    transition: opacity 0.15s;
    pointer-events: none;
  }
  .bar.on {
    opacity: 1;
  }
  .chats {
    transition: opacity 0.2s 0.25s;
  }
  .chats.stale {
    opacity: 0.55;
  }

  .row {
    position: relative;
    display: flex;
    align-items: center;
    gap: 12px;
    width: 100%;
    padding: 8px 10px;
    border-radius: 13px;
    text-align: left;
  }
  .tile {
    flex: none;
    display: grid;
    place-items: center;
    width: 30px;
    height: 30px;
    border-radius: 9px;
    background: var(--glass-flat);
    box-shadow: inset 0 0 0 1px var(--line);
    color: var(--ink-3);
    transition: color 0.15s;
  }
  .row.active .tile {
    color: var(--ember-text);
  }
  .body {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
  }
  .title {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-size: 14px;
    font-weight: 550;
    color: var(--ink);
  }
  .snip {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-size: 12.5px;
    color: var(--ink-3);
  }
  .when {
    flex: none;
    font-size: 12px;
    color: var(--ink-4);
  }
  mark {
    padding: 0 1px;
    border-radius: 3px;
    background: color-mix(in srgb, var(--ember) 22%, transparent);
    color: inherit;
  }

  .note {
    margin: 0;
    padding: 14px 14px 12px;
    font-size: 13px;
    color: var(--ink-3);
  }
  .note .menu-title {
    padding: 0 0 4px;
  }
  .note p {
    margin: 0;
  }
  .note.err {
    color: var(--red);
  }

  /* ---------- footer ---------- */
  .foot {
    display: flex;
    gap: 16px;
    padding: 9px 20px;
    border-top: 1px solid var(--line);
    font-size: 12px;
    color: var(--ink-3);
  }
  .foot span {
    display: inline-flex;
    align-items: center;
    gap: 4px;
  }
  .foot kbd {
    height: 18px;
    min-width: 18px;
    font-size: 10.5px;
  }
  .foot kbd + kbd {
    margin-left: -1px;
  }
  .foot span :global(kbd:last-of-type) {
    margin-right: 3px;
  }
</style>
