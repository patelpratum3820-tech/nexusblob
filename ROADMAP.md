# NexusBlob Feature Roadmap & Implementation Status

This document reflects the verified status of **NexusBlob v1.5.0** across the **Phase 0 → Phase 5** architecture.

---

## Status Classification Legend

- **IMPLEMENTED & VERIFIED**: Built, integrated, and passing automated tests / production builds.
- **IN PROGRESS**: Actively executing now.
- **EXPERIMENTAL / UNBENCHMARKED**: Candidate technology requiring future Python/wheel compatibility or local benchmarking before adoption.
- **PLANNED**: Specified for an upcoming milestone; no production implementation yet.
- **REJECTED / OUT OF SCOPE**: Excluded to protect consumer laptop responsiveness and safety.

---

## 1. Completed Core Platform (Verified Baseline)

| Feature | Status | Location |
| :--- | :--- | :--- |
| **Obsidian Desktop Shell + Grok Dynamic Island (`Alt+Space`, `Alt+Shift+V`)** | **IMPLEMENTED & VERIFIED** | `desktop/src/main.ts`, `frontend/src/components/companion/` |
| **FastAPI Loopback Server (`127.0.0.1:8765`) + `X-NEXUS-Token` Auth** | **IMPLEMENTED & VERIFIED** | `backend/app/main.py`, `backend/app/core/security.py` |
| **Hardware-Scaled Safety Floor (`CPU <= 80%`, `RAM Floor 2.0 GB .. 75% PC RAM`)** | **IMPLEMENTED & VERIFIED** | `backend/app/services/resource_mgr.py` |
| **Multi-Model Criteria Router (`Gemma 3:1B`, `Qwen Coder 1.5B`, Restricted `Phi-4-mini`, Auto/Manual Priority)** | **IMPLEMENTED & VERIFIED** | `backend/app/services/ai/` (`Ollama`, `llama-server`, `Mock`) |
| **SQLite WAL + `PRAGMA user_version = 10` Migrations + Backups** | **IMPLEMENTED & VERIFIED** | `backend/app/db/migrator.py`, `backend/app/db/migrations/` |
| **FTS5 + Hybrid Semantic Memory + Read-Only Project Intelligence** | **IMPLEMENTED & VERIFIED** | `backend/app/api/memory.py`, `projects.py`, `workspace_files.py` |
| **Self-Knowledge Router (`Stage A + Stage B JSON`) & Identity Prompt** | **IMPLEMENTED & VERIFIED** | `backend/app/services/self_knowledge.py` |
| **Push-to-Talk Offline Voice (`faster-whisper` WAV decoder + `pywin32` SAPI5 Barge-In)** | **IMPLEMENTED & VERIFIED** | `backend/app/services/voice/`, `usePushToTalk.ts` |
| **Safe Level 2 Actions + Level 3 File Organizer (24h Undo) + Scoped UIA** | **IMPLEMENTED & VERIFIED** | `backend/app/services/desktop_agent/`, `ActionLogView.tsx` |
| **Phase 5 GGUF Hardware Benchmark Suite + `NEXUS.exe` Release Gate** | **IMPLEMENTED & VERIFIED** | `benchmarks/run_phase5_regression.py`, `scripts/build_release.ps1` |
| **Auto-Start on Windows Boot / Uncapped Concurrency / AirLLM** | **REJECTED / OUT OF SCOPE** | Preserves boot/RAM headroom & interactive latency |

---

## 2. Consolidated Phase 0 → Phase 5 Roadmap

### Phase 0 — Engineering Foundation *(Complete)*
- [x] Pinned `backend/requirements.txt` matching verified runtime versions (`fastapi`, `uvicorn`, `httpx`, `pydantic`).
- [x] Restored `frontend/public/nexus-icon.svg` to eliminate the favicon 404.
- [x] Added automated frontend (`frontend/tests/ui-and-api.test.mjs`) and Electron desktop (`desktop/tests/lifecycle.test.mjs`) test suites.

### Phase 1 — Memory Intelligence (`Migration 0008` — *Complete*)
- [x] Semantic Memory + `nomic-embed-text` hybrid scoring alongside FTS5 keyword fallback.
- [x] Differentiated indexing policies and secret scrubbing via `scrubber.py` *before* persisting embeddings.
- [x] User-approved `"Save to Memory?"` chips + expanded read-only **Project Intelligence**.

### Phase 2 — Application Intelligence (`Migration 0009` — *Complete*)
- [x] Persistent custom `action_allowlist` table + Electron `.exe` native file picker.
- [x] Hybrid deterministic-first model router obeying Settings manual priority + CPU/RAM fallback notices & mute toggle.
- [x] **Transparent AI Decisions** metadata (selected model, reason, `tok/s`).

### Phase 3 — Voice Intelligence *(Complete)*
- [x] Explicit **Push-to-Talk (`Alt+Shift+V` / Mic)** lifecycle (zero passive background mic listening).
- [x] Installed & benchmarked local `faster-whisper` (`tiny` `1002 ms`, `base` `1756 ms` INT8 CPU) with stdlib WAV decoding + `pywin32` SAPI5 offline TTS.
- [x] Immediate barge-in speech cancellation synced to `GrokBlob` `listening`/`speaking` states + Chat Read Aloud.

### Phase 4 — Safe Desktop Agent & Transactional File Organizer (`Migration 0010` — *Complete*)
- [x] Separated Windows UI Automation (`IUIAutomation` via `win32gui`/`win32process`/`UIAutomationCore.dll`) — zero screenshot VLM overhead.
- [x] Double-verified `(HWND + PID + executable_path)` checks before execution; password redaction and `ui_tree` prompt-injection quarantine.
- [x] Transactional **File Organizer (`Preview -> Approve -> Verify -> Commit -> 24h Undo`)** scoped cleanly to allowlisted personal folders.

### Phase 5 — Performance & Distribution *(Complete / Experimental Tier Tracked)*
- [x] Live embedded GGUF benchmark suite (`qwen2.5:0.5b` `50.90 tok/s`, `gemma3:1b` `29.40 tok/s`, `qwen2.5-coder:1.5b` `25.70 tok/s`, `qwen2.5:3b` `12.80 tok/s`) in `benchmarks/phase5_hardware_report.md` + full E2E regression suite.
- [x] Unified `scripts/build_release.ps1` release gate, rebuilt `NEXUS.exe`, and `electron-builder` manifest in `desktop/package.json`.
- [ ] *Experimental future track:* Benchmark `OpenVINO GenAI` / `BitNet b1.58` once official Python 3.14 Windows wheels stabilize.
