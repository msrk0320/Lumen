// Save a conversation as a Markdown file (Sidebar ▸ ⋯ ▸ Export).
import { save } from '@tauri-apps/plugin-dialog';
import { api } from './api';
import { app } from './state.svelte';
import type { Conversation } from './types';

export function toMarkdown(conv: Conversation): string {
  const out: string[] = [`# ${conv.title || 'Chat'}`, '', `_${new Date(conv.createdAt).toLocaleString()} · ${conv.model}_`, ''];
  for (const m of conv.messages) {
    if (m.role === 'user') {
      out.push('## You', '');
      for (const a of m.attachments) out.push(`> 📎 ${a.name}`);
      if (m.attachments.length) out.push('');
      out.push(m.text, '');
    } else {
      out.push('## Lumen', '');
      for (const s of m.steps) {
        if (s.type === 'text') out.push(s.text, '');
        else if (s.type === 'tool') out.push(`> 🔧 \`${s.tool}\` (${s.server}): ${s.status}`, '');
      }
      if (m.error) out.push(`> ⚠️ ${m.error}`, '');
    }
  }
  return out.join('\n');
}

export async function exportConversation(id: string) {
  try {
    const conv = app.current?.id === id ? app.current : await api.getConversation(id);
    const name = (conv.title || 'chat').replace(/[\\/:*?"<>|]+/g, '').trim().slice(0, 80) || 'chat';
    const path = await save({ defaultPath: `${name}.md`, filters: [{ name: 'Markdown', extensions: ['md'] }] });
    if (!path) return;
    await api.writeTextFile(path, toMarkdown(conv));
    app.toast(`Exported ${path.split(/[\\/]/).pop()}`, 'ok');
  } catch (err) {
    app.fail(err);
  }
}
