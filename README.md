<div align="center">

<img src="./assets/banner.svg" alt="NexusBlob Banner" width="100%" />

<br/><br/>

<img src="./assets/logo.svg" alt="NexusBlob Logo" width="80" height="80" />

# NexusBlob

**Local-First AI Desktop Workspace with Safe PC Actions & Real-Time Hardware Guardrails**

[![Rust: Axum (:8765)](https://img.shields.io/badge/Backend-Rust%20Axum%20(:8765)-orange.svg)](rust/)
[![Migration: Sidecar Active](https://img.shields.io/badge/Sidecar-Python%20Migrating-yellow.svg)](backend/)
[![Electron](https://img.shields.io/badge/Desktop-Electron-47848F.svg)](https://www.electronjs.org/)
[![React](https://img.shields.io/badge/Frontend-React%2019%20%2B%20TypeScript-61DAFB.svg)](https://react.dev/)
[![Tests: Rust 86 + TS 10](https://img.shields.io/badge/Tests-96%20Passing-brightgreen.svg)](docs/TESTING.md)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)

<br/>

<img src="./assets/nexus_showcase.svg" alt="NexusBlob Spatial Glass Workspace & MINI BLOB Showcase" width="100%" />

</div>

---

## Overview

**NexusBlob** (formerly NEXUS) is a Luminous Spatial Glass (Light & Dark), local-first personal AI desktop workspace engineered to run small language and vision models locally on consumer laptops and execute allowlisted OS actions safely without saturating host hardware.

Instead of blindly forwarding action commands to an unconstrained chat model or saturating laptop memory, NexusBlob puts a deterministic **Level 2 Action Router**, a **Win32 Hardware Admission Guard**, and **per-launch `X-NEXUS-Token` IPC security** ahead of local model inference (`Ollama` or standalone `llama-server` GGUF).

- **Full Desktop Workspace (`NexusBlob` / Electron)**: `Today | Chat | Voice | Projects | Settings` top bar, streaming chat with SQLite FTS5 searchable history, **Conversation Revisions & Branching**, **installed-only model switcher** with automatic **3B+ action switching**, **Developer Project Planner**, Light/Dark Spatial Glass themes, **Live Mouse & Keyboard Control** (with **`ESC` Emergency Stop**), **Recovery Journal**, **Click-Through Desktop Overlay**, single-column tabbed **Settings**, and **Voice Studio** (with offline Windows SAPI TTS & instant stop).
- **Floating Companion (`MINI BLOB`, `Ctrl+Shift+M` / `Alt+Space`)**: Compact Spatial Glass floating orb synced live to Light/Dark theme, **Quick Command** bar, one-click **Quick See Screen** capture with explicit user confirmation, automatic on-demand local Ollama startup for vision, collapsible **Options** panel, and 1-click **"Send to Chat"** handoff.

---

## What NexusBlob Can Do (User Guide)

> **Status: Active Development (Work in Progress)** — Whole-PC computer-use features are actively being built and tested on Windows. The Rust core, safety engine, and voice/desktop foundations below work today, while deeper visual/accessibility automation is still evolving.

### Works Right Now
- **Open Apps, Websites & Play Songs / Videos:** Type or speak natural requests such as:
  - *"open spotify and play starboy song"* (supports songs **and** playlists, clean `%20` URL encoding, and auto-focuses the browser before clicking/typing)
  - *"can you open mr.beast video on youtube"* (scrolls past the top sponsored ad before clicking the first video)
  - *"open notepad and type hello world"* or *"type hello world in notepad"* (reuses an open Notepad window or launches a new one)
  - *"search amazon for mechanical keyboard"* — also supports **Google**, **GitHub**, **Wikipedia**, **Reddit**, and allowlisted desktop apps.
- **Hands-Free Voice Studio (`Alt+Shift+V`):** Click **Push to Talk**, speak, and it **auto-stops after silence** (configurable **`1–5s` timer** in **Settings → Mini Blob & Voice**), auto-clears before your next command, includes a **Cancel** button if you misspeak, executes commands like Chat, speaks replies when Voice is enabled, and stores transcripts in SQLite history.
- **Hardware-Aware Model Switching & Clean Replies:** Action prompts (`open`, `play`, `search`, etc.) pick a suitable non-vision **3B+ local model** only when it fits safely above the **`2.0 GB`** RAM reserve (never lets vision-only models hijack text chat). Internal task steps stay hidden so replies stay clean and minimal.
- **One-Click Rust Launcher (`NexusBlob.exe`):** Double-clicking `NexusBlob.exe` (or `NEXUS.exe`) defaults to the **Rust primary backend** (`:8765`), clears stale lockfiles safely, and restores your saved `Enable Control` preference at startup.
- **Universal Win32 Desktop Control & Safety:** Live window enumeration, activate/minimize/maximize/restore/close/resize, cursor position, multi-monitor virtual desktop bounds, per-monitor DPI scaling, horizontal/vertical scroll, mouse drag/click, and keyboard typing — all gated by **Enable Control**, idle auto-lock, and instant **`ESC` Emergency Stop** (releases all held mouse buttons and keys).
- **Regenerate Safety & Action State:** Persistent SQLite **`ActionExecutionState`** (`CREATED → APPROVAL_REQUIRED → APPROVED → RUNNING → SUCCEEDED | FAILED | CANCELLED | UNKNOWN`) prevents **Regenerate Response** from repeating completed actions; explicit retry is allowed only for `FAILED` or `CANCELLED`.
- **Hardened Browser/CDP Security:** Strictly validates loopback CDP WebSocket URLs and Origins, enforces HTTPS-only navigation, and redacts sensitive OAuth/session query parameters before exposing tab URLs.
- **Local Workspace Tools:** Only installed models in the dropdown, one-click `.gguf` PC scanner, draft while AI thinks, SQLite FTS5 chat search, revision branching, Projects CRUD, offline Windows OCR (`Windows.Media.Ocr`), Recovery Journal, and click-through desktop overlay.

### Coming Next on `main` (In Progress)
- Live **Windows UI Automation (`IUIAutomation`)** tree inspection for accessible desktop buttons/fields (reducing reliance on screen coordinates).
- Full **pure-Rust CDP WebSocket DOM** interaction (skipping ads/elements accurately by DOM label, e.g., `"Sponsored"`).
- **Local Gallery Photo Finder** (search approved `Pictures` folders by image content using local vision models).
- **Recovery Center & Recycle Bin UI** inside both the main workspace and **MINI BLOB**.
- Expanded live cross-app acceptance tests (Calculator, File Explorer, VS Code, Settings, 125%–200% DPI scaling, multi-monitor drag).
- Complete retirement of the remaining Python sidecar (`:8766`) routes once Rust parity is verified.

---

## Key Pillars & Engineering Guarantees

- **Safe Level 2 PC Action Layer**: Deterministic + typo-tolerant router (`"open crome"`, `"file exploreer kholo"`, `"open crome and type youtub"`) runs *before* LLM chat. Allowlisted local apps/folders launch via `subprocess.Popen(..., shell=False)` and log to SQLite (`action_logs`). Multi-step/web tasks stage one **Approve / Edit / Deny** card per plan (`https://` only), and Level 3+ actions (typing, clicking, deleting, emailing) refuse cleanly in one line without falling back to hallucinated chat.
- **Prompt-Injection Defense & Token Auth**: Actions execute strictly for direct `user_typed` UI input (`attached_context`, web pages, files, and memory never trigger actions). Every backend route requires `X-NEXUS-Token` and passes `HostValidationMiddleware` on `127.0.0.1:8765`.
- **Hardware Safety Floor**: Enforces a minimum $2.0\text{ GB}$ free RAM reserve and $\le 80\%$ CPU ceiling via Win32 APIs before admitting any inference request, with Single-Model Residence coordination.
- **SQLite WAL + Versioned Migrations (`v10`)**: Automatic WAL pre-migration backups (`PRAGMA user_version`), FTS5 full-text message search, visible Memory Store + embeddings guarded by secret scrubbing, action/undo logs, and bounded retention caps.
- **Dual Local Inference Backends**: Supports external Ollama (`127.0.0.1:11434`), standalone embedded `llama-server` GGUF inference, and an automatic `MockAIProvider` fallback when offline.

### Security & Privacy Notice
> No software or local AI system is hacker-proof. Always keep **Windows, Ollama/model runtimes, Python/Node dependencies, and NexusBlob updated**, and review every Action Plan, File Organization preview, and Research approval card before confirming. See [`PRIVACY.md`](PRIVACY.md) and [`SECURITY.md`](SECURITY.md) for what runs locally vs. what requires explicit approval.

---

## System Architecture

<div align="center">
  <img src="./assets/nexus_architecture.svg" alt="NexusBlob Core System Architecture" width="100%" />
</div>

```mermaid
flowchart TB
    subgraph UI ["Desktop & UI Layer (Electron + React 19 · Light & Dark Spatial Glass)"]
        Workspace["NexusBlob Workspace<br/>(Today, Chat, Projects, Actions, Settings)"]
        Blob["MINI BLOB Companion (Ctrl+Shift+M)<br/>(Quick Command, Quick See Screen, Theme Sync)"]
        Voice["Voice Studio (Alt+Shift+V)<br/>(Push-to-Talk STT, Transcript, Ask AI & Speak)"]
    end

    subgraph IPC ["Electron Main Shell & Security Boundary"]
        MainProc["Electron Main (main.ts)<br/>isTrustedRendererFrame · Auto GGUF Scan"]
        ProcMgr["ProcessManager (Owned PIDs)<br/>Rust Primary + Sidecar + Managed Ollama"]
        Auth["X-NEXUS-Token + HostValidation<br/>(127.0.0.1:8765)"]
    end

    subgraph RustCore ["Rust Primary Backend (nexus-api.exe · :8765)"]
        WinInput["Win32 SendInput Engine<br/>(nexus-computer · Emergency Stop + Auto-Lock)"]
        ResMgr["Resource Guard<br/>(nexus-resource · Live Win32 RAM)"]
        Proxy["Streaming Sidecar Proxy<br/>(Routes unmigrated APIs to :8766)"]
    end

    subgraph Sidecar ["Python Sidecar (:8766 · Migrating to Rust)"]
        Orch["Unified Orchestrator<br/>(Fast Router · OCR Click · CDP 3B Agent)"]
        Observe["Offline Windows OCR<br/>(Windows.Media.Ocr · Untrusted Taint)"]
        CDP["Chrome/Edge CDP Bridge<br/>(Isolated Profile · 127.0.0.1:9222)"]
        DB["SQLite WAL Storage<br/>(History, Revisions, action_logs)"]
    end

    subgraph Runtime ["Local Execution & Inference (Offline-Capable)"]
        Ollama["Ollama Daemon (:11434 · 3B+ Min Recommended)<br/>qwen2.5:3b · llama3.2:3b · moondream"]
        Embedded["Local GGUF Models<br/>(backend/models · Auto-Scanned)"]
        VoiceEng["Local Voice Engine<br/>(faster-whisper STT · SAPI5 TTS)"]
    end

    Workspace -->|"HTTP / SSE + X-NEXUS-Token"| Auth
    Blob -->|"Trusted IPC (Token in Main)"| Auth
    Voice -->|"HTTP + X-NEXUS-Token"| Auth
    MainProc --> ProcMgr
    ProcMgr -->|"Spawns & tracks PIDs"| Auth
    Auth --> WinInput
    Auth --> ResMgr
    Auth --> Proxy
    Proxy --> Orch
    Orch --> Observe
    Orch --> CDP
    Orch --> DB
    Orch --> Ollama
    Orch --> Embedded
    Voice -->|"Offline Audio"| VoiceEng
```

Detailed architectural blueprints, lifecycle state machines, and IPC contracts are documented in [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md).

---

## Verified Hardware Benchmarks

Benchmarks were captured on an ultrabook-tier reference machine (**Intel Core i3-1215U, 16 GB DDR4 RAM, Intel UHD Graphics, Windows 11**) to verify headroom under real constraints.

| Model | Parameter Size | Disk Footprint | Peak RAM During Inference | Inference Speed | System Stability |
| :--- | :--- | :--- | :--- | :--- | :--- |
| **Gemma 3:1B** *(Default Chat)* | $1.0\text{ B}$ | $815\text{ MB}$ | $1.85\text{ GB}$ | $16.8\text{ tokens/sec}$ | **Rock Solid** ($<45\%$ CPU) |
| **Qwen 2.5 Coder 1.5B** *(Coding)* | $1.5\text{ B}$ | $986\text{ MB}$ | $2.10\text{ GB}$ | $14.2\text{ tokens/sec}$ | **Stable** ($<55\%$ CPU) |
| **Phi-4-mini** *(Confirm Required)* | $3.8\text{ B}$ | $2.49\text{ GB}$ | $4.80\text{ GB}$ | $6.1\text{ tokens/sec}$ | **Heavy** (Requires $\ge 4\text{ GB}$ RAM) |
| **Nomic Embed Text** | $137\text{ M}$ | $274\text{ MB}$ | $0.65\text{ GB}$ | Fast Batch | **Negligible Impact** |

See [`docs/MODEL_BENCHMARKS.md`](docs/MODEL_BENCHMARKS.md) and [`benchmarks/`](benchmarks/) for full methodology and concurrent telemetry logs.

---

## Project Structure

```text
nexusblob/
├── assets/                          # Branding & architecture visuals (banner, logo, showcase, diagram)
├── NEXUS.exe / NEXUS.vbs            # Windows silent launcher with custom icon
├── rust/                            # Primary Rust backend workspace (Axum :8765, 12 crates, 76 tests)
│   └── crates/nexus-api/            # HTTP/SSE API, Win32 input, Recovery Journal, Safety Gateway, 2-AI Enhancer
├── backend/                         # Python 3.11+ FastAPI sidecar (:8766, migrating to Rust)
│   ├── app/
│   │   ├── api/                     # Unmigrated AI/cloud/browser/file/research endpoints
│   │   ├── core/                    # Security middlewares (X-NEXUS-Token, Host guard) & config
│   │   ├── db/migrations/           # Sequential PRAGMA user_version migrations (0001..0017)
│   │   └── services/                # CDP browser agent, OCR helper, Whisper STT, AI providers
│   └── tests/                       # Automated unit & integration tests (isolated temp DBs)
├── desktop/                         # Electron main shell, ProcessManager, preload IPC & click-through overlay.html
├── frontend/                        # React 19 + Vite + TypeScript Spatial Glass UI + MINI BLOB
├── docs/                            # System architecture, security design, API & hardware specs
└── benchmarks/                      # Empirical hardware benchmarking methodology & reports
```

---

## Quickstart Guide

### Prerequisites
- Python 3.11 or newer
- Node.js 18+ and npm
- [Ollama](https://ollama.ai) running locally (or a local GGUF bundle imported via `.gguf` Finder):
  ```bash
  ollama pull qwen2.5:3b   # recommended minimum for automatic action switching
  ollama pull gemma3:1b    # lightweight option for fast general chat
  ```

### 1. Backend Setup
```bash
cd backend
python -m venv .venv
# Windows PowerShell:
.venv\Scripts\Activate.ps1
pip install -r requirements.txt
```

Run the backend manually:
```bash
uvicorn app.main:app --host 127.0.0.1 --port 8765
```

### 2. Frontend & Desktop Launch
```bash
npm --prefix frontend install
npm --prefix desktop install

# Build production UI & Electron shell
npm --prefix frontend run build
npm --prefix desktop run build
```
### 3. Build & Launch with Rust Primary Backend (Recommended)
```bash
# Build the Rust primary backend (offline-capable once dependencies are cached)
cargo build --manifest-path rust/Cargo.toml --release --offline

# Launch Electron with Rust as the primary backend (Windows PowerShell)
$env:NEXUS_BACKEND_ENGINE = "rust"
npm --prefix desktop start
```
Then launch via **`NEXUS.exe`** (or run `create_desktop_shortcut.ps1` to pin NexusBlob to your Windows Desktop).

---

## Running Test Suites

```bash
# Rust workspace tests (76 tests across 12 crates)
cargo test --manifest-path rust/Cargo.toml --offline

# Frontend TypeScript check, unit tests (5 tests), and Vite build
npm --prefix frontend test
npm --prefix frontend run build

# Electron TypeScript tests (5 tests) and build
npm --prefix desktop test
npm --prefix desktop run build
```

---

## Documentation Index

- [Architecture & IPC Blueprint](docs/ARCHITECTURE.md)
- [Resource Management & Telemetry](docs/RESOURCE_MANAGEMENT.md)
- [Model Benchmark Data & Concurrency](docs/MODEL_BENCHMARKS.md)
- [Target Hardware Constraints Profile](docs/HARDWARE_PROFILE.md)
- [Local Security & Privacy Design](docs/SECURITY_DESIGN.md)
- [FastAPI Endpoint Reference](docs/API_REFERENCE.md)
- [Test Suite Breakdown & Coverage](docs/TESTING.md)
- [Known Hardware & Software Limitations](docs/KNOWN_LIMITATIONS.md)
- [Development History & Phase Commits](docs/DEVELOPMENT_HISTORY.md)
- [Future Engineering Milestones](docs/FUTURE_IMPROVEMENTS.md)

---

## License & Privacy

Licensed under the **MIT License** — see [`LICENSE`](LICENSE). Copyright (c) 2026 nexusblob.

Privacy guarantees and local-storage boundaries are documented in [`PRIVACY.md`](PRIVACY.md).
