# Lumen Architecture & Developer Notes

Lumen is a lightweight Windows desktop chat client for local LLMs (`llama.cpp`, Ollama, LM Studio) and OpenAI-compatible APIs, with a built-in Rust MCP host and liquid-glass UI.

- **Stack:** Rust (Tauri 2) backend + Svelte 5 SPA in WebView2. Static CRT, Windows SChannel TLS, zero Python/Node/Electron runtime dependencies.
- **Storage:** Portable `<exe_dir>\data\` when writable, falling back to `%APPDATA%\Lumen\` (override with `LUMEN_DATA`). Holds `conversations/`, `projects.json`, `models.json`, `settings.json`, `mcp.json`, and `webview/`.

## Design choices

- **Single-slot & prompt-cache friendly:** Never sends side requests (like LLM-generated titles) that would evict `llama-server`'s KV prompt cache. System prompt includes only the date (no clock time).
- **Tray WebView2 unloading:** When closed to tray (with no active stream or model start), WebView2 windows are destroyed after 20 s (`LUMEN_UNLOAD_SECS` override), leaving only the ~8 MB Rust tray/hotkey/idle-stop daemon. Quick Entry (`Ctrl+Alt+Space`) is created lazily and destroyed 15 s after hiding.
- **Crash-safe child cleanup:** Spawned `llama-server` / `.bat` processes are attached to a Windows Job Object (`JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`) when `stopServerOnQuit` is enabled.
- **Lazy frontend:** Shiki core and all 28 language grammars load on demand; `Quick`, `Settings`, `ServerPanel`, `ProjectView`, `SearchPalette`, and `ArtifactPanel` are code-split out of the boot bundle.

## Code map

- `src-tauri/src/lib.rs`: Tauri commands, portable data dir, lazy window lifecycle, tray, global shortcut, shutdown.
- `src-tauri/src/chat.rs`: Agent loop, SSE streaming, tool calling & approval flow, dynamic backend routing.
- `src-tauri/src/server.rs`: Local `llama-server` control (`.gguf` direct launch + `.bat` launchers), GGUF folder scanner, Win32 Toolhelp32 process scanner, Windows Job Object, log tailing & live stats, external `/v1/models` discovery.
- `src-tauri/src/mcp.rs`: MCP host (`rmcp`) for `stdio` and Streamable HTTP servers, per-tool policies, import/paste parsers.
- `src-tauri/src/store.rs`: Atomic JSON persistence (`settings.json`, `models.json`, `projects.json`, `conversations/*.json`) and full-text search.
- `src-tauri/src/model.rs`: Shared Rust types mirrored in `src/lib/types.ts`.
- `src/lib/state.svelte.ts`: Reactive app state and chat/server/MCP event reducers.

## Build & Test

```powershell
npm ci
npm run check
cd src-tauri; cargo clippy --all-targets; cargo test --lib
cd ..; npm run tauri build -- --no-bundle
```

Debug against a running build with `LUMEN_DATA=<scratch>` and `LUMEN_DEBUG_PORT=9333`, or start straight in the tray with `Lumen.exe --hidden`.
