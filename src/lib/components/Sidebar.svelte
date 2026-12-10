<script lang="ts">
  import { flip } from 'svelte/animate';
  import { fade, slide } from 'svelte/transition';
  import { cubicOut } from 'svelte/easing';
  import { app } from '$lib/state.svelte';
  import { exportConversation } from '$lib/export';
  import { createProject } from '$lib/projects';
  import { dayGroup } from '$lib/time';
  import type { ConvMeta } from '$lib/types';
  import Icon from './Icon.svelte';
  import IconButton from './IconButton.svelte';
  import Popover from './Popover.svelte';
  import WindowControls from './WindowControls.svelte';

  let menuFor = $state<string | null>(null);
  let confirmDelete = $state(false);
  let renaming = $state<string | null>(null);
  let renameText = $state('');
  let projectsOpen = $state(true);
  let hotNew = $state(false);
  let hotSearch = $state(false);

  const pinned = $derived(app.convs.filter((c) => c.pinned));
  const groups = $derived.by(() => {
    const out: { label: string; items: ConvMeta[] }[] = [];
    for (const c of app.convs) {
      if (c.pinned) continue;
      const label = dayGroup(c.updatedAt);
      const g = out.find((x) => x.label === label);
      if (g) g.items.push(c);
      else out.push({ label, items: [c] });
    }
    return out;
  });

  function openMenu(id: string) {
    menuFor = id;
    confirmDelete = false;
  }

  function startRename(c: ConvMeta) {
    menuFor = null;
    renaming = c.id;
    renameText = c.title;
  }

  async function commitRename(c: ConvMeta) {
    if (renaming !== c.id) return; // Esc already cancelled (the input's blur fires as it unmounts)
    const t = renameText.trim();
    renaming = null;
    if (t && t !== c.title) await app.updateMeta(c, { title: t });
  }

  function focusSelect(el: HTMLInputElement) {
    el.focus();
    el.select();
  }

  async function newProject() {
    try {
      await createProject();
    } catch (err) {
      app.fail(err);
    }
  }
</script>

<aside class="sidebar glass">
  <div class="top" data-tauri-drag-region>
    <WindowControls />
    <IconButton icon="panel-left-close" label="Hide sidebar" size="sm" tipPos="bottom" onclick={() => (app.sidebarOpen = false)} />
  </div>

  <div class="brand" data-tauri-drag-region>
    <span class="mark" aria-hidden="true"></span>
    <span class="word">Lumen</span>
  </div>

  <div class="actions">
    <button class="new" onclick={() => app.newChat()} onmouseenter={() => (hotNew = true)} onmouseleave={() => (hotNew = false)}>
      <span class="new-ico"><Icon name="square-pen" size={16} animate={hotNew} /></span>
      New chat
      <kbd>Ctrl N</kbd>
    </button>
    <button class="row-btn" onclick={() => (app.searchOpen = true)} onmouseenter={() => (hotSearch = true)} onmouseleave={() => (hotSearch = false)}>
      <Icon name="search" size={16} animate={hotSearch} />
      Search
      <kbd>Ctrl K</kbd>
    </button>
  </div>

  <nav class="scroll">
    <div class="section">
      <div class="section-head">
        <button class="section-toggle" onclick={() => (projectsOpen = !projectsOpen)} aria-expanded={projectsOpen}>
          <span class="chev" class:open={projectsOpen}><Icon name="chevron-right" size={13} /></span>
          Projects
        </button>
        <IconButton icon="plus" label="New project" size="sm" iconSize={14} onclick={newProject} />
      </div>
      {#if projectsOpen}
        <div transition:slide={{ duration: 220, easing: cubicOut }}>
          {#each app.projects as p (p.id)}
            <button
              class="item"
              class:active={app.view === 'project' && app.openProjectId === p.id}
              onclick={() => app.openProject(p.id)}
              animate:flip={{ duration: 220 }}
            >
              <Icon name="folder" size={15} />
              <span class="title">{p.name}</span>
            </button>
          {:else}
            <p class="empty">Group chats with shared instructions and files.</p>
          {/each}
        </div>
      {/if}
    </div>

    {#snippet row(c: ConvMeta)}
      <div class="item-wrap">
        {#if renaming === c.id}
          <input
            class="rename"
            bind:value={renameText}
            {@attach focusSelect}
            onkeydown={(e) => {
              if (e.key === 'Enter') commitRename(c);
              if (e.key === 'Escape') renaming = null;
            }}
            onblur={() => commitRename(c)}
          />
        {:else}
          <button
            class="item"
            class:active={app.view === 'chat' && app.current?.id === c.id}
            class:menu-open={menuFor === c.id}
            onclick={() => app.openConversation(c.id)}
            ondblclick={() => startRename(c)}
          >
            {#if app.running.has(c.id)}
              <span class="dot busy" in:fade></span>
            {/if}
            <span class="title">{c.title || 'New chat'}</span>
          </button>
          <div class="more" class:show={menuFor === c.id}>
            <Popover open={menuFor === c.id} onclose={() => (menuFor = null)} placement="bottom-end" width={230}>
              {#snippet trigger()}
                <button class="more-btn" aria-label="Chat options" onclick={(e) => { e.stopPropagation(); menuFor === c.id ? (menuFor = null) : openMenu(c.id); }}>
                  <Icon name="ellipsis" size={15} />
                </button>
              {/snippet}
              <button class="menu-item" onclick={() => startRename(c)}><Icon name="pencil" size={15} /> Rename</button>
              <button class="menu-item" onclick={() => { menuFor = null; app.updateMeta(c, { pinned: !c.pinned }); }}>
                <Icon name={c.pinned ? 'pin-off' : 'pin'} size={15} /> {c.pinned ? 'Unstar' : 'Star'}
              </button>
              <button class="menu-item" onclick={() => { menuFor = null; exportConversation(c.id); }}>
                <Icon name="download" size={15} /> Export as Markdown
              </button>
              {#if c.projectId}
                <button class="menu-item" onclick={() => { menuFor = null; app.updateMeta(c, { projectId: null }); }}>
                  <Icon name="folder-open" size={15} /> Remove from project
                </button>
              {/if}
              {#if app.projects.length}
                <div class="menu-title">Move to project</div>
                {#each app.projects as p (p.id)}
                  <button class="menu-item" onclick={() => { menuFor = null; app.updateMeta(c, { projectId: p.id }); }}>
                    <Icon name="folder" size={15} /> {p.name}
                  </button>
                {/each}
              {/if}
              <div class="menu-sep"></div>
              {#if confirmDelete}
                <button class="menu-item danger" onclick={() => { menuFor = null; app.deleteConversation(c.id); }}>
                  <Icon name="trash-2" size={15} /> Delete for good
                </button>
              {:else}
                <button class="menu-item danger" onclick={() => (confirmDelete = true)}>
                  <Icon name="trash-2" size={15} /> Delete
                </button>
              {/if}
            </Popover>
          </div>
        {/if}
      </div>
    {/snippet}

    {#if pinned.length}
      <div class="section">
        <div class="section-head"><span class="label-sm">Starred</span></div>
        {#each pinned as c (c.id)}
          {@render row(c)}
        {/each}
      </div>
    {/if}

    {#each groups as g (g.label)}
      <div class="section">
        <div class="section-head"><span class="label-sm">{g.label}</span></div>
        {#each g.items as c (c.id)}
          {@render row(c)}
        {/each}
      </div>
    {:else}
      {#if !pinned.length}
        <p class="empty pad">Your chats will appear here.</p>
      {/if}
    {/each}
  </nav>

  <div class="foot">
    <button class="me" onclick={() => app.openSettings('general')}>
      <span class="avatar">{(app.settings?.userName || 'You').slice(0, 1).toUpperCase()}</span>
      <span class="who">
        <span class="name">{app.settings?.userName || 'You'}</span>
        <span class="sub">
          {#if app.mcp.some((s) => s.config.enabled)}
            {app.mcp.filter((s) => s.status === 'ready').length}/{app.mcp.filter((s) => s.config.enabled).length} connectors ready
          {:else}
            Local · private
          {/if}
        </span>
      </span>
    </button>
    <IconButton icon="settings" label="Settings (Ctrl ,)" onclick={() => app.openSettings('general')} />
  </div>
</aside>

<style>
  .sidebar {
    display: flex;
    flex-direction: column;
    height: 100%;
    width: 100%;
    border-radius: 24px;
    overflow: hidden;
  }
  .top {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 14px 12px 4px 16px;
  }
  .brand {
    display: flex;
    align-items: center;
    gap: 9px;
    padding: 10px 18px 12px;
  }
  .mark {
    width: 18px;
    height: 18px;
    border-radius: 6px;
    background: radial-gradient(circle at 30% 28%, #fff 0 12%, transparent 13%),
      conic-gradient(from 210deg, #ff5a1f, #ffb48f, #b9dfec, #ff5a1f);
    box-shadow: 0 2px 8px rgba(255, 90, 31, 0.35), inset 0 0 0 1px rgba(255, 255, 255, 0.5);
  }
  .word {
    font-size: 17px;
    font-weight: 750;
    letter-spacing: -0.03em;
  }
  .actions {
    display: grid;
    gap: 2px;
    padding: 0 10px 8px;
  }
  .new,
  .row-btn {
    display: flex;
    align-items: center;
    gap: 10px;
    height: 36px;
    padding: 0 10px;
    border-radius: 12px;
    font-size: 13.5px;
    font-weight: 600;
    color: var(--ink);
    transition: background 0.15s;
  }
  .new kbd,
  .row-btn kbd {
    margin-left: auto;
    opacity: 0;
    transition: opacity 0.15s;
  }
  .new:hover kbd,
  .row-btn:hover kbd {
    opacity: 1;
  }
  .new:hover,
  .row-btn:hover {
    background: var(--hover);
  }
  .row-btn {
    font-weight: 500;
    color: var(--ink-2);
  }
  .new-ico {
    display: grid;
    place-items: center;
    width: 24px;
    height: 24px;
    margin-left: -3px;
    border-radius: 8px;
    background: var(--ember);
    color: #fff;
    box-shadow: 0 3px 10px -3px rgba(255, 90, 31, 0.7);
  }
  .scroll {
    flex: 1;
    overflow-y: auto;
    padding: 0 8px 12px;
    mask-image: linear-gradient(to bottom, transparent 0, #000 10px, #000 calc(100% - 16px), transparent 100%);
  }
  .section {
    margin-top: 10px;
  }
  .section-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    height: 28px;
    padding: 0 4px 0 10px;
  }
  .section-toggle,
  .label-sm {
    display: flex;
    align-items: center;
    gap: 4px;
    font-size: 11.5px;
    font-weight: 650;
    letter-spacing: 0.02em;
    color: var(--ink-3);
  }
  .section-toggle {
    margin-left: -4px;
  }
  .chev {
    display: grid;
    transition: transform 0.25s var(--ease-out);
  }
  .chev.open {
    transform: rotate(90deg);
  }
  .item-wrap {
    position: relative;
  }
  .item {
    display: flex;
    align-items: center;
    gap: 9px;
    width: 100%;
    height: 34px;
    padding: 0 10px;
    border-radius: 11px;
    font-size: 13.5px;
    color: var(--ink-2);
    text-align: left;
    transition: background 0.15s, color 0.15s;
  }
  .item:hover,
  .item.menu-open {
    background: var(--hover);
    color: var(--ink);
  }
  .item.active {
    background: var(--glass-strong);
    color: var(--ink);
    font-weight: 550;
    box-shadow: var(--glass-rim), 0 2px 6px rgba(60, 40, 20, 0.06);
  }
  .title {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    white-space: nowrap;
    text-overflow: ellipsis;
  }
  .item-wrap:hover .title,
  .menu-open .title {
    mask-image: linear-gradient(to right, #000 calc(100% - 34px), transparent calc(100% - 14px));
  }
  .more {
    position: absolute;
    right: 4px;
    top: 4px;
    opacity: 0;
    transition: opacity 0.12s;
  }
  .item-wrap:hover .more,
  .more.show {
    opacity: 1;
  }
  .more-btn {
    display: grid;
    place-items: center;
    width: 26px;
    height: 26px;
    border-radius: 8px;
    color: var(--ink-3);
  }
  .more-btn:hover {
    background: var(--press);
    color: var(--ink);
  }
  .rename {
    width: 100%;
    height: 34px;
    padding: 0 10px;
    border: 0;
    border-radius: 11px;
    background: var(--glass-strong);
    box-shadow: inset 0 0 0 1px var(--ember-line), 0 0 0 3px var(--ember-soft);
    font-size: 13.5px;
  }
  .danger {
    color: var(--red);
  }
  .empty {
    margin: 2px 10px 4px;
    font-size: 12.5px;
    color: var(--ink-4);
    line-height: 1.45;
  }
  .empty.pad {
    margin-top: 16px;
  }
  .foot {
    display: flex;
    align-items: center;
    gap: 4px;
    padding: 8px 10px 12px;
    border-top: 1px solid var(--line);
  }
  .me {
    flex: 1;
    min-width: 0;
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 6px;
    border-radius: 12px;
    text-align: left;
    transition: background 0.15s;
  }
  .me:hover {
    background: var(--hover);
  }
  .avatar {
    display: grid;
    place-items: center;
    flex: none;
    width: 30px;
    height: 30px;
    border-radius: 50%;
    font-size: 13px;
    font-weight: 700;
    color: #fff;
    background: linear-gradient(135deg, #ff7a45, #ff5a1f);
    box-shadow: inset 0 1px 0 rgba(255, 255, 255, 0.4);
  }
  .who {
    display: grid;
    min-width: 0;
  }
  .name {
    font-size: 13px;
    font-weight: 600;
  }
  .sub {
    font-size: 11.5px;
    color: var(--ink-3);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
</style>
