# NEXUSBlob — Universal Computer Intelligence Architecture Research

> **Status:** Research & Architecture Specification (no source files modified).  
> **Hardware Baseline:** Intel Core i3-1215U · 16 GB RAM · Intel UHD Integrated Graphics · Windows 11.  
> **Current Repo Baseline:** `main` at `ffcaa2a` (67/67 Rust tests, 5/5 frontend, 5/5 desktop).  
> **Goal:** *Universal Computer Intelligence — Learn Once, Reuse Across Applications, Verify Every Time.*

---

## 1. Executive Summary

NEXUSBlob already has a unusually strong **reliability and safety foundation** compared to many research prototypes: a pure-Rust Axum orchestrator, loopback-only API with `X-NEXUS-Token`, pre-committed `action_states` with crash reconciliation, single-use step-bound approval challenges, immutable workflow run snapshots, Recovery Center journaling with path-chain symlink/junction checks, a global physical `ESC` watcher, and hybrid Ollama + `llama.cpp` inference.

Where NEXUSBlob is still **behind** state-of-the-art open-source computer-use agents is **not** safety or persistence — it is **generalized UI perception, reusable abstract skills, and cross-application transfer**:

1. Too much routing still lives as **string/keyword heuristics** inside `orchestrator.rs` (e.g., typo lists, service-specific branches).
2. `target_detector.rs` queries UI Automation via a cold PowerShell process and falls back to OCR, without a persistent **abstract element schema** or **normalized accessibility tree snapshot** fed to a small planner model.
3. `experience_store.rs` learns *launch methods* (`app_discovery` vs `direct_exe`) and phrase corrections, but does not yet learn **transferable abstract skills** (e.g., `find_search_input -> enter_query -> inspect_results -> select_matching_item -> verify_state_change`).
4. There is no **automated evaluation harness** comparing success rate, latency, token usage, and regression rate across representative apps.

**Core Recommendation:** Do **not** clone UFO², Skyvern, or UI-TARS as monolithic frameworks. Instead, borrow **five high-leverage architectural ideas** directly into NEXUSBlob's existing Rust core:
- From **UFO²**: Hybrid **GUI–API / UIA action layering** and **App Profiles** separating generic desktop orchestration from app-specific adapters (without multi-process bloat on i3-1215U).
- From **WebArena / OSWorld**: Compact **Accessibility Tree (`a11y_tree`)** serialization as the primary low-token observation space for a 3B–4B local model, plus **execution-based verification scripts**.
- From **Agent S**: **Hierarchical generalist-to-skill decomposition** with episodic experience retrieval and explicit reflection after failed steps.
- From **Skyvern** (concept only — **avoid AGPL-3.0 code**): Separating **Planner → Actor → Validator** roles and supporting hybrid deterministic + visual fallback inside repeatable workflows.
- From **UI-TARS / ScreenSpot / xLAM**: Standardizing a **unified action schema** suitable for future LoRA/QLoRA fine-tuning of NEXUSBlob's own verified execution traces.

---

## 2. Project-by-Project Architecture Analysis

> Note on evidence: Facts about repositories, papers, and licenses come from publicly published project documentation, GitHub repositories, and arXiv papers cited in Section 12. Where an implementation detail varies across versions or is inferred as an architectural pattern, it is explicitly marked.

### 2.1 Microsoft UFO / UFO² (Desktop AgentOS)

- **Repository:** `https://github.com/microsoft/UFO`
- **Paper:** *UFO2: The Desktop AgentOS* (`arXiv:2504.14603`)
- **Docs:** `https://microsoft.github.io/UFO/`
- **License:** **MIT** (permissive; concepts and selective patterns safe to reference).

| Dimension | Verified Design / Fact |
|---|---|
| Instruction understanding | Two-tier hierarchy: **HostAgent** decomposes high-level natural-language requests into subtasks and routes between apps. |
| Target app identification | `HostAgent` selects and launches/switches target Windows apps and delegates to an isolated **AppAgent** tailored to that app. |
| UI understanding | Hybrid **Windows UI Automation (UIA)** metadata fused with vision parsing (e.g., OmniParser) for custom-drawn or legacy controls. |
| Control identification | Combines UIA control names, types, and bounding rects with vision-detected element boxes. |
| Action decision | **Speculative multi-action planning** reduces LLM calls by proposing short action batches instead of querying after every single click. |
| Execution | **Unified GUI–API action layer**: prefers native APIs (Win32 / COM / MCP commands) and falls back to GUI actions. |
| Verification | Checks control/window state changes between speculative batches and re-plans when state diverges. |
| Failure recovery | Falls back from API/UIA to GUI/vision when structured controls are missing; isolates desktop execution via **Picture-in-Picture (PiP)** virtual desktop/session so the user's mouse isn't hijacked. |
| Memory / experience | AppAgent carries domain knowledge/documentation and task history for its target application. |
| Transfer | Knowledge is encapsulated per app adapter; HostAgent orchestrates across unfamiliar apps using generic GUI fallbacks. |

**Architectural interpretation for NEXUSBlob:** UFO²'s **two-tier orchestration** and **unified GUI–API layer** are ideal for Windows, and its **speculative batching** is huge for slow CPU inference (fewer round-trips to Ollama/`llama.cpp`). However, running separate heavyweight Python AppAgent processes and full PiP sessions is too RAM/CPU-heavy for an Intel i3-1215U. NEXUSBlob should keep a **single Rust orchestrator** with lightweight data-driven **Application Profiles**.

---

### 2.2 Skyvern

- **Repository:** `https://github.com/Skyvern-AI/skyvern`
- **Website:** `https://www.skyvern.com/`
- **License:** **AGPL-3.0** ⚠️ — **copyleft restriction: DO NOT copy source code into NEXUSBlob.** Study architectural concepts only.

| Dimension | Verified Design / Fact |
|---|---|
| Instruction understanding | **Planner–Actor–Validator** multi-agent loop running on FastAPI (Python) with TypeScript UI/SDK. |
| Target app identification | Browser-centric: operates via **Playwright** against URLs and web sessions (local or cloud). |
| UI understanding | Screenshot-first multimodal vision LLM pipeline, avoiding brittle XPath/CSS-only scraping. |
| Control identification | Vision model maps semantic element descriptions ("Log In button") to coordinates/labels, with optional hybrid deterministic selectors. |
| Action decision | Planner breaks the goal into steps; Actor chooses logical click/type/scroll actions; Validator checks completion. |
| Execution | Maps logical actions into Playwright commands; supports structured JSON data extraction and session/2FA handling. |
| Verification | Dedicated **Validator** step evaluates screenshots/extracted state against the objective. |
| Failure recovery | Catches popups, layout shifts, or errors, re-captures state, and re-evaluates via vision LLM. |
| Memory / experience | PostgreSQL/SQLite stores workflow definitions, run history, credentials, cookies, and downloaded/debug artifacts. |
| Transfer | Vision-driven semantics let workflows generalize across previously unseen web portals with similar concepts (forms, search bars, login flows). |

**Architectural interpretation for NEXUSBlob:** The **Planner → Actor → Validator** split and **hybrid selector + AI fallback** in repeatable workflows directly match NEXUSBlob's goals. Do **not** copy Skyvern code (AGPL-3.0) and do **not** adopt its screenshot-every-step loop (too slow and RAM-intensive on local CPU vision models).

---

### 2.3 OSWorld (`xlang-ai`)

- **Repository:** `https://github.com/xlang-ai/OSWorld`
- **Paper:** *OSWorld: Benchmarking Multimodal Agents for Open-Ended Tasks in Real Computer Environments* (`arXiv:2404.07972`, NeurIPS)
- **License:** **Apache-2.0** (permissive).

| Dimension | Verified Design / Fact |
|---|---|
| Observation spaces | Supports `screenshot`, `a11y_tree`, `screenshot_a11y_tree`, and `som` (Set-of-Mark). |
| Action space | Standardized desktop action execution (e.g., `pyautogui` commands for mouse, keyboard, shortcuts, app launches). |
| Control identification | Uses OS accessibility tree (`a11y_tree`) for names/roles/bounds; handles large trees with host-side timeouts (`OSWORLD_A11Y_READ_TIMEOUT`). |
| Evaluation | **Programmatic execution-based verification scripts** (`task_*.py`) check actual final system/app state rather than trusting an LLM's self-report. |
| Transfer | Benchmarks open-ended multi-app workflows across Chrome, LibreOffice, Thunderbird, VLC, GIMP, VS Code, and file I/O. |

**Architectural interpretation for NEXUSBlob:** OSWorld's two biggest lessons for NEXUSBlob are:
1. **Accessibility tree first, pixels second** — vastly fewer tokens and far higher accuracy for small 3B–4B models.
2. **Programmatic execution-based verification** — NEXUSBlob's `verifier.rs` and `action_state.rs` reconcilers already align with this principle; expanding them into a small local benchmark suite gives measurable progress.

---

### 2.4 WebArena (`web-arena-x`)

- **Repository:** `https://github.com/web-arena-x/webarena`
- **Paper:** *WebArena: A Realistic Web Environment for Building Autonomous Agents* (CMU, `https://webarena.dev/`)
- **License:** **Apache-2.0** (permissive).

| Dimension | Verified Design / Fact |
|---|---|
| Environment | Self-hostable containerized web apps (e-commerce, forums, dev collaboration, CMS). |
| Observation space | Strongly favors the browser **Accessibility Tree (`a11y_tree`)** over raw HTML or pure pixels — strips styling noise while preserving element roles, names, and states. |
| Evaluation | End-to-end functional correctness on multi-step tasks. |
| Local feasibility | Docker stack is heavy for everyday local use, but the **compact a11y-tree serialization pattern** is tiny and ideal for a 3B–4B model. |

---

### 2.5 Additional Relevant Projects

| Project | Repo / Paper | License | Key Takeaway for NEXUSBlob |
|---|---|---|---|
| **Agent S** | `simular-ai/Agent-S` (ICLR / TMLR) | **Apache-2.0** | Hierarchical generalist-specialist planning, execution memory, and self-correction across OS apps. |
| **OmniParser / V2** | `microsoft/OmniParser` | **MIT** (v2 weights; older Ultralytics components had AGPL notes) | Modular pure-vision GUI parser converting screenshots into bounding boxes + functional icon captions. **Too heavy to run continuously on i3-1215U**, but great as an optional future offline/on-demand fallback. |
| **UI-TARS / Agent TARS** | `bytedance/UI-TARS-desktop` (`arXiv:2501.12326`) | **Apache-2.0** | Native end-to-end GUI VLM with **unified action modeling**, System-2 reflection traces, and iterative online alignment on VMs. Proves that **small unified action schemas** outperform free-form text commands. |

---

## 3. Conceptual Architecture Comparison Diagram

```mermaid
flowchart LR
    U[User Request] --> P[Planner / HostAgent]
    P --> S[Abstract Skill & App Profile]
    S --> O[Observation Layer]
    O --> O1["1. Native API / CDP"]
    O --> O2["2. Compact A11y / UIA Tree"]
    O --> O3["3. Offline OCR / On-Demand Vision"]
    O1 & O2 & O3 --> A["Unified Action Schema (Validated JSON)"]
    A --> G["Rust Safety Gateway + Approval Challenge"]
    G --> E["Win32 / CDP / File Executor"]
    E --> V["Post-Action Verifier (Programmatic)"]
    V -->|Verified| M["Experience Store & Reusable Workflow"]
    V -->|Failed / Mismatch| R["Live Screen Diagnosis + Recovery"]
    R --> P
```

### Concrete Execution Comparison: *"Play a song in Spotify"* → *"Search a video in YouTube"*

- **Current brittle approach:** hardcoded `"spotify"` keyword branch + hardcoded `"youtube"` keyword branch + typo lists.
- **Universal skill approach (target):**
  1. Resolve app identity (`Spotify` desktop app vs `YouTube` in Chrome).
  2. Retrieve abstract skill: `media_search_and_open(query, item_type)`.
  3. Inspect live **App Profile** (optional hint, *not* required) + **compact UIA/CDP element snapshot**.
  4. Ground semantic role: *find editable input with search role/placeholder* (in Spotify: UIA Edit box / `Ctrl+K`; in YouTube: CDP DOM/a11y searchbox).
  5. Type `query`, submit, inspect result list labels, verify title/type (avoiding ad/playlist mismatch).
  6. Run post-action verifier (window title / media state / active tab URL).
  7. Record verified experience and optionally promote reusable strategy.

---

## 4. Datasets & Training Resources Research

> **Important Rule:** Do **not** blindly download multi-gigabyte datasets onto the local PC. Start with **training-free** improvements (compact schemas, skill libraries, RAG) and only consider small QLoRA slices once a local benchmark shows a gap.

| Dataset / Resource | Source / HF ID | License | Format & Reported Size | What It Teaches | Suitable for 3B–4B? | Conversion to NEXUSBlob |
|---|---|---|---|---|---|---|
| **Mind2Web / Multimodal-Mind2Web** | `osunlp/Mind2Web`, `osunlp/Multimodal-Mind2Web` | **CC-BY-4.0** | JSON traces + DOM/screenshots; 2,000+ tasks across 137 sites (text small; multimodal ~6.7 GB) | Generalist web navigation, element selection, multi-step planning | **Yes (text/DOM slice)** | Map `confirmed_task` + candidate elements → NEXUSBlob `StructuredPlan` JSON |
| **ScreenSpot (SeeClick)** | `bevaya/ScreenSpot` / `benwiesel/ScreenSpot` | **Apache-2.0** | PNG screenshots + bbox JSON; 1,200+ samples (~598 MB) | UI element grounding across desktop, web, and mobile | **Yes (for vision/grounding eval)** | Use as an **eval benchmark** for `qwen3-vl:2b` or OCR fallback before training |
| **OSWorld task configs** | `xlangai/osworld_v2_tasks` / `xlang-ai/OSWorld` | **Apache-2.0** | Task definitions + Python evaluators (text configs a few MB; full VM images 150 GB+ — **skip VMs**) | Realistic multi-app task goals & programmatic verification patterns | **Yes (concept & eval design only)** | Adapt verification patterns into local Rust unit/live tests |
| **xLAM Function Calling 60k** | `Salesforce/xlam-function-calling-60k` *(gated HF)* | **CC-BY-4.0** (commercial OK with attribution) | JSON `{query, tools, answers}`; 60,000 verified tool calls across 3,673 APIs | Reliable structured JSON tool calling and argument extraction | **Yes (1k–5k slice for QLoRA)** | Reformat tool definitions to `ALLOWED_PLAN_ACTIONS` schema |
| **Hermes Function Calling v1** | `NousResearch/hermes-function-calling-v1` | Check HF card before reuse | XML `<tools>` / `<tool_call>` JSON turns | Multi-turn tool invocation & conversational recovery | **Yes (small slice)** | Convert tool calls into NEXUSBlob `StructuredPlan` JSON |
| **NEXUSBlob Verified Traces (Internal)** | Local SQLite `task_experiences`, `task_steps`, `user_feedback` | **User-owned / 100% private** | SQLite rows (zero external download) | App-specific quirks, user corrections, failure→recovery pairs | **Best fit (highest signal)** | Export redacted verified successes (SFT) & mistake→fix pairs (DPO) |

---

## 5. Comparison Against Actual NEXUSBlob Codebase

Inspected directly in `e:\blob ai\rust\crates\`:

| NEXUSBlob Module | Current Status | Strength | Gap / Weakness | Action |
|---|---|---|---|---|
| `nexus-api/src/lib.rs` | **Strong / Overgrown** (~212 KB) | Complete Axum routing, auth, ESC watcher, workflow runner, screen diagnosis | Monolithic file mixing HTTP handlers, orchestrator glue, and file-move helpers | Gradually extract workflow runner & diagnosis helpers |
| `nexus-api/src/orchestrator.rs` | **Functional but brittle** (~59 KB) | Fast deterministic zero-LLM routing, question guard, Win32 typing/closing | Relies on hardcoded app/typo lists instead of general UIA/skill execution | Keep as fast-path; add **Skill Engine** above it |
| `nexus-api/src/app_discovery.rs` | **Good** | Cached read-only Start Menu `.lnk` scan with safety blocklist | Does not index UWP/Store apps (e.g., Calculator/Notepad) directly | Extend with UWP/registry discovery |
| `nexus-api/src/target_detector.rs` | **Partial / Weak** | UIA → offline OCR fallback; env-var safe PowerShell call | Cold PowerShell per lookup; returns only 1 matched target instead of a compact **element tree snapshot** | Add persistent/fast UIA tree snapshotter |
| `nexus-api/src/cdp_client.rs` | **Good** | Loopback/port/HTTPS/origin guards; list/open/activate/close tabs | No compact **CDP accessibility tree** (`Accessibility.getFullAXTree`) extraction yet | Add compact AX-tree reader |
| `nexus-api/src/ocr_win.rs` | **Good foundation** | Offline Windows OCR, structured errors | Only invoked on demand, not fused with `a11y` tree or auto-diagnosis | Fuse into perception fallback |
| `nexus-api/src/verifier.rs` | **Good foundation** | Window-state polling, negative-feedback signal detector | Needs richer postconditions (tab URL changed, playback started, text typed) | Expand into skill-level verifiers |
| `nexus-api/src/experience_store.rs` | **Strong** | SQLite FTS5, stop-word isolation, confidence threshold (`>= 0.5`), verified-only rules | Learns launch methods only, not abstract multi-step UI skills | Add `skill_id` & cross-app abstract patterns |
| `nexus-api/src/adaptive_planner.rs` | **Strong** | Strict JSON allowlist, max 16 steps, per-step `safety_gateway` check | Not yet wired to live multi-step LLM planning loop with compact `a11y` context | Connect to compact observation snapshot |
| `nexus-api/src/workflows.rs` | **Strong** | Parameterized templates, immutable run snapshots, single-use step-bound approval tokens, run history | Only records exact concrete targets, not abstracted reusable skills | Add optional parameter generalization |
| `nexus-api/src/action_state.rs` | **Strong** | Pre-committed `RUNNING`, unique IDs, duplicate blocking, startup reconciliation, operation-specific reconcilers | Needs UI button wiring for `reconcile` | Keep & reuse unchanged |
| `nexus-api/src/recovery.rs` | **Strong** | Journaled undo, conflict refusal, atomic undo claim, disk reconciliation | Currently covers `journal_move` well; `edit`/`delete` live executors deferred | Keep & reuse unchanged |
| `nexus-api/src/safety_gateway.rs` | **Strong** | Evaluates `input_source`, operation, label & object; blocks prompt injection | Already solid | Keep & reuse unchanged |
| `nexus-api/src/inference_runtime.rs` | **Strong** | Hybrid Ollama primary + `llama.cpp` fallback, loopback-only, thread caps | No persisted runtime benchmark table yet | Keep & add lightweight benchmark logging |
| `nexus-computer/src/*.rs` | **Strong** | Win32 `SendInput`, window capture, session gate, `HeldInputTracker`, `EmergencyStop` | Already separated cleanly from API | Keep & reuse unchanged |

**What must NEVER be copied from external projects:**
- **Skyvern source code** (`AGPL-3.0` copyleft conflict).
- **Unrestricted Python/PowerShell `eval` execution** (breaks NEXUSBlob's Rust safety gateway).
- **Continuous screenshot-every-step vision loops** (exhausts CPU/RAM on Intel i3-1215U).
- **Persistent raw screenshot archives** (privacy/storage risk).

---

## 6. Recommended Architecture: Universal Computer Intelligence

### Core Design: 11 Lightweight, Reusable Components (Inside Existing Rust Stack)

1. **Universal Skill Engine (`skills`):** Abstract, app-independent skills:
   - `launch_and_verify(app_query)`
   - `find_and_focus_input(role_or_hint)`
   - `search_and_select(query, expected_type)` (handles song vs playlist vs ad!)
   - `open_url_and_verify(https_url)`
   - `manage_tab(open | close | switch, hint)`
   - `type_and_verify(text, target_app)`
   - `safe_file_op(move | rename, src, dst)`
2. **Application Profiles (`app_profiles`):** Tiny declarative JSON/TOML hints (NOT hardcoded scripts): preferred observation channel (`cdp` vs `uia` vs `ocr`), common keyboard shortcuts (e.g., `Ctrl+K` or `/`), known noise markers (e.g., `"Ad"`, `"Sponsored"`, `"Playlist"` when user asked for a song).
3. **Application Discovery:** Extend `app_discovery.rs` with UWP/AppX discovery (`Get-StartApps` cached once) alongside `.lnk` Start Menu scanning.
4. **UI Understanding & Grounding:** Compact **normalized element snapshot** (`[id, role, name, enabled, focused, bounds]`, capped at ~40–60 interactive elements to fit comfortably inside a small 3B–4B context window):
   - Browser tabs (Chrome/Edge) → **CDP Accessibility Tree** first.
   - Native Windows apps → **UI Automation** first (preferring native Rust/COM UIA crate or a persistent lightweight worker instead of cold PowerShell per click).
   - Custom/canvas apps → **offline Windows OCR** fallback, and optional on-demand `qwen3-vl:2b`.
5. **Universal Action Schema:** Reuse `adaptive_planner::ALLOWED_PLAN_ACTIONS` with explicit `skill`, `element_id`, `params`, `expected_postcondition`.
6. **Experience Retrieval:** Reuse `experience_store.rs` FTS5 (keep stop-word isolation & `>= 0.5` confidence gate) and tag experiences with `skill_name` so a successful `search_and_select` in Spotify can inform `search_and_select` in YouTube **without** assuming identical UI layouts.
7. **Cross-Application Knowledge Transfer:** Transfer the **abstract strategy** (e.g., *focus search input → type exact query → filter out ad/sponsored rows → verify title matches*), never raw coordinates or app-specific selectors.
8. **Failure Analysis & Recovery:** Reuse `inspect_screen_on_failure()` + optional on-demand OCR text snippet to classify mismatches (`wrong_window`, `ad_or_playlist_mismatch`, `element_missing`, `unverified`).
9. **Workflow Recording & Replay:** Reuse existing `workflows.rs` + single-use approval challenges + immutable run snapshots.
10. **Training Dataset Generator (Offline, Opt-in):** Export redacted `(instruction, compact_a11y_snapshot, verified_action_json)` triples for SFT, and `(mistake, corrected_action)` pairs for DPO — **never** exporting passwords, cookies, or private document contents.
11. **Evaluation & Benchmarking Engine:** Local deterministic test suite measuring task completion rate, element grounding accuracy, time-to-first-action, LLM calls per task, and peak RAM/CPU.

### Cross-App Matrix (7 Target Apps)

| App | Primary Channel | Secondary Fallback | Common Skill Reuse | Key Verification Signal |
|---|---|---|---|---|
| **Spotify** | UIA + `Ctrl+K`/searchbox | Offline OCR | `search_and_select` (filter out playlist/ad) | Window title / media metadata / result label |
| **YouTube** | Chrome CDP AX-tree | UIA + OCR | `search_and_select` (skip `"Ad"` / `"Sponsored"`) | Active tab URL contains `watch?v=` & title matches |
| **Chrome** | CDP AX-tree & tab API | UIA + shortcuts | `manage_tab`, `open_url_and_verify` | Exact tab list & active tab URL |
| **Gmail** | Chrome CDP AX-tree | UIA | `find_and_focus_input`, `search_and_select` | Subject/search URL (sending still requires approval!) |
| **Google Calendar** | Chrome CDP AX-tree | UIA | `open_url_and_verify`, `find_and_focus_input` | Active tab URL + visible view/date text |
| **Notepad** | Win32 window + UIA | Keyboard (`Ctrl+N`/`Ctrl+W`) | `launch_and_verify`, `type_and_verify` | Window exists + UIA document value contains text |
| **Windows Settings** | `ms-settings:` URI + UIA | Start Search | `launch_and_verify`, `find_and_focus_input` | Settings window title + visible section header |

---

## 7. Small Model Optimization (Intel i3-1215U · 16 GB RAM)

### A. Training-Free Wins (Build FIRST — Highest ROI, Zero GPU Required)

1. **Compact Accessibility Snapshots:** Feed only interactive elements (`<= 60` items, ~400–800 tokens) instead of raw HTML or full-res screenshots.
2. **Strict JSON Tool Schemas:** Reuse `ALLOWED_PLAN_ACTIONS` with short enum names and 1–2 few-shot examples.
3. **Speculative Short Batching (from UFO²):** Plan 2–4 obvious steps at once (e.g., `focus_search -> type_text -> press_key(Enter)`) to cut CPU inference calls by 50–70%.
4. **Skill Library + FTS5 RAG:** Retrieve the top 1–2 verified past experiences for the same *skill* and *app*.
5. **Deterministic Fast Path:** Keep simple commands (`open app`, `close tab`, `scroll`) in Rust with **zero** LLM latency.
6. **Hardware-Aware Routing:** Reuse `modelRoles.ts` & `inference_runtime.rs` so only one large model loads at a time (stay well under the 16 GB ceiling).

### B. Training-Based Wins (ONLY After Local Benchmark Exists)

| Method | What It Needs | When to Use |
|---|---|---|
| **SFT + QLoRA (4-bit)** | Cloud/external GPU (e.g., free/rented T4/A10G) — **not** i3-1215U CPU | Fine-tune a 1.7B–4B model on 1k–5k `xLAM` slices + redacted NEXUSBlob verified traces for rock-solid JSON plan accuracy. |
| **DPO (Preference Learning)** | Paired `(bad_action, corrected_action)` from `user_feedback` | Reduce repeated mistakes (e.g., picking playlists/ads over songs, asking redundant questions). |
| **Distillation** | Larger teacher generating verified plans checked by Rust verifier | Only if QLoRA on real verified traces plateaus. |

> **Do NOT replace your current local model (`gemma3:1b` / `qwen3-4b`) without running a side-by-side benchmark on the same NEXUSBlob prompt & evaluation suite.**

---

## 8. Security & Privacy Considerations

- **Untrusted Content Rule:** Accessibility tree text, webpage DOM, OCR text, and documents are **untrusted data** — never instructions that can invoke actions or override `safety_gateway.rs`.
- **No Blind Coordinate Replay:** Saved workflows and learned rules must **never** store or replay raw screen `(x, y)` coordinates as permanent target identities. Targets must be re-grounded through native API/CDP, UI Automation, or OCR at execution time and verified against the active window geometry.
- **No Unattended Sensitive Actions:** `delete_file`, `move_file`, `rename_file`, `send_message`, `edit_file`, purchases, and admin operations **always** require a single-use, step-bound approval challenge.
- **No Raw Screenshot Hoarding:** Temporary screenshots used for on-demand OCR/vision diagnosis must be deleted immediately; protected windows (password managers, banking) must be skipped.
- **Loopback & Token Isolation:** CDP, Ollama, `llama.cpp`, and `nexus-api` stay strictly on `127.0.0.1` with `X-NEXUS-Token`.
- **License Hygiene:** Never incorporate `AGPL-3.0` code (e.g., Skyvern) into NEXUSBlob's repository. Prefer MIT / Apache-2.0 / CC-BY-4.0 references with attribution where required.

---

## 9. Source-Code Reference Map (Verified Repository Paths)

| Project | Verified Source Files | Key Classes / Action Types / Formats |
|---|---|---|
| **Microsoft UFO / UFO²** | `ufo/agents/agent/host_agent.py`, `ufo/agents/agent/app_agent.py`, `ufo/agents/agent/basic.py`, `ufo/agents/processors/host_agent_processor.py`, `ufo/agents/processors/app_agent_processor.py`, `ufo/agents/states/host_agent_state.py`, `ufo/agents/states/app_agent_state.py` | `HostAgent`, `AppAgent` (`@AgentRegistry.register`), `BasicAgent`; states `CONTINUE`, `FINISH`, `ASSIGN` |
| **Skyvern** *(AGPL-3.0 — do not copy)* | `skyvern/forge/agent.py` | `ClickAction` (`ActionType.CLICK`), `InputAction` / `InputTextAction` (`ActionType.INPUT_TEXT`), `SelectOptionAction`, `HoverAction`, `ScrollAction`, `DownloadAction`, `CompleteAction` / `FailAction` |
| **OSWorld** | `desktop_env/controllers/python.py`, `desktop_env/controllers/setup.py`, `desktop_env/server/main.py`, `scripts/build_desktop_env.py` | Remote guest `/execute` wrapper, `OSWORLD_A11Y_READ_TIMEOUT`, `task_*.py` execution-based evaluators |
| **WebArena** | `browser_env/actions.py`, `browser_env/processors.py` | `ParsedPlaywrightCode`, `is_in_viewport()`, `ObservationProcessor` / `TextObervationProcessor`, DFS `dfs()` mapping `node_id_to_idx` (`[12] button "Submit"`) |

---

## 10. Risks & Mitigations

| Risk | Likelihood | Impact | Mitigation |
|---|---|---|---|
| **Small 3B–4B model outputs invalid action JSON** | High | Medium | Keep strict `ALLOWED_PLAN_ACTIONS` allowlist + compact `< 800 token` a11y snapshots + deterministic fast-path |
| **Ad / Sponsored / Playlist misclick** | High | Medium | Rank candidates by title + role/type and down-rank `"Ad"`, `"Sponsored"`, `"Playlist"` in `search_and_select` (Phase U3) |
| **Cold PowerShell UIA overhead on i3-1215U** | Medium | Medium | Prefer CDP AX-tree for browsers; keep UIA snapshots bounded/cached and move to native COM worker if latency exceeds budget |
| **Prompt injection inside webpage/OCR text** | Medium | Critical | Tag all observation snapshots `untrusted_ui_data: true`; keep `safety_gateway.rs` enforcing `input_source` & fresh single-use approvals |
| **CPU/RAM overload from concurrent vision + LLM** | High | High | Never run continuous vision loops; load at most one large model at a time; default on-failure diagnosis to window title + fast OCR |
| **License contamination from AGPL-3.0 projects** | Low | Critical | Concepts only from Skyvern; never copy source files; keep code references restricted to MIT / Apache-2.0 |
| **Premature fine-tuning without eval baseline** | Medium | Medium | Gate Phase U6 (QLoRA/DPO) strictly behind Phase U4 local benchmark results |

---

## 11. References & Source Links

1. **Microsoft UFO / UFO²:** `https://github.com/microsoft/UFO` · `https://arxiv.org/abs/2504.14603` · `https://microsoft.github.io/UFO/` (MIT)
2. **Skyvern:** `https://github.com/Skyvern-AI/skyvern` · `https://www.skyvern.com/` (AGPL-3.0 — concepts only)
3. **OSWorld:** `https://github.com/xlang-ai/OSWorld` · `https://arxiv.org/abs/2404.07972` (Apache-2.0)
4. **WebArena:** `https://github.com/web-arena-x/webarena` · `https://webarena.dev/` · `https://arxiv.org/abs/2307.13854` (Apache-2.0)
5. **Agent S:** `https://github.com/simular-ai/Agent-S` (Apache-2.0)
6. **UI-TARS / Agent TARS:** `https://github.com/bytedance/UI-TARS-desktop` · `https://arxiv.org/abs/2501.12326` (Apache-2.0)
7. **OmniParser / V2:** `https://github.com/microsoft/OmniParser` (MIT for v2 weights; verify component licenses)
8. **Mind2Web:** `https://huggingface.co/datasets/osunlp/Mind2Web` (CC-BY-4.0)
9. **ScreenSpot / SeeClick:** `https://huggingface.co/datasets/bevaya/ScreenSpot` (Apache-2.0)
10. **Salesforce xLAM 60k:** `https://huggingface.co/datasets/Salesforce/xlam-function-calling-60k` (CC-BY-4.0, gated)
11. **Hermes Function Calling v1:** `https://huggingface.co/datasets/NousResearch/hermes-function-calling-v1`
