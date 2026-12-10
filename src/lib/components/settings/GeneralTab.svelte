<script lang="ts">
  import { app } from '$lib/state.svelte';
  import type { Settings, Theme } from '$lib/types';
  import Segmented from '../Segmented.svelte';
  import Toggle from '../Toggle.svelte';
  import PageHeader from './PageHeader.svelte';
  import Card from './Card.svelte';
  import Row from './Row.svelte';
  import Slider from './Slider.svelte';
  import SavedTick from './SavedTick.svelte';
  import { saveVerified } from './util';

  let { settings }: { settings: Settings } = $props();

  const THEMES: { value: Theme; label: string }[] = [
    { value: 'light', label: 'Light' },
    { value: 'dark', label: 'Dark' },
    { value: 'system', label: 'System' },
  ];
  const CLOSE_OPTIONS: { value: 'ask' | 'tray' | 'quit'; label: string }[] = [
    { value: 'ask', label: 'Ask me' },
    { value: 'tray', label: 'Minimize to tray' },
    { value: 'quit', label: 'Quit' },
  ];
  const STYLE_PRESETS = [
    { label: 'Clear & concise', text: 'Be concise, direct, and easy to follow. Skip unnecessary filler.' },
    { label: 'Simple everyday terms', text: 'Explain things in plain, everyday language without technical jargon unless I ask.' },
    { label: 'Step-by-step teacher', text: 'Walk me through answers step by step with concrete examples.' },
    { label: 'Careful editor', text: 'Help me write clearly and naturally. Fix grammar and improve flow without changing my voice.' },
  ];

  // Local copies follow the saved value until the user edits; autosave happens on blur.
  let name = $derived(settings.userName);
  let instructions = $derived(settings.instructions);
  let fontSize = $derived(settings.fontSize);
  let nameSaved = $state(0);
  let instructionsSaved = $state(0);

  async function commitName() {
    const v = name.trim();
    name = v;
    if (v !== settings.userName && (await saveVerified({ userName: v }))) nameSaved = Date.now();
  }

  async function commitInstructions() {
    if (instructions !== settings.instructions && (await saveVerified({ instructions }))) instructionsSaved = Date.now();
  }

  async function pickStyle(text: string) {
    instructions = text;
    if (await saveVerified({ instructions: text })) instructionsSaved = Date.now();
  }

  // Live: the CSS variable moves while dragging; the save happens on release.
  function previewFont(v: number) {
    fontSize = v;
    document.documentElement.style.setProperty('--chat-size', `${v}px`);
  }
</script>

<PageHeader title="General" description="You, and how Lumen looks and behaves." />

<div class="stack">
  <Card title="About you">
    <Row title="Your name" hint="Lumen greets you with it and tells the model who it is talking to." labelFor="set-name">
      <div class="name">
        <input
          id="set-name"
          class="field"
          type="text"
          autocomplete="off"
          spellcheck="false"
          placeholder="What should Lumen call you?"
          value={name}
          oninput={(e) => (name = e.currentTarget.value)}
          onblur={commitName}
          onkeydown={(e) => e.key === 'Enter' && e.currentTarget.blur()}
        />
      </div>
      {#snippet aside()}<SavedTick stamp={nameSaved} />{/snippet}
    </Row>

    <Row
      stack
      title="Personal instructions"
      hint="Choose a quick style or type how you want the AI to reply in every chat."
      labelFor="set-instructions"
    >
      <div class="styles">
        {#each STYLE_PRESETS as p (p.label)}
          <button
            class="style-chip"
            class:active={instructions.trim() === p.text}
            type="button"
            onclick={() => pickStyle(p.text)}
          >
            {p.label}
          </button>
        {/each}
      </div>
      <textarea
        id="set-instructions"
        class="field instructions"
        placeholder="For example: Explain things simply, skip filler, and ask before guessing."
        spellcheck="true"
        value={instructions}
        oninput={(e) => (instructions = e.currentTarget.value)}
        onblur={commitInstructions}
      ></textarea>
      {#snippet aside()}<SavedTick stamp={instructionsSaved} />{/snippet}
    </Row>
  </Card>

  <Card title="Appearance">
    <Row title="Theme" hint="System follows Windows.">
      <Segmented options={THEMES} value={settings.theme} onchange={(theme) => app.saveSettings({ theme })} />
    </Row>

    <Row stack title="Chat text size" hint="Changes as you drag.">
      <div class="size">
        <span class="end tnum" style:font-size="12px">13</span>
        <Slider
          value={fontSize}
          min={13}
          max={19}
          label="Chat text size"
          oninput={previewFont}
          onchange={(fontSize) => app.saveSettings({ fontSize })}
        />
        <span class="end tnum" style:font-size="17px">19</span>
        <span class="read tnum">{fontSize} px</span>
      </div>
      <p class="preview" style:font-size="{fontSize}px">
        Replies read like this. The quick brown fox jumps over the lazy dog, then asks what to build next.
      </p>
    </Row>

    <Row title="Animated background" hint="Slow drifting colour behind the glass. Turn it off to save a little GPU while the model is running.">
      <Toggle label="Animated background" checked={settings.animatedBackground} onchange={(animatedBackground) => app.saveSettings({ animatedBackground })} />
    </Row>
  </Card>

  <Card title="Behaviour">
    <Row
      title="Send with Enter"
      hint={settings.sendWithEnter
        ? 'Enter sends. Shift+Enter starts a new line.'
        : 'Ctrl+Enter sends. Enter starts a new line.'}
    >
      <Toggle label="Send with Enter" checked={settings.sendWithEnter} onchange={(sendWithEnter) => app.saveSettings({ sendWithEnter })} />
    </Row>

    <Row title="When closing the window" hint="Ask lets you choose whether to keep Lumen in the system tray or quit and stop the local model server.">
      <Segmented
        size="sm"
        options={CLOSE_OPTIONS}
        value={settings.closeBehavior ?? 'ask'}
        onchange={(closeBehavior) => app.saveSettings({ closeBehavior, closeToTray: closeBehavior === 'tray' })}
      />
    </Row>
  </Card>
</div>

<style>
  .stack {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 16px;
  }
  .name {
    width: 300px;
  }
  .instructions {
    min-height: 120px;
    max-height: 320px;
    field-sizing: content;
  }
  .styles {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
    margin-bottom: 6px;
  }
  .style-chip {
    padding: 4px 10px;
    border-radius: 999px;
    font-size: 12px;
    font-weight: 600;
    color: var(--ink-2);
    background: var(--glass-flat);
    box-shadow: inset 0 0 0 1px var(--line);
    transition: background 0.18s, box-shadow 0.18s, color 0.18s;
  }
  .style-chip:hover {
    color: var(--ink);
    background: var(--glass-strong);
  }
  .style-chip.active {
    color: var(--ember-text);
    background: var(--ember-soft);
    box-shadow: inset 0 0 0 1px var(--ember-line);
  }
  .size {
    display: grid;
    grid-template-columns: auto minmax(0, 1fr) auto 52px;
    align-items: center;
    gap: 12px;
  }
  .end {
    color: var(--ink-4);
    font-weight: 600;
  }
  .read {
    text-align: right;
    font-size: 13px;
    font-weight: 650;
    color: var(--ink-2);
  }
  .preview {
    margin: 0;
    padding: 12px 16px;
    border-radius: var(--radius-md);
    background: var(--code-bg);
    box-shadow: inset 0 0 0 1px var(--line);
    line-height: 1.68;
    color: var(--ink);
    transition: font-size 0.12s;
  }
</style>
