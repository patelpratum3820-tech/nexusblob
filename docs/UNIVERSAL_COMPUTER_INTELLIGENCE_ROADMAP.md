# NEXUSBlob — Universal Computer Intelligence Implementation Roadmap

> **Prerequisite:** Baseline `main` at `ffcaa2a` (67/67 Rust tests, 5/5 frontend, 5/5 desktop).  
> **Hardware Constraint:** Intel i3-1215U · 16 GB RAM · Intel UHD integrated graphics · Windows 11.  
> **Rule:** Every phase is small, independently testable, keeps existing security invariants intact, and requires benchmark evidence before changing models.

---

## Phase Overview

| Phase | Name | Complexity | Depends On | Primary Goal |
|---|---|---|---|---|
| **U1** | Compact Observation Snapshots (CDP AX + UIA) | Medium | `ffcaa2a` | Replace blind clicking with compact, token-efficient element trees |
| **U2** | Universal Skill Engine & App Profiles | Medium | U1 | Decouple general skills from hardcoded app keyword branches |
| **U3** | Media/Web Disambiguation & Verification | Small–Medium | U1, U2 | Distinguish songs vs playlists vs ads; verify real state changes |
| **U4** | Local Evaluation & Benchmark Harness | Small | U2, U3 | Measure success rate, latency, LLM calls, and RAM/CPU |
| **U5** | Opt-In Screen OCR/Vision Diagnosis Toggle | Small | U1, U4 | Read actual screen text on failure without hoarding screenshots |
| **U6** | Redacted Trace Export & Optional QLoRA/DPO | Medium (external GPU) | U4 | Improve 3B–4B JSON planning only if benchmarks justify training |

---

## Phase U1 — Compact Observation Snapshots (`a11y_tree`)

- **Reuses:** `cdp_client.rs`, `target_detector.rs`, `ocr_win.rs`.
- **Changes:**
  1. Add compact CDP accessibility snapshot (`Accessibility.getFullAXTree` trimmed to interactive roles: `button`, `link`, `textbox`, `searchbox`, `combobox`, `tab`, `listitem`, capped at 60 items).
  2. Extend `target_detector.rs` to return a structured **top-N interactive element list** (`[id, role, name, bounds, enabled]`) instead of only a single coordinate.
  3. Add strict prompt-injection boundary tagging (`untrusted_ui_data: true`) on every snapshot.
- **Acceptance Criteria:**
  - Snapshot stays `< 800 tokens` for a typical YouTube/Gmail/Settings view.
  - Zero raw HTML dumped to the LLM.
  - Unit tests cover truncation, empty/offline CDP, and role filtering.
- **Metrics:** Snapshot latency (`ms`), element count, approximate token size.

---

## Phase U2 — Universal Skill Engine & Declarative App Profiles

- **Reuses:** `adaptive_planner.rs`, `experience_store.rs`, `app_discovery.rs`, `safety_gateway.rs`.
- **Changes:**
  1. Define declarative `AppProfile` structs (preferred channel: `cdp`/`uia`/`ocr`, common search shortcut, noise/ad labels to ignore).
  2. Add 5 core abstract skills: `launch_and_verify`, `focus_input`, `search_and_select`, `manage_tab`, `type_and_verify`.
  3. Tag `task_experiences` with `skill_name` so FTS5 retrieves transferable skill strategies across apps (e.g., Spotify → YouTube).
  4. Extend `app_discovery.rs` to include cached read-only UWP app discovery (`Calculator`, `Notepad`, `Settings`, Store apps).
- **Acceptance Criteria:**
  - Same `search_and_select` skill executes on **two different apps** (e.g., Spotify & YouTube) using their own observation snapshots without shared coordinates.
  - Disallowed apps/shells remain strictly blocked.
  - All existing `safety_gateway` & approval-challenge tests still pass.
- **Metrics:** Number of hardcoded keyword branches reduced; cross-app reuse count.

---

## Phase U3 — Disambiguation & Stronger Post-Action Verification

- **Reuses:** `verifier.rs`, `cdp_client.rs`, `action_state.rs`.
- **Changes:**
  1. Rank candidate results in `search_and_select` by matching exact title/type while down-ranking noise labels (`"Ad"`, `"Sponsored"`, `"Mix"`, `"Playlist"` when user asked for a single song/video).
  2. Add programmatic post-action verifiers:
     - **Browser navigation:** verify active tab URL changed / matches target.
     - **Text entry:** verify UIA document text contains snippet (when exposed).
     - **Tab close/switch:** verify target tab ID is gone or active.
- **Acceptance Criteria:**
  - Deterministic unit tests verify `"Ad"` and `"Playlist"` candidates are skipped when selecting a matching track/video.
  - Failed verification never promotes a learning rule or increments workflow confidence.
- **Metrics:** False-positive success rate (`0%` target on test fixtures), ad/wrong-item click rate.

---

## Phase U4 — Local Evaluation & Benchmark Harness

- **Reuses:** `scripts/benchmark_runtimes.ps1`, `inference_runtime.rs`.
- **Changes:**
  1. Create a lightweight local evaluation script with ~15–20 repeatable tasks covering Chrome, Notepad, Calculator, File Explorer, Settings, and Spotify/YouTube (dry-run + live modes).
  2. Persist benchmark metrics (model, runtime, task pass/fail, latency, LLM calls, peak RAM/CPU) without touching production user data.
- **Acceptance Criteria:**
  - Single command runs the full eval and outputs a markdown comparison table.
  - Enables honest Ollama vs `llama.cpp` and `gemma3:1b` vs `qwen3-4b` comparisons on the exact same task set.
- **Metrics:** Task success rate %, avg LLM calls/task, median latency (`ms`), peak RAM (`MB`).

---

## Phase U5 — Opt-In On-Failure Screen OCR / Vision Diagnosis

- **Reuses:** `ocr_win.rs`, `inspect_screen_on_failure()` in `lib.rs`, `ModelRolesCard.tsx`.
- **Changes:**
  1. Add a **Settings toggle** (`Auto-inspect screen on failure`: `Window only` / `Window + OCR` / `Window + Vision`).
  2. Skip protected windows, save **one temp image only during analysis**, and delete it immediately after extracting a short text diagnosis.
  3. Display the diagnosis inside `ExperienceLearningPanel` on failed/unhandled tasks.
- **Acceptance Criteria:**
  - Zero lingering screenshot files on disk after diagnosis completes or errors.
  - Protected windows never captured.
  - Disabled/window-only mode adds negligible RAM/CPU overhead.
- **Metrics:** Diagnosis time (`ms`), temp file cleanup verification (`0` files remaining).

---

## Phase U6 — Redacted Trace Export & Optional QLoRA/DPO (Conditional)

- **Gate:** Start **only** if Phase U4 shows the local 3B–4B model failing JSON planning or element selection despite compact `a11y_tree` snapshots and RAG.
- **Changes:**
  1. Add an opt-in export of redacted verified traces (`task_experiences` + `task_steps`) and mistake→correction pairs (`user_feedback`) to JSONL.
  2. Combine a small slice of `Salesforce/xlam-function-calling-60k` (CC-BY-4.0, 1k–5k rows) with local traces on an **external GPU**.
  3. Re-run Phase U4 benchmark before replacing any local model.
- **Acceptance Criteria:**
  - Export scrubber confirms zero passwords, tokens, emails, or raw paths leak.
  - Fine-tuned model beats baseline on Phase U4 eval **within** 16 GB RAM budget.

---

## Recommended First Implementation Phase

**Start with Phase U1 (Compact Observation Snapshots)** — it has the highest immediate impact on a small 3B–4B model on Intel i3-1215U, requires **no training**, **no extra RAM-heavy models**, and unlocks **U2** (Universal Skill Engine) and **U3** (ad/playlist disambiguation).
