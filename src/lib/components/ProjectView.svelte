<script lang="ts">
  // Main-area page for app.openProjectId: name, description, instructions, knowledge files, chats.
  import { untrack } from 'svelte';
  import { fade, fly, slide } from 'svelte/transition';
  import { flip } from 'svelte/animate';
  import { cubicOut } from 'svelte/easing';
  import { open } from '@tauri-apps/plugin-dialog';
  import { app } from '$lib/state.svelte';
  import { api } from '$lib/api';
  import { estimateTokensFromChars, fmtChars } from '$lib/time';
  import type { Project } from '$lib/types';
  import Icon from './Icon.svelte';
  import IconButton from './IconButton.svelte';

  /** Above this, knowledge starts to cost real prompt time on the local model. */
  const WARN_TOKENS = 30_000;

  const project = $derived(app.projects.find((p) => p.id === app.openProjectId));
  // A primitive on purpose: unlike `project`, it does not change when the list is refreshed after a save.
  const pid = $derived(project?.id);
  const chats = $derived(project ? app.convs.filter((c) => c.projectId === project.id).sort((a, b) => b.updatedAt - a.updatedAt) : []);

  // ---------- saving ----------

  let chain: Promise<unknown> = Promise.resolve();

  /** Optimistic edit, then saved one at a time so a slow save can never overwrite a newer one. */
  function save(id: string, patch: Partial<Project>): Promise<boolean> {
    const live = app.projects.find((p) => p.id === id);
    if (live) Object.assign(live, patch);
    const run = chain.then(async () => {
      const cur = app.projects.find((p) => p.id === id);
      if (!cur) return false;
      try {
        await api.saveProject({ ...$state.snapshot(cur), ...patch });
        await app.refreshProjects();
        return true;
      } catch (err) {
        app.fail(err);
        await app.refreshProjects().catch(() => {}); // drop the optimistic edit
        return false;
      }
    });
    chain = run;
    return run;
  }

  // ---------- inline editing: name and description ----------

  let editing = $state<'name' | 'desc' | null>(null);
  let draftText = $state('');

  function startEdit(which: 'name' | 'desc') {
    if (!project) return;
    draftText = which === 'name' ? project.name : project.description;
    editing = which;
  }

  function commitEdit() {
    const which = editing;
    if (!which || !project) return;
    editing = null; // first, so the blur caused by removing the input cannot commit twice
    const value = draftText.trim();
    if (which === 'name') {
      if (value && value !== project.name) save(project.id, { name: value });
    } else if (value !== project.description) {
      save(project.id, { description: value });
    }
  }

  function editKey(e: KeyboardEvent) {
    if (e.key === 'Escape') {
      e.preventDefault();
      e.stopPropagation();
      editing = null;
    } else if (e.key === 'Enter' && !e.shiftKey) {
      e.preventDefault();
      commitEdit();
    }
  }

  const focusSelect = (el: HTMLInputElement | HTMLTextAreaElement) => {
    el.focus();
    el.select();
  };

  // ---------- instructions ----------

  let instr = $state('');
  let savedTick = $state(false);
  let savedTimer: ReturnType<typeof setTimeout> | undefined;
  let confirmDelete = $state(false);
  let deleting = $state(false);

  // New project opened: reset everything that belongs to the previous one.
  $effect(() => {
    void pid;
    untrack(() => {
      instr = project?.instructions ?? '';
      editing = null;
      confirmDelete = false;
      savedTick = false;
    });
  });

  async function saveInstr() {
    const p = project;
    if (!p || instr === p.instructions) return;
    const ok = await save(p.id, { instructions: instr });
    if (ok && project?.id === p.id) {
      savedTick = true;
      clearTimeout(savedTimer);
      savedTimer = setTimeout(() => (savedTick = false), 1800);
    }
  }

  // Leaving the page with the textarea still focused fires no blur: save on the way out.
  $effect(() => () => {
    const p = untrack(() => project);
    const text = untrack(() => instr);
    if (p && text !== p.instructions) save(p.id, { instructions: text });
  });

  // ---------- knowledge ----------

  let adding = $state(false);

  async function addFiles() {
    if (!project || adding) return;
    const id = project.id;
    adding = true;
    try {
      const picked = await open({ multiple: true, title: 'Add knowledge files' });
      if (!picked?.length) return;
      const { files, skipped } = await api.readFiles(picked);

      const images = files.filter((f) => f.kind === 'image').map((f) => f.name);
      if (images.length) app.toast(`Knowledge takes text or document files (PDF, DOCX, XLSX, CSV) only, so these images were left out: ${images.join(', ')}`, 'info', 7000);
      if (skipped.length) app.toast(`Skipped: ${skipped.join(' · ')}`, 'error', 8000);

      const text = files.filter((f) => f.kind === 'text');
      if (!text.length) return;
      const byName = new Map((app.projects.find((p) => p.id === id)?.files ?? []).map((f) => [f.name, f]));
      const replaced: string[] = [];
      for (const f of text) {
        if (byName.has(f.name)) replaced.push(f.name);
        byName.set(f.name, f);
      }
      if (replaced.length) app.toast(`Same name, so the newer copy replaced: ${replaced.join(', ')}`, 'info', 6000);
      await save(id, { files: [...byName.values()] });
    } catch (err) {
      app.fail(err);
    } finally {
      adding = false;
    }
  }

  function removeFile(name: string) {
    if (project) save(project.id, { files: project.files.filter((f) => f.name !== name) });
  }

  const tokens = $derived(project?.files.reduce((n, f) => n + estimateTokensFromChars(f.text?.length ?? 0), 0) ?? 0);
  const ctxSize = $derived(app.server.nCtx ?? 131072);
  const heavy = $derived(tokens > WARN_TOKENS);
  const promptTps = $derived(app.modelInfo?.promptTps ?? 0);

  const fmtTok = (n: number) => (n >= 1000 ? `${(n / 1000).toFixed(n >= 10_000 ? 0 : 1)}K` : String(n));
  const fmtSize = (b: number) =>
    b < 1024 ? `${b} B` : b < 1024 * 1024 ? `${(b / 1024).toFixed(b < 10_240 ? 1 : 0)} KB` : `${(b / 1024 / 1024).toFixed(1)} MB`;
  const fmtSecs = (s: number) => (s < 90 ? `${Math.max(1, Math.round(s))} s` : `${Math.round(s / 60)} min`);

  // ---------- chats ----------

  function ago(ms: number): string {
    const m = (Date.now() - ms) / 60_000;
    if (m < 1) return 'just now';
    if (m < 60) return `${Math.floor(m)} min ago`;
    if (m < 60 * 24) return `${Math.floor(m / 60)} h ago`;
    if (m < 60 * 24 * 7) return `${Math.floor(m / 60 / 24)} d ago`;
    return new Date(ms).toLocaleDateString(undefined, { month: 'short', day: 'numeric', year: new Date(ms).getFullYear() === new Date().getFullYear() ? undefined : 'numeric' });
  }

  // ---------- delete ----------

  async function removeProject() {
    const p = project;
    if (!p || deleting) return;
    deleting = true;
    try {
      await api.deleteProject(p.id);
    } catch (err) {
      app.fail(err); // may be "deleted, but some chats could not be detached": the refresh below tells
    }
    try {
      await Promise.all([app.refreshProjects(), app.refreshConvs()]);
    } catch (err) {
      app.fail(err);
    }
    deleting = false;
    if (!app.projects.some((x) => x.id === p.id)) app.newChat();
  }
</script>

<div class="page">
  {#if !project}
    <div class="gone" in:fade={{ duration: 200 }}>
      <Icon name="folder" size={30} />
      <h2>This project isn't here any more</h2>
      <p>It may have been deleted. Your chats are untouched.</p>
      <button class="btn btn-ink" onclick={() => app.newChat()}>Start a new chat</button>
    </div>
  {:else}
    {#key project.id}
      <div class="inner" in:fly={{ y: 10, duration: 320, easing: cubicOut }}>
        <header class="head">
          <div class="titles">
            <div class="crumb"><Icon name="folder" size={14} />Project</div>

            {#if editing === 'name'}
              <input
                class="name-edit"
                aria-label="Project name"
                bind:value={draftText}
                onkeydown={editKey}
                onblur={commitEdit}
                {@attach focusSelect}
              />
            {:else}
              <button class="name" data-tip="Click to rename" data-tip-pos="bottom" onclick={() => startEdit('name')}>
                <span class="text">{project.name}</span>
                <Icon name="pencil" size={15} class="pen" />
              </button>
            {/if}

            {#if editing === 'desc'}
              <textarea
                class="desc-edit"
                rows="2"
                aria-label="Project description"
                placeholder="What is this project for?"
                bind:value={draftText}
                onkeydown={editKey}
                onblur={commitEdit}
                {@attach focusSelect}
              ></textarea>
            {:else}
              <button class="desc" class:empty={!project.description} onclick={() => startEdit('desc')}>
                {project.description || 'Add a short description'}
              </button>
            {/if}
          </div>

          <button class="btn btn-ember" onclick={() => app.newChat(project.id)}>
            <Icon name="message-square-plus" size={16} />New chat in project
          </button>
        </header>

        <!-- Instructions -->
        <section class="card glass-flat">
          <div class="card-head">
            <h3>Instructions</h3>
            {#if savedTick}
              <span class="saved" transition:fade={{ duration: 200 }}><Icon name="check" size={14} animate />Saved</span>
            {/if}
          </div>
          <textarea
            class="field instr"
            rows="5"
            placeholder="How should answers sound? What should the model always know, or never do?"
            bind:value={instr}
            onblur={saveInstr}
          ></textarea>
          <p class="hint">Added to the system prompt of every chat in this project. Saves when you click away.</p>
        </section>

        <!-- Knowledge -->
        <section class="card glass-flat">
          <div class="card-head">
            <h3>Knowledge</h3>
            <button class="btn btn-glass sm" disabled={adding} onclick={addFiles}>
              <Icon name={adding ? 'loader-circle' : 'plus'} size={14} />Add files
            </button>
          </div>

          {#if project.files.length === 0}
            <p class="empty">Nothing here yet. Add notes, specs, code, or PDF/DOCX/XLSX/CSV documents and every chat in this project can read them.</p>
          {:else}
            <ul class="files">
              {#each project.files as f (f.name)}
                <li class="file" animate:flip={{ duration: 260, easing: cubicOut }} out:slide={{ duration: 200, easing: cubicOut }} in:fly={{ y: -6, duration: 240, easing: cubicOut }}>
                  <Icon name="file-text" size={17} class="ficon" />
                  <span class="fname">{f.name}</span>
                  <span class="fmeta tnum">{fmtSize(f.size)} · {fmtChars(f.text?.length ?? 0)} · ~{fmtTok(estimateTokensFromChars(f.text?.length ?? 0))} tok</span>
                  <IconButton icon="x" label="Remove {f.name}" size="sm" tipPos="left" onclick={() => removeFile(f.name)} />
                </li>
              {/each}
            </ul>

            <div class="budget" class:heavy>
              <div class="budget-row tnum">
                <span><b>≈ {fmtTok(tokens)} tokens</b> in every chat</span>
                <span class="muted">{Math.round((tokens / ctxSize) * 100)}% of the {Math.round(ctxSize / 1024)}K context</span>
              </div>
              <div class="meter"><i style:width="{Math.min(100, (tokens / ctxSize) * 100)}%"></i></div>
            </div>

            {#if heavy}
              <div class="warn" transition:slide={{ duration: 240, easing: cubicOut }}>
                <Icon name="circle-alert" size={16} />
                <p>
                  That is a lot to read before every reply: the local model's context is {Math.round(ctxSize / 1024)}K, and each token adds prompt time{promptTps > 0
                    ? `, roughly ${fmtSecs(tokens / promptTps)} at ${Math.round(promptTps)} tok/s`
                    : ''}. Trim files the chats do not need.
                </p>
              </div>
            {/if}
          {/if}
        </section>

        <!-- Chats -->
        <section class="card glass-flat">
          <div class="card-head">
            <h3>Chats</h3>
            {#if chats.length}<span class="count tnum">{chats.length}</span>{/if}
          </div>
          {#if chats.length === 0}
            <p class="empty">No chats yet. Start one above and it will be listed here.</p>
          {:else}
            <ul class="chats">
              {#each chats as c (c.id)}
                <li>
                  <button class="chat" onclick={() => app.openConversation(c.id)}>
                    <span class="ctitle">{c.title || 'New chat'}</span>
                    <span class="cmeta tnum">{c.messageCount} {c.messageCount === 1 ? 'message' : 'messages'} · {ago(c.updatedAt)}</span>
                  </button>
                </li>
              {/each}
            </ul>
          {/if}
        </section>

        <!-- Delete -->
        <div class="danger">
          {#if confirmDelete}
            <div class="confirm" in:fly={{ y: 6, duration: 200, easing: cubicOut }}>
              <p>
                Delete “{project.name}”? {chats.length
                  ? `Its ${chats.length} ${chats.length === 1 ? 'chat stays' : 'chats stay'} in your list, without the project's instructions and knowledge.`
                  : 'Its instructions and knowledge go with it.'}
              </p>
              <div class="confirm-btns">
                <button class="btn btn-ghost sm" disabled={deleting} onclick={() => (confirmDelete = false)}>Cancel</button>
                <button class="btn sm yes" disabled={deleting} onclick={removeProject}>
                  {#if deleting}<Icon name="loader-circle" size={13} />{/if}Delete project
                </button>
              </div>
            </div>
          {:else}
            <button class="btn btn-danger sm" onclick={() => (confirmDelete = true)}><Icon name="trash-2" size={14} />Delete project</button>
          {/if}
        </div>
      </div>
    {/key}
  {/if}
</div>

<style>
  .page {
    height: 100%;
    overflow-y: auto;
  }
  .inner {
    max-width: 780px;
    margin: 0 auto;
    padding: 40px 32px 72px;
    display: flex;
    flex-direction: column;
    gap: 16px;
  }

  /* ---------- header ---------- */
  .head {
    display: flex;
    align-items: flex-start;
    gap: 20px;
    margin-bottom: 6px;
  }
  .titles {
    flex: 1;
    min-width: 0;
    margin-left: -10px; /* the editable fields carry 10px of padding; the text lines up with the cards' edge */
  }
  .crumb {
    display: flex;
    align-items: center;
    gap: 6px;
    margin: 0 0 4px 10px;
    font-size: 12px;
    font-weight: 650;
    letter-spacing: 0.02em;
    text-transform: uppercase;
    color: var(--ink-3);
  }

  .name,
  .name-edit {
    display: flex;
    align-items: center;
    gap: 10px;
    width: 100%;
    margin: 0 0 0 0;
    padding: 2px 10px;
    border-radius: 12px;
    font-size: 28px;
    font-weight: 700;
    letter-spacing: -0.025em;
    line-height: 1.25;
    text-align: left;
    color: var(--ink);
  }
  .name {
    transition: background 0.15s;
  }
  .name .text {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .name :global(.pen) {
    color: var(--ink-4);
    opacity: 0;
    transition: opacity 0.15s;
  }
  .name:hover {
    background: var(--hover);
  }
  .name:hover :global(.pen) {
    opacity: 1;
  }
  .name-edit,
  .desc-edit {
    border: 0;
    background: var(--glass-strong);
    box-shadow: inset 0 0 0 1px var(--ember-line), 0 0 0 4px var(--ember-soft);
  }

  .desc,
  .desc-edit {
    display: block;
    width: 100%;
    margin: 2px 0 0;
    padding: 4px 10px;
    border-radius: 10px;
    font-size: 14px;
    line-height: 1.5;
    text-align: left;
    color: var(--ink-2);
  }
  .desc {
    transition: background 0.15s, color 0.15s;
  }
  .desc:hover {
    background: var(--hover);
  }
  .desc.empty {
    color: var(--ink-4);
  }
  .desc-edit {
    resize: none;
    font-family: inherit;
  }

  /* ---------- cards ---------- */
  .card {
    padding: 18px 20px 20px;
    border-radius: var(--radius-lg);
  }
  .card-head {
    display: flex;
    align-items: center;
    gap: 10px;
    min-height: 28px;
    margin-bottom: 10px;
  }
  h3 {
    margin: 0;
    margin-right: auto;
    font-size: 14.5px;
    font-weight: 650;
    letter-spacing: -0.01em;
  }
  .count {
    font-size: 12.5px;
    font-weight: 600;
    color: var(--ink-3);
  }
  .saved {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    font-size: 12.5px;
    font-weight: 600;
    color: var(--green);
  }
  .instr {
    min-height: 120px;
  }
  .empty {
    margin: 0;
    padding: 6px 2px 2px;
    font-size: 13.5px;
    color: var(--ink-3);
  }

  /* ---------- knowledge ---------- */
  .files {
    list-style: none;
    margin: 0;
    padding: 0;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }
  .file {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 3px 4px 3px 10px;
    border-radius: 12px;
    transition: background 0.12s;
  }
  .file:hover {
    background: var(--hover);
  }
  .file :global(.ficon) {
    color: var(--ink-3);
  }
  .fname {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-size: 13.5px;
    font-weight: 550;
  }
  .fmeta {
    flex: none;
    font-size: 12px;
    color: var(--ink-3);
  }

  .budget {
    margin-top: 14px;
  }
  .budget-row {
    display: flex;
    justify-content: space-between;
    gap: 12px;
    margin-bottom: 7px;
    font-size: 12.5px;
    color: var(--ink-2);
  }
  .budget-row b {
    font-weight: 650;
    transition: color 0.3s;
  }
  .heavy .budget-row b {
    color: var(--amber);
  }
  .meter {
    height: 4px;
    border-radius: 4px;
    background: var(--track);
    overflow: hidden;
  }
  .meter i {
    display: block;
    height: 100%;
    border-radius: 4px;
    background: var(--ink-3);
    transition: width 0.5s var(--ease-out), background 0.3s;
  }
  .heavy .meter i {
    background: var(--amber);
  }
  .warn {
    display: flex;
    gap: 10px;
    margin-top: 12px;
    padding: 11px 14px;
    border-radius: var(--radius-md);
    background: color-mix(in srgb, var(--amber) 12%, transparent);
    box-shadow: inset 0 0 0 1px color-mix(in srgb, var(--amber) 35%, transparent);
    color: var(--ink-2);
  }
  .warn :global(.icon) {
    margin-top: 2px;
    color: var(--amber);
  }
  .warn p {
    margin: 0;
    font-size: 13px;
    line-height: 1.5;
  }

  /* ---------- chats ---------- */
  .chats {
    list-style: none;
    margin: 0;
    padding: 0;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }
  .chat {
    display: flex;
    align-items: baseline;
    gap: 14px;
    width: 100%;
    padding: 9px 10px;
    border-radius: 12px;
    text-align: left;
    transition: background 0.12s;
  }
  .chat:hover {
    background: var(--hover);
  }
  .chat:active {
    background: var(--press);
  }
  .ctitle {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-size: 14px;
    font-weight: 550;
  }
  .cmeta {
    flex: none;
    font-size: 12px;
    color: var(--ink-3);
  }

  /* ---------- delete ---------- */
  .danger {
    margin-top: 8px;
    padding-left: 2px;
  }
  .confirm {
    display: flex;
    align-items: center;
    gap: 16px;
    padding: 12px 14px 12px 16px;
    border-radius: var(--radius-md);
    background: var(--red-soft);
    box-shadow: inset 0 0 0 1px color-mix(in srgb, var(--red) 30%, transparent);
  }
  .confirm p {
    flex: 1;
    margin: 0;
    font-size: 13px;
    line-height: 1.5;
    color: var(--ink-2);
  }
  .confirm-btns {
    display: flex;
    gap: 4px;
    flex: none;
  }
  .yes {
    background: var(--red);
    color: #fff;
  }
  .yes:hover:not(:disabled) {
    background: color-mix(in srgb, var(--red) 88%, #000);
  }

  /* ---------- project missing ---------- */
  .gone {
    height: 100%;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 8px;
    padding: 40px;
    text-align: center;
    color: var(--ink-3);
  }
  .gone h2 {
    margin: 6px 0 0;
    font-size: 17px;
    font-weight: 650;
    color: var(--ink);
  }
  .gone p {
    margin: 0 0 12px;
    font-size: 13.5px;
  }
</style>
