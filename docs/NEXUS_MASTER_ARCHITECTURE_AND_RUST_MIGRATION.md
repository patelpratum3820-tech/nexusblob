# NEXUS (NexusBlob) — Master Architecture, Privacy-First Hybrid AI & Rust Migration Specification

> **Document Status:** READ-ONLY ARCHITECTURE SPECIFICATION — **No implementation approved yet.**
> **Repository Baseline:** Branch `main`, HEAD `11318d9`, inspected on `2026-12-21`.
> **Product Identity:** Visible brand is **NexusBlob** (repo `nexusblob`); internal identifiers (`nexus.db`, `X-NEXUS-Token`, `NEXUS_SESSION_TOKEN`, `nexusAPI`, `/api/*`) remain preserved for compatibility.
> **Toolchain Check:** `rustc` / `cargo` — **not currently installed** on this host (`RUST_TOOLCHAIN_NOT_FOUND`).

---

## Executive Decisions Summary

1. **Gradual Strangler-Fig Rust Migration (Backend Only):** Rust becomes the primary backend & orchestration engine (`tokio`, `axum`, `serde`, `sqlx` or `rusqlite`, `reqwest`). **React 19 + TypeScript** stays the frontend; **Electron** stays the desktop shell (Tauri is *not* an automatic replacement due to existing Win32 capture/DPI, `desktopCapturer`, `win32cred`, and hardened IPC tests); **Ollama** remains an independent model runtime; **SQLite (WAL)** remains the persistent store.
2. **Mandatory NEXUS Privacy Gateway:** Every data flow connecting personal sources (Gmail, Calendar, Screen, Files, Android notifications) to *any* AI provider passes deterministically through the Privacy Gateway (permission check → minimization → sensitive-data detection → redaction → destination validation → explicit cloud-transmission approval). Local-first is the default.
3. **Provider-Independent Computer Control:** Screen intelligence and computer automation live behind a provider-agnostic interface (`ActionExecutor` + `ScreenContextProvider`). Switching between local Ollama and cloud Gemini/OpenAI/Anthropic never requires rebuilding automation.
4. **Strict Sequencing Gate (Stability First):** Do **not** mix ongoing database-isolation work (e.g., Batch 4A) with the Rust migration. Complete and verify the Python baseline first, then begin Stage R0 (Rust workspace & contract harness) against a frozen baseline.

---

## 1. Current Architecture Assessment (Verified Code Evidence)

### 1.1 Repository & Component Inventory
- **Backend (`backend/app/`):** 74 Python modules under FastAPI `0.128.0` / Uvicorn `0.40.0` / Starlette `0.50.0` / HTTPX `0.28.1` / Pydantic `2.12.5` (pinned in `backend/requirements.txt`).
  - **Entrypoint:** `backend/app/main.py` (95 lines) — registers 17 routers, pure-ASGI middleware stack (`HostValidationMiddleware` → `CORSMiddleware` → `SessionAuthMiddleware`), fail-closed `recover_on_startup()`, and graceful shutdown.
  - **Largest Modules:** `api/ai_provider.py` (1,597), `services/actions.py` (1,533), `services/ai/ollama.py` (1,325), `services/ai/setup.py` (833), `services/conversations.py` (710), `services/ai/embedded.py` (673), `services/voice/service.py` (649), `services/email_notifier.py` (607), `services/resource_mgr.py` (516), `services/project_advisor.py` (518), `services/remote_access.py` (517), `services/desktop_agent/finder.py` (527), `services/desktop_agent/organizer.py` (521), `services/ai/process_inspector.py` (492).
- **Desktop Shell (`desktop/src/`):** 6 TypeScript modules (`main.ts`, `preload.ts`, `processManager.ts`, `companionWindow.ts`, `captureManager.ts`, `visionContract.ts`) + standalone `companion.html`, `companionRenderer.js`, `regionSelector.html`.
  - Uses `sandbox: true`, `contextIsolation: true`, `nodeIntegration: false`, `isTrustedRendererFrame(event)` IPC guards, RAM-only `CaptureStagingStore`, and strict `ownedPids` lifecycle tracking (`ProcessManager`, including on-demand managed local Ollama launch for vision).
- **Frontend (`frontend/src/`):** React 19 + TypeScript + Vite 6.4.6. Spatial Glass Light/Dark UI (`Today | Chat | Voice | Projects | Settings`), tabbed Settings, Voice Studio (`Audio → Text` + `Ask AI & Speak`), and `MINI BLOB` floating companion theme sync.
- **Database (`backend/data/nexus.db`):** SQLite in WAL mode (`PRAGMA journal_mode = WAL`, `foreign_keys = ON`, `synchronous = NORMAL`). Dynamic test override via `NEXUS_DB_PATH` in `backend/app/db/database.py`.
  - **Migrations (`backend/app/db/migrations/`):** 15 numbered scripts (`0001`–`0004`, `0007`–`0017`; note `0005` and `0006` are absent from the directory sequence).
- **Automated Test Baseline:** **259 total tests** — `249` Python `test_*` methods across 42 test files (`backend/tests/`), `5` Electron desktop tests (`desktop/tests/lifecycle.test.mjs`), `5` React frontend tests (`frontend/tests/ui-and-api.test.mjs`).
- **Git State:** Branch `main`, HEAD `11318d9`, clean except two pre-existing untracked 0-byte files (`2164`, `2556`). No `.db`, `.env`, or `.exe` files tracked.

### 1.2 Completed vs. Incomplete vs. Proposed Capabilities

| Capability | Status | Code Evidence |
| :--- | :--- | :--- |
| Loopback auth (`X-NEXUS-Token`), Host validation, CORS | **Existing** | `backend/app/core/security.py` (pure ASGI, SSE-safe) |
| Fail-closed resource guard (Win32 ctypes CPU/RAM) | **Existing** | `backend/app/services/resource_mgr.py` |
| Single-slot atomic generation lease & startup quarantine | **Existing** | `backend/app/services/ai/coordinator.py`, `process_inspector.py` |
| Local Ollama + embedded `llama-server` + Mock fallback | **Existing** | `backend/app/services/ai/{factory,ollama,embedded,mock}.py` |
| Safe Level 2 actions, allowlist, 24h Undo, UIA inspection | **Existing** | `backend/app/services/actions.py`, `desktop_agent/` |
| Screen/window/region capture + RAM staging + streaming vision | **Existing** | `desktop/src/captureManager.ts`, `vision_decoder.py`, `ai_provider.py` |
| Read-only IMAP Email Notifier (`win32cred` vault) | **Existing** | `backend/app/services/email_notifier.py` |
| Secret scrubber safety net | **Existing** | `backend/app/core/scrubber.py` |
| Tailscale-only remote pairing & revocable device tokens | **Existing** | `backend/app/services/remote_access.py`, `api/remote.py` |
| Push-to-Talk STT (`faster-whisper`) + TTS (`SAPI5`) | **Existing** | `backend/app/services/voice/`, `usePushToTalk.ts` |
| Declarative skills manifest registry | **Existing** | `backend/app/services/skills.py`, `api/skills.py` |
| Conversation branching & revisions | **Existing** | `0017_conversation_revisions.py`, `services/conversations.py` |
| **Dedicated Privacy Gateway** (redaction + cloud approval) | **Proposed** | Only partial secret scrubbing exists today (`scrubber.py`) |
| **Cloud AI Providers** (Gemini / OpenAI / Anthropic) | **Proposed** | Only `Ollama`, `Embedded`, `Mock` exist today |
| **Gmail OAuth 2.0 & Google Calendar API** | **Proposed** | Current email is read-only IMAP; no Calendar integration |
| **Full Computer Automation Loop** (`observe→reason→act→verify`) | **Incomplete** | `uia_agent.py` exists; no full multi-step visual fallback loop |
| **Rust Backend (`nexus-core`)** | **Proposed** | Not started; toolchain not yet installed |
| **Android Companion & Relay Connectivity** | **Incomplete** | Tailscale backend API exists; no Android app/relay yet |
| **AI Company Multi-Agent Orchestrator** | **Proposed** | Single assistant + task router only |

### 1.3 Critical Baseline Discrepancy Flagged
- **Resource Threshold Mismatch:** This architecture brief references a **70% CPU limit and 2.5 GB RAM reserve**. Actual repository code (`backend/app/core/config.py`) currently enforces:
  - `HARD_MAX_CPU_PERCENT = 80.0` (80%)
  - `HARD_MIN_AVAILABLE_RAM_GB = 2.0` (2.0 GB)
- **Required Decision:** Confirm before Stage R1 whether Rust should preserve `80% / 2.0 GB` (matching current tests) or tighten to `70% / 2.5 GB` via an approved policy update.

---

## 2. Proposed Target Architecture

```text
+----------------------------------------------------------------------+
|                    CLIENT & COMPANION LAYER                          |
|  React 19 + TS Workspace   |   MINI BLOB Companion   | Android/Web   |
|  (Electron Renderer)       |   (Electron Floating)   | (Tailscale)   |
+----------------------------+-------------------------+---------------+
                             | Trusted IPC / HTTPS (Tailscale)
+----------------------------v-----------------------------------------+
|                ELECTRON DESKTOP SHELL (SECURITY BOUNDARY)            |
|  main.ts · preload.ts · captureManager.ts · ProcessManager           |
|  (Owns session token, screen capture buffers, child PID lifecycle)   |
+----------------------------+-----------------------------------------+
                             | Loopback 127.0.0.1 + X-NEXUS-Token
+----------------------------v-----------------------------------------+
|                  RUST CORE BACKEND (`nexus-core`)                    |
|  Axum HTTP/SSE Router  ·  Tokio Async Runtime  ·  Serde Schemas      |
|                                                                      |
|  +-----------------------+  +-------------------------------------+  |
|  | 4-Level Permission    |  | ResourceGuard (Win32 API)           |  |
|  | Engine (Deterministic)|  | + Single-Slot GenerationLease       |  |
|  +-----------------------+  +-------------------------------------+  |
|                                                                      |
|  +----------------------------------------------------------------+  |
|  |              NEXUS PRIVACY GATEWAY (MANDATORY)                 |  |
|  |  Permission Check -> Minimization -> Sensitive Data Detection  |  |
|  |  -> Redaction -> Destination Validation -> Cloud Approval Gate   |  |
|  +----------------------------------------------------------------+  |
|                                                                      |
|  +-----------------------+  +-------------------------------------+  |
|  | Personal Connectors   |  | Computer Intelligence Engine        |  |
|  | Gmail · Calendar ·    |  | Screen Capture · UIA · Browser DOM  |  |
|  | Files · Android Notif |  | Action Executor (Provider-Agnostic) |  |
|  +-----------------------+  +-------------------------------------+  |
|                                                                      |
|  +----------------------------------------------------------------+  |
|  | Unified Hybrid AI Provider Engine                              |  |
|  | Capability Registry · Task Orchestrator · Streaming & Cancel   |  |
|  +------+-----------+------------+-----------+--------------------+  |
|         |           |            |           |                       |
+---------+-----------+------------+-----------+-----------------------+
          v           v            v           v
   [Ollama Local] [Embedded]  [Gemini API] [OpenAI / Anthropic]
   127.0.0.1:11434 llama-srv  (BYO Key)    (BYO Key)
                                                 |
   [SQLite WAL: nexus.db]  [Windows Credential Manager / OS Vault]
```

### 2.1 Rust Technology Evaluation & Justification

| Crate / Technology | Role | Justification | Alternatives Considered |
| :--- | :--- | :--- | :--- |
| **`tokio`** | Async runtime, tasks, timers, cancellation (`CancellationToken`) | Industry standard, cooperative cancellation maps cleanly to `abort_event` and generation leases. | `async-std` (smaller ecosystem) |
| **`axum`** | HTTP/SSE API server | Pure `tower` middleware stack (mirrors Starlette pure-ASGI approach, zero SSE buffering), ergonomic typed extractors. | `actix-web` (heavier macro surface) |
| **`serde` + `serde_json`** | Request/response/manifest schemas | Strict compile-time validation replacing Pydantic; zero-cost deserialization. | Manual parsing (error-prone) |
| **`rusqlite` (bundled) + `r2d2`/actor** *or* **`sqlx`** | SQLite WAL persistence | **`rusqlite`** (or dedicated single-writer DB actor thread) is preferred over `sqlx` for SQLite because it supports FTS5, `PRAGMA user_version`, custom `backup` API, and exact synchronous WAL guarantees without compile-time DB coupling. | `sqlx` (better for Postgres; SQLite WAL writer contention still needs serialization) |
| **`reqwest` (`rustls-tls`)** | Ollama & cloud provider HTTP/SSE client | Memory-safe TLS without OpenSSL DLL pain on Windows; native streaming bytes support. | `hyper` directly (too low-level) |
| **`windows` crate** | Win32 telemetry, PID creation-time lineage, Credential Manager (`CredWriteW`/`CredReadW`), UI Automation | Replaces `ctypes` + `pywin32` + `comtypes` with strongly-typed, zero-Python bindings. | Shelling out to PowerShell (too slow) |
| **`image` crate** | Bounded image validation & normalization | Pure-Rust decoding with dimension/byte limits, avoiding Python Pillow subprocess quirks (still run with strict pixel/memory caps). | Keeping Python Pillow sidecar |
| **Keep Electron** | Desktop shell | Preserves `desktopCapturer`, mixed-DPI region overlay, `companionWindow`, and verified IPC security tests. Revisit Tauri only *after* Rust backend completes. | Tauri (premature rewrite risk) |

---

## 3. System Component Diagram

```mermaid
flowchart TB
    subgraph UI ["Frontend & Companion (Unchanged Stack)"]
        React["React 19 + TS Workspace"]
        Blob["MINI BLOB Floating Companion"]
        Mobile["Android / Remote Web Client"]
    end

    subgraph Shell ["Electron Main Process"]
        IPC["Trusted IPC + RAM CaptureStaging"]
        PM["ProcessManager (Owned PIDs)"]
    end

    subgraph Core ["nexus-core (Rust Workspace)"]
        API["nexus-api (Axum HTTP/SSE :8765)"]
        Auth["Auth & HostValidation Middleware"]
        Perm["nexus-permissions (Level 1-4 Engine)"]
        PG["nexus-privacy-gateway (Mandatory Gate)"]
        Orch["nexus-orchestrator (Tasks & Future Agents)"]
        Prov["nexus-providers (Ollama/Embedded/Cloud)"]
        Comp["nexus-computer (UIA/DOM/Visual Actions)"]
        Conn["nexus-connectors (Gmail/Calendar/Files)"]
        Res["nexus-resource (Win32 Guard & Lease)"]
        DB["nexus-db (SQLite WAL + Migrations)"]
        Sec["nexus-vault (Windows Cred Manager)"]
    end

    subgraph Sidecar ["Temporary Python Sidecar (Until Ported)"]
        VoicePy["faster-whisper STT / SAPI5 TTS"]
        DocPy["Optional Document Parsers"]
    end

    React --> IPC --> Auth --> API
    Blob --> IPC
    Mobile -->|Tailscale HTTPS + Device Token| Auth
    PM --> Core
    PM --> Sidecar
    API --> Perm --> PG --> Prov
    API --> Orch --> Comp
    Orch --> Conn --> PG
    API --> Res --> Prov
    Core --> DB
    Core --> Sec
    Core -.->|Loopback Token IPC| Sidecar
```

---

## 4. Data-Flow Diagrams

### 4.1 Local-First Calendar Query (Scenario A)
```text
User: "What is my next meeting?"
  -> Permission Engine verifies Level 1 (calendar.read)
  -> Google Calendar Connector fetches only next 24h upcoming events (title, start, end)
  -> Privacy Gateway minimizes payload (strips attendee emails/notes unless requested)
  -> Destination Check: Local Ollama selected -> No cloud approval prompt required
  -> Local Model generates concise answer -> Response Validator checks no leaked tokens
  -> UI displays answer + source metadata ("Google Calendar · Local Ollama")
```

### 4.2 Email Summary with Optional Cloud Escalation (Scenario B)
```text
User: "Summarize my latest internship email."
  -> Permission Engine verifies Level 1 (gmail.read)
  -> Gmail Connector fetches single matching message (never entire inbox)
  -> Privacy Gateway scans & redacts secrets/OTPs/IDs
  -> Policy Check:
       If Local AI can handle -> stays 100% on-device
       If Cloud AI selected/required ->
         Show Disclosure Card: provider, model, exact redacted excerpt, byte size
         Wait for explicit user approval (one-time token bound to payload hash)
  -> Transmit only approved minimized excerpt over TLS -> Return summary + audit log
```

### 4.3 Screen Understanding Flow (Scenario C)
```text
User: "Explain this error." (Explicit capture trigger)
  -> Electron captures display/window/region into RAM CaptureStagingStore
  -> Active screen-sharing indicator shown in UI + MINI BLOB
  -> Capability Check: does selected model advertise `vision: true`?
       Prefer local vision (Ollama `moondream` / compatible verified model)
       If cloud vision requested -> explicit screenshot disclosure + approval
       Never silently upload screenshots
  -> Response returned as untrusted plain data (NEVER routed into action execution)
```

---

## 5. NEXUS Privacy Gateway Design (Highest Priority)

- **What it does:** Mandatory deterministic pipeline sitting between *all* personal data connectors / screen captures and *all* AI providers (local or cloud).
- **Why it is needed:** Current `scrubber.py` only checks memory writes and logs. It does not govern cloud prompt payloads, minimize connector data, or enforce explicit cloud transmission consent.
- **How it works (6 deterministic stages):**
  1. **Permission Validation:** Confirm caller holds required Level 1–4 grant from `nexus-permissions`.
  2. **Data Minimization:** Slice payloads strictly to task scope (e.g., 1 email, next 3 events, selected region crop).
  3. **Sensitive-Data Detection:** Extend `scrubber.py` regex rules (API keys, JWTs, PEM blocks, passwords, URLs with creds, OTPs, payment numbers, Aadhaar/SSN-like patterns).
  4. **Redaction Engine:** Replace matched spans with deterministic typed placeholders (`[REDACTED:API_KEY_1]`) stored only in an ephemeral per-request RAM map (optional local re-hydration after response).
  5. **Destination Validation:** Classify target provider (`local_loopback` vs. `cloud_external`). Enforce per-source privacy rules (e.g., `screen: local_only`, `gmail: ask_before_cloud`).
  6. **Cloud Transmission Approval:** For any `cloud_external` request containing personal data or screenshots, issue a short-lived single-use approval token bound to `(provider, model, payload_sha256, expiry)`. No token → request fails closed (HTTP `403`).
- **Response Validation:** Scan model outputs before rendering/logging; strip executable instructions from untrusted content; never feed provider responses directly into OS automation without deterministic validation.
- **Dependencies:** `nexus-permissions`, `nexus-vault`, `regex`, `sha2`, `nexus-db` (audit metadata only — never raw secrets or screenshots).
- **Security Implications:** Deterministic code boundary — the LLM cannot override Privacy Gateway policy.
- **Resource Requirements:** Negligible (<2 ms CPU for text scanning, <5 MB RAM).
- **Complexity:** Medium.
- **Testing:** Unit tests for every redaction rule, bypassed-gateway compile-time type barrier (providers accept `ApprovedPayload`, not raw strings), forged/expired/wrong-hash approval tokens, zero-secret log assertions.

### 5.1 Honest Encryption & Privacy Definitions

| Term | What It Actually Means in NexusBlob |
| :--- | :--- |
| **Encryption in transit** | TLS (`rustls` / HTTPS) protects data traveling between your PC and a cloud provider (or phone over Tailscale) from network eavesdroppers. **Does NOT hide data from the cloud provider itself.** |
| **Encryption at rest** | Credentials/OAuth tokens are stored in **Windows Credential Manager** (DPAPI-protected OS vault). Optional SQLCipher/encrypted backups protect stored DB files on disk while locked. |
| **End-to-end encryption (E2EE)** | Only sender and final recipient hold decryption keys (possible between your Android phone and laptop over Tailscale/relay, **NOT** possible when sending prompts to standard cloud LLM APIs). |
| **Local processing** | Prompt, image, and audio stay on `127.0.0.1` via Ollama / `llama-server` / `faster-whisper`. Zero external network calls. |
| **Cloud processing** | **Cloud providers MUST receive readable (decrypted) content to generate answers.** TLS protects it on the wire, not inside the provider's inference servers. Policy, retention, and training opt-outs depend on that provider's API terms. |
| **Data minimization** | Send only the exact fields/crop needed to answer the question — never full inboxes, full calendars, or entire drives. |
| **Redaction** | Strip recognizable secrets and identifiers *before* constructing the outbound payload. |

---

## 6. Threat Model

| Threat | Vector | Mitigation | Residual Risk |
| :--- | :--- | :--- | :--- |
| **Prompt Injection** | Malicious text inside webpage, email, file, or screenshot instructs AI to run OS actions | Strict untrusted-data tagging; vision/email/web outputs NEVER enter action router; deterministic `user_typed` / explicit-approval enforcement | User could still be tricked into approving a misleading plan card |
| **Silent Cloud Exfiltration** | Bug or plugin sends local screenshot/email to external LLM | Rust type-level `ApprovedPayload` gate inside Privacy Gateway; default `local_only`; audit log for every outbound call | Misconfigured user policy (`always_allow_cloud`) |
| **Localhost DNS Rebinding / CSRF** | Malicious browser tab calls `127.0.0.1:8765` | `HostValidationMiddleware` + constant-time `X-NEXUS-Token` + strict CORS allowlist | Same-user local malware can inspect process memory |
| **Credential Leakage** | API keys/OAuth tokens saved to SQLite memory or printed in logs | Windows Credential Manager (`win32cred`/`CredWriteW`), secret scrubber before memory writes, redacting tracing formatter | Scrubber is pattern-based, not mathematically complete |
| **Dual-Backend Split-Brain** | Python and Rust backends both touch `nexus.db` or Ollama simultaneously during migration | Single-owner lockfile (`nexus-backend.lock`) + Electron `ProcessManager` spawns only one active primary backend port owner | Manual developer mislaunch bypassed by lockfile |
| **Unbounded Resource / OOM** | Large image/video or concurrent model loads freeze 16 GB laptop | Single-slot `GenerationLease`, Win32 telemetry fail-closed admission, strict pixel/byte decode caps, killable worker | Other heavy apps can still exhaust RAM after admission |
| **Remote Exposure** | Port 8765 exposed to public internet | Loopback binding only; remote access strictly Tailscale-only (`100.64.0.0/10`) with revocable device tokens & 120s pairing codes | Compromised paired phone until revoked |

---

## 7. Rust Migration Strategy (Incremental Strangler-Fig)

- **Hard Rule:** **Never rewrite the entire backend in one step.** Maintain parity with the 259 existing tests and keep one active backend owning `nexus.db` and Ollama at a time.
- **Prerequisite:** Complete and stabilize any pending Python safety work (including Batch 4A DB isolation) **before** starting Stage R0.
- **Routing Strategy During Migration:**
  - Electron `ProcessManager` launches the **primary server** (initially Python, later Rust `nexus-core.exe`).
  - Migrated routes execute natively in Rust; unmigrated routes proxy over a private loopback port with a separate internal token (`X-NEXUS-Internal-Token`) to the Python sidecar until ported.
  - Only **one** process owns SQLite writes and `GenerationLease` at any migration stage.
- **Concurrency & Streaming Parity:**
  - `SharedGenerationCoordinator` → Rust `GenerationLease` (`tokio::sync::Mutex` for microseconds-short state transitions + `Arc<AtomicBool>` / `CancellationToken` + persisted SQLite `in_flight` recovery record).
  - Never clear unresolved upstream quarantine on client disconnect or mere listener-PID exit — preserve exact PID creation-time lineage checks.
- **Rollback Strategy:** Every stage runs behind an Electron launch flag (`NEXUS_BACKEND_ENGINE=python|rust`). Flipping the flag reverts cleanly to the verified Python baseline in seconds with zero schema breakage.

---

## 8. Python-to-Rust Module Mapping (All 74 Modules)

| Domain | Existing Python Modules | Target Rust Crate / Module | Migration Phase | Strategy |
| :--- | :--- | :--- | :--- | :--- |
| **Core & Config** | `core/config.py`, `core/scrubber.py`, `core/security.py` | `crates/nexus-core/{config,scrubber,security}.rs` | R1 | Direct rewrite (`regex`, `hmac`, `subtle`) |
| **Entrypoint & Middleware** | `main.py` | `crates/nexus-api/src/main.rs` | R1 | Axum router + Tower ASGI-equivalent layers |
| **Database Layer** | `db/database.py`, `db/migrator.py`, `db/migrations/0001..0017` | `crates/nexus-db/` | R2 | Single-writer actor over `rusqlite` (preserves exact `user_version` & FTS5) |
| **System & Resources** | `api/system.py`, `api/resources.py`, `services/resource_mgr.py`, `services/self_knowledge.py` | `crates/nexus-resource/`, `api/{system,resources}.rs` | R2 | Native `windows` crate Win32 memory/CPU APIs |
| **Vault & Credentials** | `email_notifier.py` (vault helpers) | `crates/nexus-vault/` | R2 | `CredReadW` / `CredWriteW` / `CredDeleteW` |
| **Privacy Gateway** | *(New — extends `scrubber.py`)* | `crates/nexus-privacy-gateway/` | R3 | New mandatory boundary before cloud providers |
| **Permission Engine** | *(Extends `actions.py` allowlists)* | `crates/nexus-permissions/` | R3 | Centralized Level 1–4 policy + audit trail |
| **AI Coordination & Providers** | `services/ai/{base,factory,coordinator,registry,task_router,benchmarks,setup,ollama,embedded,mock,process_inspector}.py`, `api/ai_provider.py` | `crates/nexus-providers/`, `crates/nexus-process/` | R4 | `reqwest` streaming, `CancellationToken`, single-slot lease, cloud adapters |
| **Vision Decoding** | `services/ai/vision_decoder.py` | `crates/nexus-vision-decode/` | R4 | Bounded `image` crate worker process (strict pixel/byte limits) |
| **Conversations, Memory, Notes** | `api/{conversations,memory,notes,projects,discovery}.py`, `services/{conversations,memory,notes,embeddings,discovery,project_advisor,coding_helper}.py` | `crates/nexus-workspace/` | R5 | Exact REST parity + FTS5 + embedding client |
| **Actions, Timeline, Routines, Skills** | `api/{actions,files,skills,workspace_files}.py`, `services/{actions,timeline,routines,skills}.py`, `services/desktop_agent/{finder,organizer,__init__}.py` | `crates/nexus-computer/`, `crates/nexus-actions/` | R6 | Deterministic allowlists, 24h Undo, temp-dir tests |
| **UIA Desktop Automation** | `services/desktop_agent/uia_agent.py` | `crates/nexus-computer/uia.rs` | R6 | Native `windows` `IUIAutomation` (drops `comtypes`) |
| **Research, Free APIs, Remote, Email** | `api/{research,free_apis,remote,email_notifier}.py`, `services/{research,free_apis,remote_access,email_notifier}.py` | `crates/nexus-connectors/`, `crates/nexus-remote/` | R7 | Add Gmail/Calendar OAuth alongside IMAP |
| **Voice (Temporary Sidecar)** | `api/voice.py`, `services/voice/{service,profiles,__init__}.py` | **Keep Python sidecar initially** | R8 (Optional) | Wrap `faster-whisper` / `SAPI5` behind loopback RPC until `whisper-rs` / TTS parity is benchmarked |

---

## 9. API Compatibility Strategy

- Preserve existing `/api/*` paths, HTTP status codes, JSON keys, and SSE event shapes (`start`, `token`, `done`, `error`).
- Preserve header contracts: `X-NEXUS-Token`, `X-NEXUS-Confirm: shutdown`, `X-NEXUS-Device-Token`.
- Maintain a **Contract Test Suite** running the existing HTTP/JSON assertions against *both* Python and Rust backends before flipping Electron's default.
- New capabilities (Privacy Gateway disclosures, cloud provider setup, Calendar/Gmail OAuth) add versioned endpoints under existing prefixes (`/api/privacy/*`, `/api/providers/*`, `/api/calendar/*`) without breaking existing UI callers.

---

## 10. Database Migration & Preservation Plan

- **Zero Destructive Changes:** Rust reads and writes the *exact existing* `backend/data/nexus.db` (WAL mode, `PRAGMA user_version`, existing FTS5 tables, existing migrations `0001`–`0017`).
- **Pre-Migration Backup:** Mirror `migrator.py` behavior using SQLite's online backup API into `backend/data/backups/` before applying any new schema version (`0018+` for privacy policies, provider registry, OAuth token refs, device pairings).
- **Single-Writer Guarantee:** Acquire an OS file lock (`backend/data/nexus-backend.lock`) at startup; fail closed if another NEXUS backend already holds the lock.
- **No Secrets in SQLite:** Store only opaque vault key references (e.g., `vault://nexus/gemini_api_key`), never raw API keys or OAuth tokens.

---

## 11. Unified Hybrid AI Provider Engine

- **Provider Trait (`AIProvider`):** Common interface implemented by `OllamaProvider`, `EmbeddedLlamaProvider`, `GeminiProvider`, `OpenAIProvider`, `AnthropicProvider`, and `MockProvider`.
- **Truthful Discovery:**
  - Local: Query Ollama `/api/tags` + `/api/show` and embedded `backend/models/*.gguf`. Never display unavailable models as installed.
  - Cloud: Query provider model-list endpoints after user saves their BYO API key in Windows Credential Manager; display connection health and errors clearly.
- **Capability Metadata (per model):** `text`, `vision`, `tool_calling`, `streaming`, `context_window`, `embeddings`, `locality` (`local` / `cloud`), `license_status`, `min_ram_gb`.
- **Orchestrator Selection Inputs:** Required capability (e.g., vision), model availability, Privacy Gateway policy, user task assignment / manual override, and `ResourceManager` admission result.
- **Zero Duplicate Coordinators:** All local providers share the single `GenerationLease` (single-model residency). Cloud calls do not consume local RAM slots, allowing lightweight parallel cloud requests only when explicitly permitted.

---

## 12. Computer Intelligence Engine (Provider-Independent)

- **Two Decoupled Subsystems:**
  1. **Screen Intelligence:** Display, window, and region capture (reusing Electron `CaptureStagingStore`), explicit screen-sharing indicator, pause/stop controls, verified vision model routing.
  2. **Computer Automation:** Action executor strictly separated from the AI provider. Changing Ollama ↔ Gemini never changes automation logic.
- **Execution Hierarchy (Strictly Ordered):**
  1. Official APIs (Gmail, Calendar, YouTube, filesystem allowlists).
  2. Browser DOM / accessibility interfaces.
  3. Windows UI Automation (`IUIAutomation`).
  4. Visual screenshot-based element grounding.
  5. Coordinate-based mouse/keyboard actions (last-resort fallback, Level 3/4 gated).
- **Control Loop:** `observe → reason → validate (Permission + Allowlist) → act → verify → log / recover`.
- **Hard Guardrails:** No unrestricted LLM shell commands; per-action timeout & `CancellationToken`; retry cap; risk classification; full audit log; rollback/undo wherever reversible.

---

## 13. Personal Integration Engine (Gmail & Google Calendar)

- **OAuth 2.0 (Installed Desktop App Flow):** System browser consent with PKCE + loopback redirect; tokens encrypted/stored in Windows Credential Manager (never SQLite or logs); automatic rotation & one-click revoke.
- **Least-Privilege Scopes:**
  - Calendar: `calendar.readonly` initially (Level 1); `calendar.events` enabled separately for creating/editing events (Level 2 prepare / Level 3 approved).
  - Gmail: `gmail.readonly` first (search/summarize); `gmail.compose` for drafts (Level 2); `gmail.send` gated strictly behind Level 4 confirmation + recipient/subject/body preview.
- **Existing IMAP Notifier:** Continues working as an optional read-only fallback alongside official Gmail OAuth.
- **Android Calendar & Notifications:** Synced via paired companion permissions (opt-in per category, filtered through Privacy Gateway).

---

## 14. Remote Device Engine

- **No Public Localhost Exposure:** `127.0.0.1:8765` is never forwarded to the public internet.
- **Connectivity Options Evaluated:**
  1. **Tailscale Private Mesh (Recommended Default — Already Partially Built):** Direct WireGuard E2EE tunnel (`100.64.0.0/10`), zero relay servers, revocable per-device tokens (`X-NEXUS-Device-Token`), 120s one-time pairing codes.
  2. **Optional E2EE Relay (Future):** For users without Tailscale — ciphertext-only relay where laptop and phone hold ephemeral pairing keys; relay cannot read prompts or tokens.
- **Desktop Power-Off Behavior:** Explicitly report *"Desktop offline — local AI and PC control unavailable"* in the companion UI. Separately authorized cloud integrations (if configured) remain transparently distinct.
- **Session Controls:** Device inventory UI, last-seen timestamps, granular remote permission scopes, instant one-click device revocation, and rate limiting.

---

## 15. Four-Level Permission Engine

| Level | Name | Behavior | Examples |
| :--- | :--- | :--- | :--- |
| **1** | **READ** | Read approved data & inspect permitted resources | Read calendar, search files in enabled folders, check RAM/CPU |
| **2** | **PREPARE** | Create drafts, plans, previews — ask before executing | Draft email, build file-organization preview, propose action plan |
| **3** | **APPROVED EXECUTION** | Execute permitted reversible actions under user rules | Open allowlisted app/URL, create approved calendar event, move files (with Undo) |
| **4** | **SENSITIVE** | Mandatory explicit confirmation every single time | Send email, delete files, shell allowlist command, cloud upload of screenshots/emails |

- Enforced deterministically in `nexus-permissions` (Rust) — never inferred from or overridden by LLM text.
- Every grant/denial/execution records safe redacted metadata in the audit timeline and can be revoked immediately.

---

## 16. Resource Management & Hardware Impact Assessment

- **Development Reference Machine:** Intel Core i3-1215U · 16 GB RAM · Intel UHD integrated GPU · Windows 11 · No dedicated GPU.
- **Key Invariants Preserved:**
  - Single active local model residency by default.
  - Fail-closed telemetry (if CPU/RAM cannot be read, reject heavy inference).
  - Ownership isolation (never terminate external Ollama or unrelated user processes).
  - Low-frequency / idle-aware sampling (no wasted background polling when hidden).
  - Sequential local model execution by default.
- **Honest Hardware Impact of Rust Migration:**
  - **What improves:** Backend process RAM drops substantially (~15–35 MB RSS vs. ~80–150+ MB Python/FastAPI/Uvicorn), faster cold boot, zero GIL contention, predictable SSE streaming, native Win32 calls without `ctypes`/`pywin32` overhead.
  - **What does NOT change:** LLM inference RAM/CPU (dominated by Ollama / `llama-server` model weights and KV cache), vision encoder cost, and `faster-whisper` audio cost remain virtually identical.

---

## 17. Memory & AI Company (Future Specialized Agents)

- **One Central Orchestrator, Zero Permanent Agent Processes:** Specialized roles (`UI/UX Engineer`, `Bug Hunter`, `Security Engineer`, `Data Integrity Engineer`, `Performance Engineer`, `Architect/Supervisor`, `Teacher`, `Learning`, `Automation`, `Research`) are bounded prompt/tool/permission profiles routed through the single orchestrator and single-slot `GenerationLease`.
- **Memory Safeguards:** All writes pass through secret detection + redaction; project-scoped memory separated from global memory; approved-only persistence; full inspect/edit/delete UI; zero silent credential saving.

---

## 18. User Interface Plan

Align all 11 views with the clean dark-graphite / subtle-accent aesthetic (keeping Light/Dark Spatial Glass parity, zero generic purple gradients, and **zero fake data or dead controls**):
1. Main AI workspace (chat, revisions, streaming, model transparency)
2. Model management (verified local + cloud capabilities, install/remove confirmations)
3. Local & cloud provider settings (connection status, vault-backed BYO keys)
4. Privacy dashboard (outbound transmission log, per-source cloud policy, redaction stats)
5. Screen intelligence controls (mode picker, live indicator, pause/stop)
6. Computer automation activity panel (observe/act/verify log, Undo, emergency stop)
7. Gmail & Calendar integrations (OAuth connect/revoke, least-privilege scopes)
8. Device management (pairing codes, active Tailscale devices, revoke)
9. Permission management (Level 1–4 toggles & audit trail)
10. Resource monitoring (live CPU/RAM, hardware-scaled reserve, mute alerts)
11. Memory & project management (searchable FTS5, project advisor, read-only code helper)

---

## 19. Testing, Failure & Recovery Strategy

- **Automated Pyramid:**
  - Rust `cargo test` unit tests (Privacy Gateway redaction, permission engine, lease atomicity, SQLite migrations, Win32 mocks).
  - Cross-backend HTTP/SSE contract suite executed against both Python and Rust.
  - Existing 249 Python + 5 Electron + 5 React tests remain green until each module retires.
  - Temp-dir-only filesystem tests; isolated temp SQLite copies (never touch live `nexus.db`).
- **Failure & Recovery:**
  - Crash/shutdown during upstream inference keeps persisted `in_flight` marker → startup quarantine remains active until exact PID creation-time lineage confirms termination.
  - Unclean DB migration auto-restores from pre-migration backup.
  - Network/cloud timeout preserves idempotency key and never silently retries mutating actions (e.g., send email).

---

## 20. Phased Implementation Roadmap (Requires Individual Stage Approval)

| Stage | Scope | Key Files / Crates | Acceptance Criteria & Tests | Performance / Security | Rollback |
| :--- | :--- | :--- | :--- | :--- | :--- |
| **Pre-R0** | Finish & verify pending Python safety baseline (DB isolation / threshold decision) | Existing Python repo | All 259 tests green; CPU/RAM threshold decision approved | Zero split-brain | Revert commit |
| **R0** | Install Rust toolchain, create empty `rust/` Cargo workspace, define contract test runner | `rust/Cargo.toml`, CI checks | `cargo check` & contract harness pass against Python | No runtime change | Delete `rust/` |
| **R1** | `nexus-core` (config, scrubber, security) + `nexus-api` Axum skeleton + lockfile | `crates/nexus-core`, `nexus-api` | Auth/Host/CORS parity tests pass; dual-backend lockfile blocks double start | Lower idle RSS | `NEXUS_BACKEND_ENGINE=python` |
| **R2** | `nexus-db` (SQLite WAL + backups + migrations), `nexus-resource`, `nexus-vault` | `crates/nexus-db`, `nexus-resource`, `nexus-vault` | Exact schema parity on temp copy of `nexus.db`; fail-closed telemetry tests | Native Win32 calls | Flip engine flag |
| **R3** | **NEXUS Privacy Gateway** + **4-Level Permission Engine** | `crates/nexus-privacy-gateway`, `nexus-permissions` | `ApprovedPayload` compile barrier; redaction + cloud-approval token tests | Mandatory outbound gate | Flip engine flag |
| **R4** | Unified Hybrid AI Provider Engine (Ollama + Embedded + Gemini/OpenAI/Anthropic) + `GenerationLease` + Vision Decode | `crates/nexus-providers`, `nexus-process` | Single-slot race tests, PID-lineage recovery, live Ollama + mock cloud tests | Preserves single-model residency | Flip engine flag |
| **R5** | Conversations, Memory, Notes, Projects, Self-Knowledge | `crates/nexus-workspace` | FTS5, branching, secret scrubber, API contract parity | Zero secret leakage | Flip engine flag |
| **R6** | Level 2 Actions, File Finder/Organizer (Undo), Native `IUIAutomation` Computer Engine | `crates/nexus-actions`, `nexus-computer` | Temp-dir safety tests, prompt-injection tests, `observe→act→verify` mocks | Drops `comtypes`/`pywin32` | Flip engine flag |
| **R7** | Gmail & Google Calendar OAuth 2.0, Tailscale Remote Engine v2, Privacy Dashboard UI | `crates/nexus-connectors`, `nexus-remote`, React UI | Least-privilege scope tests, token revocation, no public bind | PKCE + OS vault | Disable connectors |
| **R8** | Evaluate Voice sidecar port (`whisper-rs` / TTS) vs. keeping lean Python sidecar | `crates/nexus-voice` | Benchmarked STT latency + RAM on i3-1215U / 16 GB | Only migrate if faster/leaner | Keep Python sidecar |

**Approval Gate:** Each stage (`Pre-R0` → `R8`) requires independent explicit user approval before any code is written.

---

## 21. Approved Decisions Log & Remaining Questions

### Approved & Implemented Rust Foundation (2026-12-21, Stages R0–R8)
1. **CPU / RAM Hard Limits:** Preserved `80% CPU max / 2.0 GB RAM reserve`.
2. **Rust Toolchain:** Installed `rustup 1.29.3` (`rustc 1.100.1`) + VS 2022 C++ Build Tools (`MSVC 14.44.35207`).
3. **First Cloud Provider Adapter:** **Google Gemini** (`nexus-providers`, vault-backed BYO key).
4. **SQLite Crate:** **`rusqlite` `0.33.0`** (bundled SQLite + WAL + online backup API).
5. **Voice Sidecar Decision (Stage R8):** Keep `faster-whisper` (INT8 CPU) + Windows `SAPI5` as a **loopback-only on-demand Python sidecar** behind the typed `nexus-voice` contract (Push-to-Talk only, OFF by default, barge-in cancellation).
6. **12-Crate Workspace (`rust/`):** `nexus-core`, `nexus-db`, `nexus-resource`, `nexus-vault`, `nexus-permissions`, `nexus-privacy-gateway`, `nexus-providers`, `nexus-workspace`, `nexus-computer`, `nexus-connectors`, `nexus-voice`, `nexus-api`. Zero warnings, Python/Electron/React and live `nexus.db` untouched.

### Still Open (Future Deployment Decision)
- **Remote Connectivity Beyond Tailscale:** Is Tailscale-only sufficient for v1, or should an E2EE ciphertext relay be designed later?
