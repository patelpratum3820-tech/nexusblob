# Changelog

All notable changes to the NEXUS architecture and codebase are documented here.

## [v1.5.0] - 2026-12-12 (Phases 3, 4 & 5 Complete)
### Added
- **Phase 5 Performance & Release Packaging**: Added live embedded GGUF benchmark suite (`benchmarks/run_phase5_regression.py` -> `phase5_hardware_report.md`: `qwen2.5:0.5b` 50.90 tok/s, `gemma3:1b` 29.40 tok/s, `qwen2.5-coder:1.5b` 25.70 tok/s, `qwen2.5:3b` 12.80 tok/s), E2E regression suite (`test_phase5_e2e_regression.py`), unified `scripts/build_release.ps1` release build gate, and `electron-builder` manifest in `desktop/package.json`.
- **Phase 4B Restricted Windows UI Automation (`uia_agent.py`)**: Native `win32gui` + `win32process` + `IUIAutomation` window enumeration/inspection (`/api/actions/desktop/*`), double-verified `(HWND + PID + executable_path)` binding before execution, password redaction, and `ui_tree` data quarantine.
- **Phase 4A Transactional File Organizer & 24h Undo (`Migration 0010`)**: `action_undo_log` schema, `Preview -> Approve -> Verify -> Commit -> 24h Undo` scoped to allowlisted user folders (`Downloads`, `Desktop`, `Documents`, `Pictures`, `Videos`, `Music`), natural chat organizer commands, and one-click Undo UI in `ActionLogView.tsx`.
- **Phase 3 Offline Push-to-Talk Voice (`backend/app/services/voice/`, `usePushToTalk.ts`)**: `Alt+Shift+V` & UI Mic Push-to-Talk (`faster-whisper` INT8 + stdlib WAV decoder), `pywin32` SAPI5 TTS with instant barge-in `/api/voice/stop`, `GrokBlob` speaking pulse, chat Read Aloud, and Voice Settings card.
- **v1.2 Resource Scaling & Priority**: Settings-first task routing priority, CPU/RAM fallback notices with mute toggle, and hardware-scaled RAM limit sliders/presets matching detected host physical RAM.

## [Phase 2.4.2] - 2026-11-27
### Added
- `SharedGenerationCoordinator` (`backend/app/services/ai/coordinator.py`) shared across `AIProviderFactory`, `OllamaAIProvider`, and `MockAIProvider` to enforce a single process-wide generation/model-management lock.
- Rejected provider-mode switches (`POST /api/ai/mode` and `AIProviderFactory.set_mode()`) with HTTP `409 Conflict` while a generation is active.
- Guarded `POST /api/ai/unload` with `SharedGenerationCoordinator` (`409 Conflict` during active generation) while preserving external model protection.
- Cross-provider concurrency and unload regression tests (`backend/tests/test_phase2_4_2_cross_provider_lock.py`, 9 tests).

## [Phase 2.4.1] - 2026-11-27
### Fixed
- Fail-closed Win32 RAM and CPU telemetry in `ResourceManager`: replaced fabricated `8.0 GB` / `0.0%` error fallbacks with `None` (`telemetry_available: False`) and rejected inference admission when telemetry is missing, uninitialized, or malformed.
- Fail-closed Ollama residency inspection (`OwnershipInspectionError`): `inspect_running_models()` raises on timeouts, unreachable daemon, HTTP errors, or malformed JSON instead of returning `[]`.
- Enforced allowlist validation, Phi-4 confirmation, resource admission, and lock checks on legacy `POST /api/ai/load`; never returns `success: True` when Ollama preloading is disabled.
- Removed stale `_proxy_loaded_model` shadow state in `DynamicAIProviderProxy` so shutdown targets the authoritative NEXUS-managed model.
- Synchronized `selectedModel` from backend `/api/ai/catalog` in `ConversationWorkspace.tsx` and added `isStopping` lock state to prevent Stop-to-switch races.
- Safety regression tests (`backend/tests/test_phase2_4_1_safety_fixes.py`, 10 tests).

## [Phase 2.4] - 2026-11-27
### Added
- Centralized backend model allowlist and role registry (`backend/app/services/ai/registry.py`).
- Support for `qwen2.5-coder:1.5b` (coding assistant with non-mutating request-layer system prompt), restricted `phi4-mini:latest` (explicit confirmation + 4.0 GB available RAM gate), and optional `qwen3:1.7b`.
- Explicit rejection of `nomic-embed-text:latest` and unknown models on chat endpoints.
- Shared asynchronous generation/model-management concurrency lock preventing simultaneous inference and mid-generation model switches, with `aclosing()` cleanup on disconnect.
- Safe sequential model switching endpoint (`POST /api/ai/switch`) and full role/residency/ownership catalog (`GET /api/ai/catalog`).
- Frontend model selector dropdown, active-generation switch lock, and Phi-4 confirmation modal in `ConversationWorkspace.tsx`.
- Automated Phase 2.4 test suite (`backend/tests/test_phase2_4_multimodel.py`, 14 tests) covering validation, mocks, concurrency, ownership, and shutdown safety.

## [Phase 2.3] - 2026-11-23
### Added
- Real-time token streaming using `gemma3:1b` over HTTP SSE (`/api/ai/stream`).
- Frontend chat integration with progressive markdown rendering via `useAIStream`.
- Async streaming client in `OllamaAIProvider.stream_response()`.
- Unit and integration tests in `test_phase2_3_streaming.py` (15 tests).

## [Phase 2.2] - 2026-11-23
### Added
- Local AI provider abstraction (`AIProvider`, `OllamaAIProvider`).
- Read-only model discovery against `http://127.0.0.1:11434/api/tags`.
- Pre-existing model tracking to protect unmanaged Ollama instances.
- Endpoints `/api/ai/status` and `/api/ai/models`.

## [Phase 2.1] - 2026-11-23
### Added
- Ollama preflight verification suite.
- Architecture decisions on single chat model residency and admission floors.

## [Phase 1.7] - 2026-11-23
### Changed
- Process ownership separation: NEXUS never sends termination signals to external Ollama instances.
- Enforced hard resource limits ($2.0\text{ GB}$ minimum RAM reserve, $80\%$ maximum CPU cap) that reject weaker user configurations.

## [Phase 1.6] - 2026-11-23
### Added
- Dual-window close lifecycle: main window hides to companion widget when companion is running.
- SQLite persistence for resource admission thresholds.
- Win32 memory measurement fallback routines.

## [Phase 1.0] - 2026-11-23
### Added
- Project initialization with Electron, React/TypeScript, and FastAPI backend.
- Baseline resource manager and admission gate.
