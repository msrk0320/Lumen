<p align="center">
  <img src="assets/icon.png" width="112" alt="Lumen Icon" />
</p>

<h1 align="center">Lumen</h1>

<p align="center">
  <strong>Ultra-lightweight, liquid-glass Windows desktop chat for local LLMs — with native MCP tools, live HTML/SVG Artifacts, and automatic GPU VRAM management.</strong>
</p>

<p align="center">
  <code>6.5 MB single .exe</code> · <code>~8 MB tray-idle RAM</code> · <code>0 external dependencies on Win11</code> · <code>Rust + Tauri 2 + Svelte 5</code>
</p>

---

## Why Lumen?

Most local AI desktop apps ship 500 MB–1 GB Electron bundles that sit in RAM forever and fight your GPU while you work. **Lumen** is built to stay out of the way:

- **6.5 MB single portable `.exe`** — statically linked CRT, OS SChannel TLS, no Python, no Node.js, no `.NET`, no installer. Uses Windows 11's built-in WebView2.
- **~8 MB idle RAM in the system tray** — when hidden to tray (and no reply is streaming), Lumen automatically unloads its WebView2 processes and keeps only the tiny Rust daemon alive for global hotkeys (`Ctrl+Alt+Space`) and idle server shutdown.
- **Works with any backend** — connect to **Ollama**, **LM Studio**, or any **OpenAI-compatible API** in 1 click, or let Lumen launch and idle-stop your local **`llama-server.exe` + `.gguf`** models (with automatic `mmproj` vision pairing) and custom `.bat` scripts.
- **Never strands your VRAM** — auto-starts your local model when you send, auto-stops after N idle minutes, and attaches spawned `llama-server` processes to a Windows **Job Object (`KILL_ON_JOB_CLOSE`)** so VRAM is freed even after a crash.

## Features

- **Liquid-Glass Chat UI**
  - Streaming replies and collapsible reasoning/thinking blocks with live `tok/s` and context usage meter.
  - Thinking effort control (`Auto`, `Off`, `Low`, `High`, `Max`).
  - Edit & resend, regenerate, stop mid-stream, copy code blocks, attach text/code files and images (drag-and-drop, paste, or picker).
  - Lazy on-demand Shiki syntax highlighting for 28 languages (zero boot bloat).
  - Light, Dark, and System themes with GPU-friendly animated background (auto-pauses while streaming or unfocused).
- **Native MCP Host (Model Context Protocol)**
  - Hosts `stdio` and Streamable HTTP MCP servers directly in Rust so your local model can drive external tools and apps.
  - Paste Claude/Cursor MCP JSON, paste a raw command line, or import existing servers from Claude Code / Claude Desktop (imported servers start disabled).
  - Per-tool safety policy (**Auto / Ask / Off**): risky tools (`write`, `delete`, `exec`, `export`, etc.) default to **Ask** with inline *Allow once / Always allow / Deny* cards in chat.
  - Toggle connectors per chat from the composer.
- **Universal Local & API Backends**
  - **1-click Auto-Detect**: automatically finds running Ollama, LM Studio, `llama-server`, and `.gguf` folders on your PC.
  - **1-click presets** for Ollama (`:11434`), LM Studio (`:1234`), `llama.cpp` (`:8080`), plus Cloud APIs (OpenAI, OpenRouter, Groq, DeepSeek) or any custom OpenAI-compatible endpoint.
  - **Simple hardware & memory controls**: pick `8K / 32K / 64K / 128K` conversation memory and `GPU / Balanced / CPU Only` speed without touching CLI flags (with full custom flags & `.bat` support under *Advanced options*).
  - **Built-in GGUF folder scanner**: recursively finds `.gguf` models, skips extra split shards, and automatically pairs `mmproj` vision projectors.
  - **Live Server Panel (`Ctrl+Shift+L`)**: live `tok/s`, prompt progress, MTP draft acceptance, context usage, and streaming logs.
- **Live HTML & SVG Artifacts**
  - Complete HTML pages and SVG blocks open in a resizable, sandboxed live-preview side panel with code view, copy, reload, and save-to-file.
- **Projects, Global Quick Entry & Search**
  - **Projects** with custom instructions and attached knowledge files.
  - **Quick Entry (`Ctrl+Alt+Space`)** floating bar from anywhere on Windows (created lazily and unloaded after hiding).
  - **Instant Search (`Ctrl+K`)** across all conversations and commands.

## Quick Start

1. Download `Lumen.exe` from [**Releases**](https://github.com/msrk0320/Lumen/releases/latest) (or build from source below).
2. Double-click `Lumen.exe` — no installer required.
3. On the welcome screen:
   - **Already have Ollama, LM Studio, or `.gguf` files?** Lumen auto-detects them — click **Connect** in 1 click.
   - **Nothing installed yet?** Click **Setup Local AI (1-Click)** to automatically detect your GPU/RAM, download the portable `llama.cpp` engine (`~37 MB` Vulkan / CUDA / CPU) + a starter model, and start chatting.
   - **No GPU?** Click **Cloud Free Tier (Gemini / Groq)** and paste a free API key to chat in 30 seconds.
4. Press **`Ctrl+Alt+Space`** from anywhere for Quick Entry.

## Portable-First Data Storage

Lumen stores all chats, projects, `settings.json`, `models.json`, and `mcp.json` as plain readable JSON:
- **Portable mode (default):** creates a `data/` folder right next to `Lumen.exe` whenever that folder is writable.
- **AppData fallback:** automatically falls back to `%APPDATA%\Lumen\` if run from a read-only directory (such as `Program Files`).
- **Override:** set `LUMEN_DATA=<path>` to use any custom folder.
- Start straight in the system tray with `Lumen.exe --hidden`.

## Keyboard Shortcuts

| Shortcut | Action |
|---|---|
| `Ctrl+Alt+Space` | Global Quick Entry (customizable in Settings) |
| `Ctrl+N` | New chat |
| `Ctrl+K` | Search chats & commands |
| `Ctrl+B` | Toggle sidebar |
| `Ctrl+Shift+L` | Model server & live logs |
| `Ctrl+,` | Settings |
| `Ctrl+Shift+C` | Copy last reply |
| `Ctrl+Up` | Edit last message |
| `Esc` | Stop streaming / close panel |

## Build from Source

Requires **Rust** (MSVC toolchain), **Node.js 20+**, and Windows 10/11 SDK:

```powershell
npm ci
npm run check
cd src-tauri
cargo test --lib
cargo clippy --all-targets
cd ..
npm run tauri build -- --no-bundle
```

Output: `src-tauri\target\release\lumen.exe` (single self-contained executable).

## License

[MIT](LICENSE)
