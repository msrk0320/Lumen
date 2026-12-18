<script lang="ts">
  import { fade } from 'svelte/transition';
  import { app } from '$lib/state.svelte';
  import { attachmentEstimate } from '$lib/time';
  import type { UserMsg } from '$lib/types';
  import Icon from '../Icon.svelte';
  import IconButton from '../IconButton.svelte';

  interface Props {
    msg: UserMsg;
    /** Editing is allowed when no reply is running. */
    canEdit: boolean;
  }
  let { msg, canEdit }: Props = $props();
  let editing = $state(false);
  let draft = $state('');
  let copied = $state(false);
  let area = $state<HTMLTextAreaElement>();

  export function startEdit() {
    if (!canEdit) return;
    draft = msg.text;
    editing = true;
    queueMicrotask(() => {
      area?.focus();
      area?.setSelectionRange(draft.length, draft.length);
    });
  }

  function save() {
    const t = draft.trim();
    if (!t) return;
    editing = false;
    if (t !== msg.text) app.editAndResend(msg.id, t);
  }

  function copy() {
    navigator.clipboard.writeText(msg.text);
    copied = true;
    setTimeout(() => (copied = false), 1400);
  }

  function autosize(el: HTMLTextAreaElement) {
    const fit = () => {
      el.style.height = 'auto';
      el.style.height = `${Math.min(el.scrollHeight, 420)}px`;
    };
    fit();
    el.addEventListener('input', fit);
    return () => el.removeEventListener('input', fit);
  }
</script>

<div class="user" in:fade={{ duration: 180 }}>
  {#if msg.attachments.length}
    <div class="files">
      {#each msg.attachments as a, i (i)}
        {#if a.kind === 'image' && a.dataUrl}
          <img class="thumb" src={a.dataUrl} alt={a.name} />
        {:else}
          <span class="file"><Icon name="file-text" size={15} /> <span class="fname">{a.name}</span> <span class="muted">{attachmentEstimate(a.kind, a.text?.length, a.size)}</span></span>
        {/if}
      {/each}
    </div>
  {/if}

  {#if editing}
    <div class="edit glass-flat">
      <textarea
        bind:this={area}
        bind:value={draft}
        {@attach autosize}
        onkeydown={(e) => {
          if (e.key === 'Enter' && !e.shiftKey) {
            e.preventDefault();
            save();
          }
          if (e.key === 'Escape') editing = false;
        }}
      ></textarea>
      <div class="edit-btns">
        <span class="muted hint-sm">Everything after this message will be replaced.</span>
        <button class="btn btn-ghost sm" onclick={() => (editing = false)}>Cancel</button>
        <button class="btn btn-ink sm" onclick={save} disabled={!draft.trim()}>Save and send</button>
      </div>
    </div>
  {:else if msg.text}
    <div class="bubble">{msg.text}</div>
  {/if}

  {#if !editing}
    <div class="actions">
      <IconButton icon={copied ? 'check' : 'copy'} label={copied ? 'Copied' : 'Copy'} size="sm" onclick={copy} />
      {#if canEdit}
        <IconButton icon="pencil" label="Edit" size="sm" onclick={startEdit} />
      {/if}
    </div>
  {/if}
</div>

<style>
  .user {
    display: flex;
    flex-direction: column;
    align-items: flex-end;
    margin: 18px 0 6px;
  }
  .files {
    display: flex;
    flex-wrap: wrap;
    justify-content: flex-end;
    gap: 6px;
    margin-bottom: 6px;
    max-width: 85%;
  }
  .thumb {
    height: 88px;
    max-width: 200px;
    object-fit: cover;
    border-radius: 14px;
    box-shadow: var(--glass-rim), var(--glass-shadow-sm);
  }
  .file {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    height: 32px;
    padding: 0 12px;
    border-radius: 10px;
    font-size: 12.5px;
    background: var(--glass-flat);
    box-shadow: var(--glass-rim);
  }
  .fname {
    max-width: 220px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-weight: 550;
  }
  .bubble {
    max-width: 82%;
    padding: 11px 16px;
    border-radius: 20px 20px 6px 20px;
    background: var(--glass-strong);
    box-shadow: var(--glass-rim), var(--glass-shadow-sm);
    font-size: var(--chat-size);
    line-height: 1.6;
    white-space: pre-wrap;
    overflow-wrap: anywhere;
    user-select: text;
    cursor: auto;
  }
  :global([data-theme='dark']) .bubble {
    background: rgba(255, 255, 255, 0.09);
  }
  .actions {
    display: flex;
    gap: 2px;
    margin-top: 4px;
    opacity: 0;
    transition: opacity 0.15s;
  }
  .user:hover .actions {
    opacity: 1;
  }
  .edit {
    width: 82%;
    padding: 10px;
    border-radius: 18px;
  }
  .edit textarea {
    width: 100%;
    border: 0;
    resize: none;
    background: transparent;
    font-size: var(--chat-size);
    line-height: 1.6;
    padding: 4px 6px;
  }
  .edit textarea:focus-visible {
    outline: none;
  }
  .edit:focus-within {
    box-shadow: var(--glass-rim), 0 0 0 3px var(--ember-soft);
  }
  .edit-btns {
    display: flex;
    align-items: center;
    gap: 6px;
    justify-content: flex-end;
  }
  .hint-sm {
    margin-right: auto;
    padding-left: 6px;
    font-size: 12px;
  }
</style>
