# NexusBlob — Universal AI Computer Use Engine
## Master Product Architecture & Implementation Specification (Phase 0 Audit)

> **Status:** PHASE 0 READ-ONLY AUDIT & ARCHITECTURE SPECIFICATION — **No Phase 1+ implementation approved yet.**
> **Repository Baseline:** Branch `feat/rust-backend-r0-r8`, HEAD `e1ed4a5` (inspected `2026-12-21`).
> **Dirty Working Tree Noted:** `M backend/app/services/actions.py` (uncommitted `APP_ALIASES` fix for `spotify`/`whatsapp`/`discord`/`vlc`), plus pre-existing untracked 0-byte `2164`, `2556`.
> **Guiding Principle:** Build a universal, hardware-adaptive, permissioned computer-use platform — *not* a collection of hardcoded shortcuts.

---

## 1. Verified Existing Architecture (Facts vs. Assumptions)

### 1.1 Confirmed Existing & Reusable Components
| Component | Location | Verified Capabilities |
| :--- | :--- | :--- |
| **Level 2 Action Router** | `backend/app/services/actions.py` | Stage A deterministic routing + typo/alias matching (`APP_ALIASES`, `SITE_ALLOWLIST`), Stage B strict-JSON validator, 17 built-in `APP_ALLOWLIST` apps, `action_allowlist` SQLite table for user-added `.exe` apps, `subprocess.Popen(..., shell=False)`, `https://`-only URLs, Plan Approval cards, `action_logs`. |
| **Restricted Windows UIA Agent** | `backend/app/services/desktop_agent/uia_agent.py` (494 lines) | Native `IUIAutomation` (zero VLM overhead), double-verified `(HWND, PID, normalized exe_path)` binding, `IsPassword=True` redaction, `_BLOCKED_SYSTEM_EXES`, `input_source="ui_tree"` quarantine, `is_windows_session_unlocked()` check, actions: `focus_window`, `invoke_control`, `set_control_text`. |
| **File Finder & Organizer** | `backend/app/services/desktop_agent/{finder,organizer}.py` | Enabled user folders only, deterministic organize preview, rename-on-conflict (never overwrite/delete), 24h Undo batches. |
| **Screen Capture & Staging** | `desktop/src/captureManager.ts` (740 lines) | Display/window/region capture, native resolution default, configurable `maxStagingBytes = 24 MB`, RAM-only staging, `generationSeq`, `single_turn` / `session_until_cleared` / `ttl_5m` retention, mixed-DPI coordinate handling. |
| **AI Coordination & Guardrails** | `backend/app/services/ai/{coordinator,factory,ollama,embedded,mock,process_inspector}.py` | Atomic single-slot lease, startup quarantine recovery (PID creation-time lineage), single active local model residency, on-demand managed Ollama start in `desktop/src/processManager.ts`. |
| **Resource Telemetry** | `backend/app/services/resource_mgr.py` & `rust/crates/nexus-resource` | Win32 fail-closed telemetry, hard baseline `80% CPU / 2.0 GB RAM reserve`, hardware-scaled RAM presets (never exceeds host RAM). |
| **Rust Foundation (R0–R8)** | `rust/` (12 crates, `29/29` tests PASS) | `nexus-core`, `nexus-db` (`rusqlite` WAL), `nexus-resource`, `nexus-vault` (Windows Credential Manager), `nexus-permissions` (Level 1–4), `nexus-privacy-gateway` (6-stage `ApprovedPayload` barrier), `nexus-providers` (Ollama + Embedded + Gemini), `nexus-workspace`, `nexus-computer` (provider-independent execution tiers), `nexus-connectors` (Google OAuth + Tailscale `100.64.0.0/10`), `nexus-voice`, `nexus-api` (live Strangler-Fig streaming proxy: `1.51 MB`, `6.97 MB` RAM, `313 ms` startup). |
| **Electron Security Boundary** | `desktop/src/{main,preload,companionWindow}.ts` | `sandbox: true`, `contextIsolation: true`, `nodeIntegration: false`, `isTrustedRendererFrame(event)`, `X-NEXUS-Token` held strictly in main process. |

### 1.2 Missing Capabilities (Must Be Designed & Built)
- **Adaptive Capability Profiles (`Basic` / `Balanced` / `Advanced`)** spanning 4 GB → 64 GB+ RAM and integrated vs. dedicated GPUs.
- **Universal Web Application Automation** (Playwright / CDP / accessibility tree) for *unfamiliar* websites beyond `SITE_ALLOWLIST`.
- **Controlled Mouse & Keyboard Interaction Adapter** (focus-verified, Level 2–4 gated, emergency-stop bound) for unfamiliar apps lacking UIA/API support.
- **Deterministic Offline OCR** (so text reading works without requiring a local VLM on low-RAM PCs).
- **Multi-Step Universal AI Task Planner** (`observe → plan → risk-check → permission-gate → act → verify → recover`) with pause/resume/cancellation and idempotency.
- **Cross-Platform Adapter Layer** (clean traits for Windows first; macOS and Linux marked *unimplemented* until tested on real systems).
- **Multi-User Isolation** (per-user config, browser profiles, credential scopes, DB ownership — zero hardcoded personal paths).

### 1.3 Verified Facts vs. Recommendations vs. Assumptions
- **Verified Fact:** Current `uia_agent.py` supports `focus_window`, `invoke_control`, `set_control_text` on allowlisted Windows apps only, and refuses locked/UAC desktops.
- **Verified Fact:** Current `APP_ALLOWLIST` + `action_allowlist` requires known apps; unknown apps trigger `+ Add .exe App`.
- **Verified Fact:** No Playwright, Chromium automation, or dedicated OCR engine is currently installed in `backend/requirements.txt` or `rust/Cargo.toml`.
- **Recommendation:** Route *known deterministic* commands directly through the existing Action Router (fast path, ~5–50 ms), and escalate *goal-based / unfamiliar* instructions into the Universal AI Task Planner.
- **Assumption (To Validate):** Target Windows 10/11 users may have Chrome, Edge, or neither — browser automation must detect installed browsers dynamically rather than assuming Chrome.

---

## 2. Universal Product Architecture

```text
User Natural-Language Instruction (Chat / Voice / MINI BLOB / Remote)
                         |
                         v
        [ Existing Action Router — Fast Path ]
        Stage A (Deterministic) -> Stage B (Strict JSON)
           | (Known app/site)            | (Multi-step / unfamiliar goal)
           v                             v
   Existing Verified              [ Universal AI Task Planner ]
   App / Folder / URL             Goal -> State Observe -> Step Plan
   Launch (shell=False)           -> Risk Classify -> Verify Loop
           |                             |
           +--------------+--------------+
                          v
        [ Permission Engine (Level 1–4) + Privacy Gateway ]
        (Deterministic Policy · Redaction · Cloud Approval · Emergency Stop)
                          |
                          v
        [ Provider-Independent Computer Use Engine ]
        Capability Router chooses safest available backend:
          1. Official API / App Integration
          2. Browser DOM / Accessibility (Playwright / CDP)
          3. OS Accessibility Tree (Windows UIA / macOS AX / Linux AT-SPI)
          4. Offline OCR + Element Grounding
          5. Visual Grounding + Controlled Mouse/Keyboard (Last Resort)
                          |
                          v
        [ Platform Adapters ]  (Windows: Implemented First | macOS/Linux: Planned)
                          |
                          v
        [ Post-Action Verification & Honest User Report + Audit Log ]
```

**Core Separation:** The **Task Planner**, **Permission Engine**, **Privacy Gateway**, and **Verification Engine** have **zero** OS-specific or AI-provider-specific dependencies. Swapping Ollama ↔ Gemini or Windows ↔ macOS never rewrites planning logic.

---

## 3. Adaptive Hardware Detection & Capability Profiles

### 3.1 Detected Host Signals (Fail-Safe)
OS version, CPU model/architecture/cores/threads, total & available RAM, GPU vendor/model/dedicated vs. shared VRAM (explicitly marked `unknown` when unavailable — never assumed `0` or unlimited), free disk space, installed browsers, accessibility/UIA availability, installed local AI runtimes (Ollama/GGUF), and network reachability.

### 3.2 Capability Profiles (Advisory Defaults, Not Rigid Locks)
| Profile | Typical Hardware | Default Interaction Stack | AI Model Strategy | Concurrency |
| :--- | :--- | :--- | :--- | :--- |
| **Basic** | 4–8 GB RAM, CPU/iGPU | Deterministic Actions + Browser DOM/A11y + Windows UIA + lightweight OCR | Tiny local model (`0.5B–1B`) or user-configured cloud API; **no mandatory local VLM** | 1 sequential step |
| **Balanced** | 8–16 GB RAM, iGPU/entry dGPU | All Basic + screenshot understanding + multi-tab web flows | `1B–3B` chat/coder + on-demand local vision (`moondream` / compatible) or cloud | Single resident local model |
| **Advanced** | 16–64+ GB RAM, dGPU/VRAM | All Balanced + higher-res visual grounding + complex recovery | Larger local reasoning/vision models fitting detected VRAM/RAM or cloud | Hardware-admitted bounded parallelism |

Users may override profile preferences, **except** hard safety limits enforced by `ResourceManager` (`80% CPU / 2.0 GB RAM reserve` baseline, hardware-scaled upper bounds).

---

## 4. Universal Desktop, Web & File Automation

### 4.1 General Desktop Applications (Unknown Apps Supported Safely)
- Keep existing `APP_ALLOWLIST` fast path for zero-friction launches.
- For **unfamiliar applications**: discover running windows dynamically via OS accessibility APIs (`HWND + PID + exe_path` binding on Windows). Unknown identity ≠ trusted: elevated/system/credential processes (`cmd.exe`, `powershell.exe`, `taskmgr.exe`, `lsass.exe`, `consent.exe`, password dialogs) remain strictly blocked.
- Interaction order: **UIA control invoke/set text → Offline OCR target → Visual grounding + controlled mouse/keyboard**.

### 4.2 Universal Web Application Automation
- Works with **any legitimate website or web app** (project trackers, docs, dashboards, shopping, education, cloud consoles) — no hardcoded site-specific selector dependence.
- Handles SPAs, iframes, multiple tabs, dropdowns, modals, file uploads/downloads, and navigation recovery.
- **Human-in-the-Loop Gate:** Never bypass login, MFA, CAPTCHA, or anti-bot gates. On encountering one, pause cleanly and ask the user to complete it in the visible browser window.
- **Per-User Browser Profile:** Use an isolated user-scoped browser profile directory (never hijack unrelated personal profiles or steal cookies without consent).

### 4.3 Controlled File Workflows
- Supports documents, PDFs, images, audio, video, archives, and code inside user-approved directories.
- Multi-step example (*"Find all PDF/DOCX in Documents, copy to a new folder, summarize"*): discover → preview plan → check Level 3 permission → execute copy (never overwrite/delete silently) → verify output files exist & match count → summarize via Privacy Gateway.

---

## 5. Universal Computer Interaction Interface (19 Primitives)

Defined behind a single trait/interface (`ComputerAdapter`) so backends remain swappable:
- **Observation:** `capture_screen`, `list_windows`, `ocr_region`, `inspect_accessibility_tree`, `inspect_browser_dom`, `analyze_screenshot`.
- **Pointer & Keyboard:** `mouse_move`, `mouse_click`, `mouse_double_click`, `mouse_drag`, `mouse_scroll`, `keyboard_type`, `keyboard_hotkey`.
- **Lifecycle & OS:** `focus_window`, `manage_window`, `navigate_browser`, `handle_file_dialog`, `handle_app_dialog`, `verify_state`.

Every mutating primitive requires: `(target_binding, permission_token, timeout_ms, cancellation_token, idempotency_key)`.

---

## 6. Universal AI Task Planner & Verification Loop

### 6.1 12-Step Execution Loop
1. Receive instruction → 2. Identify goal → 3. Check required capabilities/models → 4. Observe current state → 5. Build structured step plan → 6. Classify risk (Level 1–4) → 7. Enforce permissions → 8. Execute **one** controlled step → 9. Observe post-state → 10. Verify explicit success condition → 11. Continue, bounded-retry, or ask user → 12. Report verified actual outcome (never fake success).

### 6.2 Explicit Verification Rules
- **Open app:** verify window exists matching executable/title.
- **Play media:** verify media/playback state where exposed (else report *"Opened app — could not verify playback"* honestly).
- **Copy/move file:** verify destination path exists and byte size matches.
- **Form/event submit:** verify resulting confirmation text/record before marking done.
- **Uncertainty rule:** stop rather than guess on consequential actions.

### 6.3 Multi-Step Controls
Sequential execution with dependency tracking, intermediate artifacts, pause/resume (safe boundaries only), instant global **Emergency Stop**, duplicate-action prevention (idempotency keys), per-step timeouts, and honest partial-completion reports.

---

## 7. Permission, Privacy & Multi-User Security

### 7.1 Four-Level Permission Model (Backend-Enforced)
| Level | Scope | Examples |
| :--- | :--- | :--- |
| **1 — Observe** | Read-only screen/window/UI/file inspection | Capture screen, list open windows, read calendar |
| **2 — Basic Interaction** | Navigation & non-destructive input | Open app/site, search, click, type, scroll |
| **3 — Controlled Operations** | Reversible file/app changes | Create/copy/move files, edit docs, upload/download |
| **4 — Sensitive Operations** | **Mandatory explicit confirmation every time** | Delete/overwrite files, send email/message, payments, install software, security settings, sharing personal data, legal/financial submissions |

### 7.2 Security & Multi-User Guarantees
- **Prompt-Injection Defense:** Content from webpages, emails, files, screenshots, and accessibility trees is permanently tagged untrusted and can **never** trigger actions or alter permissions.
- **Multi-User Isolation:** Store settings, DB (`nexus.db`), browser profiles, app allowlists, and credential vault entries scoped per OS user profile — zero hardcoded usernames, paths, or model directories.
- **Privacy Gateway Integration:** Reuses `rust/crates/nexus-privacy-gateway` (`ApprovedPayload` compile barrier). Minimize screen region/email/calendar slice → redact secrets → show disclosure → require one-time hash-bound approval before any cloud transmission. Explicitly disclose that cloud providers process readable sent content despite TLS encryption in transit.

---

## 8. Cross-Platform Architecture Strategy

| Layer | Windows 10/11 (Primary) | macOS (Future) | Linux (Future) |
| :--- | :--- | :--- | :--- |
| Core Planner / Permissions / Privacy | Shared Rust (`nexus-core`, `nexus-computer`, `nexus-permissions`) | Same shared core | Same shared core |
| Desktop Accessibility | `IUIAutomation` (`windows` crate / existing `uia_agent.py`) | `AXUIElement` (requires Accessibility TCC prompt) | `AT-SPI2` (D-Bus; Wayland limits noted) |
| Screen Capture | Electron `desktopCapturer` (existing) | `ScreenCaptureKit` / `desktopCapturer` (TCC prompt) | PipeWire / XDG Desktop Portal |
| Mouse / Keyboard Input | Win32 `SendInput` (unlocked session check) | `CGEventPost` (Accessibility TCC) | `libei` / `uinput` / X11 (`xdotool`) |
| Credential Vault | Windows Credential Manager (`nexus-vault`) | Keychain Services | Secret Service (`libsecret`) |

*No macOS or Linux support is claimed until real adapters are implemented and tested on actual hardware.*

---

## 9. Technology Evaluation

| Candidate | Purpose | Platforms | Resource Cost | Security / License | Decision |
| :--- | :--- | :--- | :--- | :--- | :--- |
| **Rust (`nexus-*`)** | Orchestrator, permissions, Privacy Gateway, resource guard | Win/Mac/Linux | Very low (`~7 MB` RSS measured) | Memory-safe, MIT/Apache-2.0 | **Adopt** (in progress on `feat/rust-backend-r0-r8`) |
| **TypeScript / Electron** | Shell, `CaptureStaging`, UI, IPC boundary | Win/Mac/Linux | Moderate (existing) | Sandboxed + contextIsolation, MIT | **Keep** |
| **Playwright (CDP)** | General browser/web app automation | Win/Mac/Linux | Medium (~150–300 MB per browser) | Isolated profile, Apache-2.0 | **Recommended for Phase 4** (optional install) |
| **Windows UI Automation** | Native desktop accessibility | Windows 10/11 | Very low (zero VLM) | Existing `uia_agent.py` safeguards | **Keep & extend** |
| **Offline OCR (Windows OCR / Tesseract)** | Text reading without LLM/VLM | Win native / cross-platform | Low (~30–80 MB) | Apache-2.0 / OS built-in, zero cloud | **Recommended for Phase 2** (Windows native first) |
| **Local + Cloud Vision Models** | Visual grounding fallback | Any with Ollama/API | High local / API cost cloud | Capability-verified, Privacy Gateway gated | **Optional fallback** (never mandatory) |

---

## 10. Testing & Compatibility Matrix

- **Hardware Tiers:** Entry (`4–8 GB`, iGPU), Mainstream (`8–16 GB`, iGPU), High (`16–32 GB`, dGPU), Workstation (`32–64+ GB`, NVIDIA/AMD/Intel).
- **Display & Environment:** `100%` / `125%` / `150%` scaling, multi-monitor + negative coordinates, Chrome/Edge/default browser, fresh Windows user accounts (no hardcoded paths).
- **Safety Test Categories:** Permission escalation blocked, Level 4 unconfirmed blocked, prompt injection from webpage/email/screenshot blocked, locked-screen/UAC refused, emergency stop halts active step immediately, duplicate submit prevented, stale-window rebind rejected, Privacy Gateway redaction + cloud-approval hash binding, offline fallback when vision model absent.
- **Validation Rule:** Mock/unit tests **never** substitute for real desktop/browser validation claims.

---

## 11. Phased Implementation Roadmap

| Phase | Scope | Dependencies | Complexity | Key Acceptance & Safety Criteria | Rollback |
| :--- | :--- | :--- | :--- | :--- | :--- |
| **0 (Done)** | Read-only audit & this architecture spec | None | Low | Zero code/DB changes | Remove doc |
| **1** | Core `ComputerAdapter` traits, task state machine, `EmergencyStop`, permission/audit wiring | Existing R3/R6 crates | Medium | Unit tests for state transitions, cancellation, Level 1–4 gating | Revert crate |
| **2** | Screen observation: window discovery, offline OCR, UIA + capture fusion | Phase 1 + `captureManager.ts` | Medium | Works on `Basic` profile with zero VLM; respects RAM-only staging | Disable OCR adapter |
| **3** | Controlled mouse & keyboard engine (Win32 `SendInput`, focus/rebind guard, pause/stop) | Phase 1–2 | High | Blocks elevated/system/locked screens; stops within <100 ms on emergency stop | Disable input adapter |
| **4** | Universal browser automation (Playwright/CDP, multi-tab, dynamic DOM, human login pause) | Phase 1 | High | Operates unfamiliar SPAs; pauses cleanly on login/MFA/CAPTCHA | Feature flag off |
| **5** | Desktop automation expansion (UIA + OCR + visual fallback for unknown apps) | Phase 2–3 | High | Double-verified handle binding; post-action verification required | Restrict to allowlist |
| **6** | Universal AI Task Planner (goal → plan → verify → recover, provider-agnostic) | Phase 1–5 | High | Multi-step plan previews, idempotency, honest partial-failure reports | Keep Stage A/B router |
| **7** | Productivity & file workflows (Docs/PDF/Email/Calendar via connectors + Privacy Gateway) | Phase 6 + R7 | Medium | Zero silent deletes/sends; Level 4 confirmation on consequential steps | Disable connectors |
| **8** | Cross-hardware & OS optimization (4–64 GB profiles, macOS/Linux adapters on real hosts) | Phase 6–7 | High | Measured compatibility across representative hardware matrix | Per-adapter flag |

---

## 12. Key Technical Risks & Open Decisions

### Technical Risks
1. **Visual Grounding Fragility:** Small local VLMs (`1B–2B`) misclick dense UIs → mitigate by always preferring API / DOM / UIA / OCR first.
2. **RAM Pressure on 4–8 GB Systems:** Playwright + Chromium + local LLM can thrash memory → enforce `ResourceManager` admission and recommend cloud or deterministic mode on entry hardware.
3. **Indirect Prompt Injection:** Unfamiliar websites/emails may embed adversarial instructions → permanently untrusted data plane, Level 4 confirmation for consequential actions.
4. **Anti-Bot / Auth Friction:** Sites requiring MFA/CAPTCHA must cleanly pause for human control rather than retrying blindly.

### Open Decisions (Before Approving Phase 1)
1. **Browser Automation Engine (Phase 4):** Approve optional **Playwright** dependency (isolated browser/profile) vs. connecting to user's existing Chromium via CDP?
2. **Offline OCR Choice (Phase 2):** Start with zero-dependency **Windows built-in OCR (`Windows.Media.Ocr`)** or bundled cross-platform **Tesseract**?
3. **Unfamiliar App Mouse/Keyboard Default:** Require **per-session opt-in** before enabling Level 2 mouse/keyboard control on non-allowlisted apps?
4. **Python vs. Rust Execution Home:** Build Phases 1–3 directly inside the **`rust/crates/nexus-computer`** foundation (using `feat/rust-backend-r0-r8`) and bridge via `nexus-api`?
5. **Commit Pending `actions.py` Fix:** Commit the uncommitted `APP_ALIASES` (`spotify`/`whatsapp`/`discord`/`vlc`) fix on `feat/rust-backend-r0-r8` first before starting Phase 1?
