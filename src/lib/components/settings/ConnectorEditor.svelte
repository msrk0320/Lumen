<script lang="ts">
  // Add or edit a connector in a glass sheet over the settings area.
  // Paste mode: JSON in Claude / Cursor format or a command line, parsed live by the backend.
  // Form mode: the fields by hand. `server` set = editing that connector (its name stays fixed).
  import { fade, fly } from 'svelte/transition';
  import { cubicOut } from 'svelte/easing';
  import { flip } from 'svelte/animate';
  import { untrack } from 'svelte';
  import { app } from '$lib/state.svelte';
  import { api, errText } from '$lib/api';
  import type { McpServerConfig, McpServerView } from '$lib/types';
  import Icon from '../Icon.svelte';
  import IconButton from '../IconButton.svelte';
  import Segmented from '../Segmented.svelte';
  import { configFromForm, formFromConfig, summarize, type FormValues, type Kind } from './connector-form';
  import { ms } from './util';

  interface Props {
    /** The connector being edited; null adds a new one. */
    server: McpServerView | null;
    onclose: () => void;
  }
  let { server, onclose }: Props = $props();

  type Mode = 'paste' | 'form';
  const MODES: { value: Mode; label: string }[] = [
    { value: 'paste', label: 'Paste' },
    { value: 'form', label: 'Form' },
  ];
  const KINDS: { value: Kind; label: string }[] = [
    { value: 'command', label: 'Command' },
    { value: 'url', label: 'URL' },
  ];
  const EMPTY: FormValues = { kind: 'command', command: '', args: '', env: '', cwd: '', timeout: '', url: '', headers: '' };

  const editing = untrack(() => server !== null);
  const seed: FormValues = untrack(() => (server ? formFromConfig(server.config) : EMPTY));
  const fixedName = untrack(() => server?.name ?? '');

  let mode = $state<Mode>(editing ? 'form' : 'paste');
  let name = $state(fixedName);
  let form = $state<FormValues>({ ...seed });

  // ---- paste mode ----
  let pasteText = $state('');
  let parsed = $state<Record<string, McpServerConfig> | null>(null);
  let parseError = $state('');
  let parsing = $state(false);
  let ticket = 0;

  $effect(() => {
    const text = pasteText.trim();
    const mine = ++ticket;
    if (!text) {
      parsed = null;
      parseError = '';
      parsing = false;
      return;
    }
    parsing = true;
    // Wait for a pause in typing before asking the backend.
    const t = setTimeout(async () => {
      try {
        const r = await api.mcpParse(text);
        if (mine !== ticket) return;
        parsed = r;
        parseError = Object.keys(r).length ? '' : 'No server found in that text.';
      } catch (err) {
        if (mine !== ticket) return;
        parsed = null;
        parseError = errText(err);
      } finally {
        if (mine === ticket) parsing = false;
      }
    }, 350);
    return () => clearTimeout(t);
  });

  const exists = (n: string) => app.mcp.some((s) => s.name.toLowerCase() === n.trim().toLowerCase());
  const entries = $derived(Object.entries(parsed ?? {}));
  const fresh = $derived(entries.filter(([n]) => editing || !exists(n)));

  // ---- form mode ----
  const built = $derived(configFromForm(form, server?.config));
  const nameError = $derived(
    editing || !name.trim() ? '' : exists(name) ? 'A connector with that name already exists.' : '',
  );
  const formOk = $derived(!!built.config && !!name.trim() && !nameError);
  const pasteOk = $derived(!parsing && (editing ? entries.length === 1 : fresh.length > 0));
  const canSave = $derived(mode === 'paste' ? pasteOk : formOk);
  const dirty = $derived(pasteText.trim() !== '' || name !== fixedName || JSON.stringify(form) !== JSON.stringify(seed));

  let saving = $state(false);
  let saveError = $state('');

  function setMode(m: Mode) {
    // One server pasted: carry it over so "paste, then tweak in the form" works.
    if (m === 'form' && mode === 'paste' && entries.length === 1) {
      const [n, c] = entries[0];
      if (!editing) name = n;
      form = formFromConfig(c);
    }
    saveError = '';
    mode = m;
  }

  const withDefaults = (c: McpServerConfig, enabled: boolean, toolPolicies: McpServerConfig['toolPolicies']): McpServerConfig => ({
    ...c, enabled, toolPolicies,
  });

  async function save() {
    if (!canSave || saving) return;
    saving = true;
    saveError = '';
    try {
      if (mode === 'paste' && !editing) {
        const todo = [...fresh]; // `fresh` shrinks as the backend reports each new connector
        for (const [n, c] of todo) await api.mcpAdd(n, withDefaults(c, true, {}));
        app.toast(`Added ${todo.map(([n]) => n).join(', ')}.`, 'ok');
      } else if (mode === 'paste' && server) {
        await api.mcpUpdate(server.name, withDefaults(entries[0][1], server.config.enabled, server.config.toolPolicies));
        app.toast(`Updated ${server.name}.`, 'ok');
      } else if (built.config && server) {
        await api.mcpUpdate(server.name, built.config);
        app.toast(`Updated ${server.name}.`, 'ok');
      } else if (built.config) {
        await api.mcpAdd(name.trim(), { ...built.config, enabled: true });
        app.toast(`Added ${name.trim()}.`, 'ok');
      }
      onclose();
    } catch (err) {
      saveError = errText(err);
    } finally {
      saving = false;
    }
  }

  const label = $derived(
    saving ? 'Saving…' : editing ? 'Save changes' : mode === 'paste' && fresh.length > 1 ? `Add ${fresh.length} connectors` : 'Add connector',
  );

  // ---- dialog behaviour ----
  let sheet: HTMLDivElement | undefined = $state();

  function onkeydown(e: KeyboardEvent) {
    if (e.key === 'Escape') {
      e.stopPropagation();
      onclose();
    } else if (e.key === 'Enter' && (e.ctrlKey || e.metaKey)) {
      e.preventDefault();
      void save();
    } else if (e.key === 'Tab' && sheet) {
      const items = [...sheet.querySelectorAll<HTMLElement>('button:not(:disabled), input:not(:disabled), textarea:not(:disabled)')].filter(
        (el) => el.offsetParent !== null,
      );
      if (!items.length) return;
      const first = items[0];
      const last = items[items.length - 1];
      if (e.shiftKey && document.activeElement === first) {
        e.preventDefault();
        last.focus();
      } else if (!e.shiftKey && document.activeElement === last) {
        e.preventDefault();
        first.focus();
      }
    }
  }

  const focusNow = (el: HTMLElement) => el.focus({ preventScroll: true });
</script>

<div
  class="overlay"
  role="presentation"
  transition:fade={{ duration: ms(160) }}
  onpointerdown={(e) => {
    if (e.target === e.currentTarget && !dirty) onclose();
  }}
>
  <div
    class="sheet glass-strong"
    role="dialog"
    aria-modal="true"
    aria-labelledby="ce-title"
    tabindex="-1"
    bind:this={sheet}
    {onkeydown}
    in:fly={{ y: 18, duration: ms(300), easing: cubicOut }}
    out:fly={{ y: 8, duration: ms(140), easing: cubicOut }}
  >
    <header class="top">
      <h2 id="ce-title">{editing ? `Edit ${fixedName}` : 'Add connector'}</h2>
      <Segmented size="sm" options={MODES} value={mode} onchange={setMode} />
      <IconButton icon="x" label="Close" size="sm" onclick={onclose} />
    </header>

    <form
      class="body"
      onsubmit={(e) => {
        e.preventDefault();
        void save();
      }}
    >
      {#if mode === 'paste'}
        <label class="label" for="ce-paste">Paste a config or a command</label>
        <textarea
          id="ce-paste"
          class="field mono paste"
          spellcheck="false"
          autocomplete="off"
          placeholder={'{\n  "mcpServers": {\n    "blender": { "command": "uvx", "args": ["blender-mcp"] }\n  }\n}'}
          bind:value={pasteText}
          {@attach focusNow}
        ></textarea>
        <p class="hint">
          JSON in the Claude or Cursor format, one server on its own, or just a command line such as
          <code>npx -y @upstash/context7-mcp</code>.
        </p>

        <div class="result" aria-live="polite">
          {#if parseError}
            <p class="problem"><Icon name="circle-alert" size={15} />{parseError}</p>
          {:else if entries.length}
            <ul class="chips">
              {#each entries as [n, c] (n)}
                {@const dup = !editing && exists(n)}
                <li class="chip" class:dup animate:flip={{ duration: ms(240) }} in:fly={{ y: 6, duration: ms(220), easing: cubicOut }}>
                  <Icon name={c.command ? 'terminal' : 'globe'} size={14} />
                  <b>{n}</b>
                  <span class="mono">{summarize(c)}</span>
                  {#if dup}<em>already added</em>{/if}
                </li>
              {/each}
            </ul>
            {#if editing && entries.length > 1}
              <p class="problem"><Icon name="circle-alert" size={15} />Paste a single server to replace {fixedName}.</p>
            {/if}
          {:else if parsing}
            <p class="quiet"><Icon name="loader-circle" size={14} />Reading…</p>
          {/if}
        </div>
      {:else}
        <div class="grid two top-row">
          <div>
            <label class="label" for="ce-name">Name</label>
            <input
              id="ce-name"
              class="field"
              type="text"
              spellcheck="false"
              autocomplete="off"
              placeholder="blender"
              disabled={editing}
              bind:value={name}
              {@attach (el: HTMLElement) => {
                if (!editing) focusNow(el);
              }}
            />
            {#if nameError}<p class="err">{nameError}</p>{:else if editing}<p class="hint">The name is fixed. Remove and add again to rename.</p>{/if}
          </div>
          <div>
            <span class="label" id="ce-kind">Runs as</span>
            <div role="group" aria-labelledby="ce-kind">
              <Segmented options={KINDS} value={form.kind} onchange={(kind) => (form.kind = kind)} />
            </div>
          </div>
        </div>

        {#if form.kind === 'command'}
          <div class="field-block">
            <label class="label" for="ce-command">Command</label>
            <input
              id="ce-command"
              class="field mono"
              type="text"
              spellcheck="false"
              autocomplete="off"
              placeholder="uvx"
              bind:value={form.command}
              {@attach (el: HTMLElement) => {
                if (editing) focusNow(el);
              }}
            />
          </div>
          <div class="field-block">
            <label class="label" for="ce-args">Arguments</label>
            <textarea id="ce-args" class="field mono small" spellcheck="false" placeholder="blender-mcp" bind:value={form.args}></textarea>
            <p class="hint">One argument per line. Spaces inside a line stay in that one argument.</p>
          </div>
          <div class="field-block">
            <label class="label" for="ce-env">Environment</label>
            <textarea id="ce-env" class="field mono small" spellcheck="false" placeholder="BLENDER_PORT=9876" bind:value={form.env}></textarea>
            {#if built.errors.env}<p class="err">{built.errors.env}</p>{:else}<p class="hint">KEY=VALUE, one per line.</p>{/if}
          </div>
          <div class="grid two">
            <div>
              <label class="label" for="ce-cwd">Working folder</label>
              <input id="ce-cwd" class="field mono" type="text" spellcheck="false" placeholder="Optional" bind:value={form.cwd} />
            </div>
            <div>
              <label class="label" for="ce-timeout">Timeout (seconds)</label>
              <input id="ce-timeout" class="field" type="text" inputmode="decimal" placeholder="Default" bind:value={form.timeout} />
              {#if built.errors.timeout}<p class="err">{built.errors.timeout}</p>{/if}
            </div>
          </div>
        {:else}
          <div class="field-block">
            <label class="label" for="ce-url">URL</label>
            <input
              id="ce-url"
              class="field mono"
              type="text"
              spellcheck="false"
              autocomplete="off"
              placeholder="https://example.com/mcp"
              bind:value={form.url}
              {@attach (el: HTMLElement) => {
                if (editing) focusNow(el);
              }}
            />
            {#if form.url.trim() && built.errors.url}<p class="err">{built.errors.url}</p>{:else}<p class="hint">A streamable HTTP MCP endpoint.</p>{/if}
          </div>
          <div class="field-block">
            <label class="label" for="ce-headers">Headers</label>
            <textarea id="ce-headers" class="field mono small" spellcheck="false" placeholder="Authorization: Bearer …" bind:value={form.headers}></textarea>
            {#if built.errors.headers}<p class="err">{built.errors.headers}</p>{:else}<p class="hint">Name: value, one per line. Optional.</p>{/if}
          </div>
          <div class="grid two">
            <div>
              <label class="label" for="ce-timeout-url">Timeout (seconds)</label>
              <input id="ce-timeout-url" class="field" type="text" inputmode="decimal" placeholder="Default" bind:value={form.timeout} />
              {#if built.errors.timeout}<p class="err">{built.errors.timeout}</p>{/if}
            </div>
          </div>
        {/if}
      {/if}

      <button type="submit" hidden>Save</button>
    </form>

    <footer class="foot">
      <p class="status" aria-live="polite">
        {#if saveError}<span class="problem"><Icon name="circle-alert" size={15} />{saveError}</span>{/if}
      </p>
      <button class="btn btn-ghost" type="button" onclick={onclose}>Cancel</button>
      <button class="btn btn-ink" type="button" disabled={!canSave || saving} onclick={save}>
        {#if saving}<Icon name="loader-circle" size={15} />{/if}{label}
      </button>
    </footer>
  </div>
</div>

<style>
  .overlay {
    position: absolute;
    inset: 0;
    z-index: 40;
    display: grid;
    place-items: center;
    padding: 28px;
    overflow-y: auto;
    overscroll-behavior: contain; /* wheel never scrolls the page behind */
    background: color-mix(in srgb, var(--ground) 52%, transparent);
    backdrop-filter: blur(8px) saturate(1.2);
  }
  .sheet {
    display: flex;
    flex-direction: column;
    width: min(660px, 100%);
    max-height: 100%;
    border-radius: var(--radius-xl);
    overflow: hidden;
    backdrop-filter: none; /* the overlay already blurs the page */
  }
  .top {
    flex: none;
    display: flex;
    align-items: center;
    gap: 14px;
    padding: 18px 20px 14px 26px;
  }
  .top h2 {
    flex: 1;
    min-width: 0;
    margin: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-size: 17px;
    font-weight: 700;
    letter-spacing: -0.015em;
  }
  .top :global(.seg) {
    width: 140px;
  }
  .body {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    padding: 4px 26px 20px;
  }
  .mono {
    font-family: var(--mono);
    font-size: 12.5px;
  }
  .paste {
    min-height: 150px;
    max-height: 300px;
    field-sizing: content;
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }
  .field:disabled {
    color: var(--ink-3);
    cursor: default;
  }
  .small {
    min-height: 62px;
    max-height: 160px;
    field-sizing: content;
    white-space: pre;
    overflow-x: auto;
  }
  .hint code {
    font: 12px var(--mono);
    color: var(--ink-2);
  }
  .field-block {
    margin-top: 16px;
  }
  .grid.two {
    display: grid;
    grid-template-columns: minmax(0, 1fr) minmax(0, 1fr);
    gap: 16px;
    margin-top: 16px;
  }
  .top-row {
    margin-top: 6px;
  }
  .err {
    margin: 6px 2px 0;
    font-size: 12px;
    color: var(--red);
  }
  .result {
    margin-top: 14px;
    min-height: 24px;
  }
  .chips {
    display: grid;
    gap: 6px;
    margin: 0;
    padding: 0;
    list-style: none;
  }
  .chip {
    display: flex;
    align-items: center;
    gap: 9px;
    min-width: 0;
    padding: 8px 12px;
    border-radius: var(--radius-sm);
    background: var(--green-soft);
    box-shadow: inset 0 0 0 1px color-mix(in srgb, var(--green) 28%, transparent);
    font-size: 13px;
    color: var(--green);
  }
  .chip b {
    flex: none;
    font-weight: 650;
    color: var(--ink);
  }
  .chip .mono {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    color: var(--ink-3);
  }
  .chip em {
    flex: none;
    font-style: normal;
    font-size: 11.5px;
    font-weight: 650;
    color: var(--amber);
  }
  .chip.dup {
    background: var(--hover);
    box-shadow: inset 0 0 0 1px var(--line);
    color: var(--ink-4);
  }
  .chip.dup b {
    color: var(--ink-3);
  }
  .problem {
    display: flex;
    align-items: flex-start;
    gap: 8px;
    margin: 8px 0 0;
    font-size: 12.5px;
    line-height: 1.45;
    color: var(--red);
    overflow-wrap: anywhere;
    user-select: text;
  }
  .problem :global(.icon) {
    margin-top: 1px;
  }
  .quiet {
    display: flex;
    align-items: center;
    gap: 8px;
    margin: 0;
    font-size: 12.5px;
    color: var(--ink-3);
  }
  .foot {
    flex: none;
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 14px 20px 18px 26px;
    border-top: 1px solid var(--line);
  }
  .status {
    flex: 1;
    min-width: 0;
    margin: 0;
  }
  .status .problem {
    margin: 0;
  }
</style>
