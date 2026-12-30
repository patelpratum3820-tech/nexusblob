<div align="center">

<img src="./assets/banner.svg" alt="NexusBlob Banner" width="100%" />

<br/><br/>

<img src="./assets/logo.svg" alt="NexusBlob Logo" width="80" height="80" />

# NexusBlob

**Local-First Windows Desktop Spatial AI Workspace with Safe OS Actions & Hardware Guardrails**

[![Rust: Axum (:8765)](https://img.shields.io/badge/Backend-Rust%20Axum%20(:8765)-orange.svg)](rust/)
[![Electron](https://img.shields.io/badge/Desktop-Electron-47848F.svg)](desktop/)
[![React](https://img.shields.io/badge/Frontend-React%2019%20%2B%20TypeScript-61DAFB.svg)](frontend/)
[![Tests: 136 Verified](https://img.shields.io/badge/Tests-136%20Verified-brightgreen.svg)](docs/TESTING.md)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)

<br/>

<img src="./assets/nexus_showcase.svg" alt="NexusBlob Spatial Glass Workspace & MINI BLOB Showcase" width="100%" />

</div>

---

## Screenshots / Images of the App

Drop screenshots into `docs/screenshots/` using these exact filenames to render them here:

| View | Screenshot Path |
|---|---|
| **Chat Workspace** | `![Chat Workspace](docs/screenshots/chat-workspace.png)` |
| **Settings → AI & Hardware** | `![Settings AI & Hardware](docs/screenshots/settings-ai-hardware.png)` |
| **Voice Studio** | `![Voice Studio](docs/screenshots/voice-studio.png)` |
| **Mini Blob / Desktop View** | `![Mini Blob Desktop View](docs/screenshots/mini-blob-desktop.png)` |

---

## What It Can Do (Features)

- **Windows Desktop Spatial Glass Workspace (Electron + React 19 + Vite):** Light & Dark themes, `Today | Chat | Voice | Settings` navigation, branching conversation revisions, SQLite FTS5 search, Prompt Maker, and safe `.pdf` / `.docx` local text extraction.
- **Native Rust Primary Backend (`nexus-api.exe` on `127.0.0.1:8765`):**
  - **Shared Session & Action Bus (`action_session.rs`):** RAM-only state shared across Chat, Voice Studio, and Mini Blob (`recent_turns`, `active_app`, `window_title`, `last_search_query`, `status`) with SSE live updates (`/api/session/events`).
  - **Wait-for-Ready & Maximize Guards (`action_session.rs`):** Restores/maximizes minimized or narrow (<70% monitor width) windows and polls until foreground, responsive, non-loading, and stable across 2 checks before sending shortcuts or clicks.
  - **Compact UIA Element Snapshot & Popup Guard (`element_snapshot.rs`):** Capped 40-item snapshot, Song-vs-Playlist-vs-Ad selector, one-shot post-action self-check, and blocking popup detector (`Enable notifications?`, `Save changes?`, cookie banners, `Allow?`, `Restore pages`).
  - **Extracted Fast Actions (`fast_actions.rs`):** Direct Chrome/Edge install-path launching (`CREATE_NO_WINDOW`), Spotify in-app `Ctrl+K` search (Desktop preferred, browser tab fallback; no blind coordinate auto-play), native `VK_MEDIA_*` playback keys, and top-of-dispatcher hard block on `close_app` / `exit_app` / `kill_process` / `taskkill`.
- **10 Declarative App Maps & Multi-Step Goal Chaining:** Chrome, Gmail, Google Calendar, YouTube, WhatsApp, Notepad, VS Code, File Explorer, Windows Settings, and Spotify — with 0ms destructive refusal guards and `ESC` Emergency Stop.
- **Voice Studio (`Alt+Shift+V`) & Floating Mini Blob (`Alt+Space` / `Ctrl+Shift+M`):**
  - Live `faster-whisper` STT + natural neural `edge-tts` presets (`aria_natural`, `neerja_natural`, `guy_natural`) and offline `sapi5` fallback.
  - Stateful Voice Studio turns with `ChainApprovalCard`, hard `close_app` block, and a **Back to App / Restore** button on Mini Blob.
- **Explicit Role-Based Model Slots & Vision:** Local Ollama (`127.0.0.1:11434`) + optional embedded `llama-server` GGUF (`127.0.0.1:11435`), with on-demand `qwen3-vl:2b` screen/image vision (RAM-only, zero SQLite screenshot storage).

> **Note:** Web / Firebase Hosting experiments were intentionally removed and are not tracked in this Git repository. NexusBlob on `main` is strictly the local-first Windows Desktop app.

---

## Tech Stack & Tools Used

| Layer | Technologies |
|---|---|
| **Frontend** | React 19, TypeScript, Vite 6, Tailwind CSS, `lucide-react` |
| **Desktop / Backend** | Electron, Rust (`axum`, `tokio`, `tower-http`, `serde`), Win32 COM UIA / `SendInput`, Python sidecar (voice & document extraction) |
| **AI / Models** | Local Ollama (`127.0.0.1:11434`), embedded `llama.cpp` (`llama-server`, `127.0.0.1:11435`), `qwen3:4b`, `qwen2.5:3b`, `gemma3:1b`, `qwen3-vl:2b` |
| **Voice** | `faster-whisper` (STT), `edge-tts` (neural TTS), `pywin32-sapi5` / `pyttsx3` (offline fallback) |
| **Storage & Security** | SQLite WAL + FTS5 (versioned migrations, parameterized queries), `X-NEXUS-Token` loopback auth, `HostValidation`, 0ms refusal guards |

---

## Project Structure (Files Overview)

```text
nexusblob/
├── assets/                          # App banner, logo.svg, showcase SVGs
├── backend/                         # Python sidecar (voice TTS/STT, .pdf/.docx extraction)
│   ├── app/services/voice/          # VoiceService, neural TTS profiles
│   └── tests/                       # test_document_extractor.py
├── desktop/                         # Electron shell & floating Mini Blob overlay
│   ├── companion.html               # Mini Blob UI (incl. Restore/Back-to-App button)
│   ├── companionRenderer.js         # Mini Blob IPC, voice turns, close_app block
│   └── src/main.ts                  # Window manager, trusted IPC, process manager
├── frontend/                        # React 19 + TypeScript + Vite workspace UI
│   ├── src/components/actions/      # ChainApprovalCard & action UI
│   ├── src/components/chat/         # ConversationWorkspace
│   ├── src/components/layout/       # Header & navigation
│   ├── src/components/settings/     # SettingsView, ModelRolesCard, VoiceSettingsCard
│   ├── src/components/voice/        # VoiceStudioView
│   └── tests/                       # Frontend SSR & API contract tests
├── rust/                            # Rust workspace (12 crates)
│   └── crates/
│       ├── nexus-api/               # Axum server (:8765)
│       │   ├── app_maps/            # 10 declarative JSON app maps
│       │   └── src/
│       │       ├── action_session.rs    # SharedSessionBus, Wait-for-Ready, ensure_full_window
│       │       ├── adaptive_planner.rs  # Goal planning & chain validation
│       │       ├── element_snapshot.rs  # 40-item snapshot, Song/Playlist ranker, popup guard
│       │       ├── fast_actions.rs      # close_app denylist, media keys, Spotify Ctrl+K
│       │       ├── lib.rs               # HTTP/SSE router & state
│       │       ├── orchestrator.rs      # Fast routing, direct Chrome/Edge path launch
│       │       ├── recipe_router.rs     # 0ms refusal guard & schema enum routing
│       │       ├── uia_native.rs        # Native Windows COM IUIAutomation FFI
│       │       └── universal_skill.rs   # Verified universal skill executor
│       └── nexus-computer/          # Win32 SendInput, window manager, media keys, EmergencyStop
├── docs/                            # Architecture, security, testing, hardware guides
└── README.md
```

---

## Architecture Guide

```mermaid
flowchart TB
    subgraph UI ["Desktop UI (Electron + React 19)"]
        Chat["Chat Workspace"]
        Voice["Voice Studio (Alt+Shift+V)"]
        Blob["Mini Blob (Alt+Space)"]
    end

    subgraph Core ["Rust Primary Backend (nexus-api.exe · 127.0.0.1:8765)"]
        Guard["0ms Safety Denylist\n(close_app / delete / send / save)"]
        Bus["SharedSessionBus\n(RAM-only · SSE /api/session/events)"]
        Fast["fast_actions.rs\n(Chrome launch · Spotify Ctrl+K · Media Keys)"]
        Ready["Wait-for-Ready + ensure_full_window\n+ ElementSnapshot & Popup Guard"]
        Skills["universal_skill.rs\n(UIA / CDP Verified Executor)"]
    end

    subgraph Local ["Local Engines & Storage (Loopback Only)"]
        Ollama["Ollama (:11434)\nqwen3:4b · gemma3:1b · qwen3-vl:2b"]
        Llama["llama-server (:11435)\nEmbedded GGUF Fallback"]
        SQLite["SQLite WAL + FTS5\n(No raw screenshots/audio)"]
        Win32["Win32 SendInput / UIA / Media Keys"]
    end

    Chat & Voice & Blob --> Guard
    Guard --> Bus
    Guard --> Fast --> Ready --> Skills --> Win32
    Skills --> Ollama
    Skills --> Llama
    Chat --> SQLite
```

---

## Benchmarks & Test Summary

Only real, verified measurements from this repository and latest test runs:

| Suite / Metric | Result | Notes |
|---|---|---|
| **Rust `nexus-api` offline tests** | **120 passed; 0 failed** (`2.41s`) | Includes `action_session` (5), `element_snapshot` (3), `completion_40_task_harness_enforces_all_invariants` |
| **Frontend tests (`tsc --noEmit` + `node --test`)** | **5 passed; 0 failed** (`3.06s`) | Covers SSR rendering, `api.ts` auth headers, `VoiceSettingsCard`, Mini Mode |
| **Frontend Vite production build** | **Succeeded** (`10.59s`) | `dist/index.html` (`1.00 kB`), `index-BApk_f3q.css` (`48.48 kB`), `index-NIDVIF8X.js` (`663.25 kB`) |
| **Desktop Electron tests (`tsc` + `node --test`)** | **5 passed; 0 failed** | Covers `ProcessManager` ownership, `companion.html`, `captureManager`, bounds clamping |
| **Python `test_document_extractor.py`** | **6 passed; 0 failed** (`0.011s`) | In-memory `.pdf` / `.docx` extraction & caps |
| **Python Voice Engine Probe** | **STT Ready · TTS Ready** | `faster-whisper` STT; `pywin32-sapi5`, `pyttsx3-sapi5`, `edge-tts` TTS |
| **Native COM UIA vs. PowerShell (Notepad)** | **~8×–28× faster** | Measured on Windows 11 Notepad (`uia_native.rs` raw COM FFI) |
| **Cloud/GPU Cross-App Benchmark** | `Not yet benchmarked` | Runs locally on CPU-first Windows hardware without cloud GPU |

---

## Setup & Test Commands

```powershell
# Rust offline tests & release binary
cargo test --manifest-path rust/Cargo.toml -p nexus-api --offline
cargo build --manifest-path rust/Cargo.toml -p nexus-api --release --offline

# Frontend tests & production build
npm --prefix frontend test
npm --prefix frontend run build

# Electron desktop tests & build
npm --prefix desktop test
npm --prefix desktop run build

# Python document extractor tests
Push-Location backend; python -m unittest tests/test_document_extractor.py; Pop-Location
```

---

## Credits & References

- **Frontend:** [React 19](https://react.dev/), [TypeScript](https://www.typescriptlang.org/), [Vite](https://vitejs.dev/), [Tailwind CSS](https://tailwindcss.com/), [Lucide Icons](https://lucide.dev/)
- **Desktop & Backend:** [Electron](https://www.electronjs.org/), [Rust](https://www.rust-lang.org/), [Axum](https://github.com/tokio-rs/axum), [Tokio](https://tokio.rs/), [Tower HTTP](https://github.com/tower-rs/tower-http), [Serde](https://serde.rs/)
- **Local AI & Voice:** [Ollama](https://ollama.com/), [llama.cpp](https://github.com/ggml-org/llama.cpp), [faster-whisper](https://github.com/SYSTRAN/faster-whisper), [edge-tts](https://github.com/rany2/edge-tts)
- **Research References:** Microsoft UFO² (UIA grounding), Browser-Use / Stagehand (CDP accessibility trees), ByteDance UI-TARS (post-action verification), Agent-S (planner/executor split)

---

## What Remains / Future Roadmap

- Live **full UIA/CDP element-tree enumeration** wired into `element_snapshot.rs` for exact row selection (e.g. clicking the exact Spotify song row by label rather than stopping at search results).
- Further modularizing `rust/crates/nexus-api/src/lib.rs` (first ~350 lines extracted into `fast_actions.rs`, `action_session.rs`, and `element_snapshot.rs`).
- Live popup-dismissal recovery actions wired into `ChainApprovalCard`.
- Optional Phase 2: local-only Gmail & Calendar OAuth integration.
- Complete retirement of remaining Python sidecar routes once full Rust parity is verified.

---

## License & Privacy

Licensed under the **MIT License** — see [`LICENSE`](LICENSE). Copyright (c) 2026 nexusblob.  
Privacy guarantees and local-storage boundaries are documented in [`PRIVACY.md`](PRIVACY.md) and [`SECURITY.md`](SECURITY.md).
