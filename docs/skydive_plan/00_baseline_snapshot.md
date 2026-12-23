# NEXUSBLOB_RUST_MIGRATION_BASELINE (Step 0 — Frozen)

**Previous Commit:** `391c190300332f1538363272feb8a0f9ba53fc62`  
**Date:** 2026-12-23  
**Tag:** `NEXUSBLOB_RUST_MIGRATION_BASELINE`

## Independently Verified Test Results
| Suite | Command | Result |
|---|---|---|
| Rust workspace (all 12 crates) | `cargo test --manifest-path rust\Cargo.toml --offline` | **51 / 51 PASS** |
| Rust release build (`nexus-api.exe`) | `cargo build --manifest-path rust\Cargo.toml --release --offline` | **PASS (10.65s)** |
| Frontend tests | `npm --prefix frontend run test` | **5 / 5 PASS** |
| Desktop tests | `npm --prefix desktop run test` | **5 / 5 PASS** |
| Python sidecar | Preserved on `:8766` until parity complete | **PRESERVED** |

### Per-Crate Rust Test Breakdown
- `nexus-api`: 9 passed
- `nexus-computer`: 19 passed
- `nexus-connectors`: 3 passed
- `nexus-core`: 4 passed
- `nexus-db`: 1 passed
- `nexus-permissions`: 1 passed
- `nexus-privacy-gateway`: 2 passed
- `nexus-providers`: 3 passed
- `nexus-resource`: 3 passed
- `nexus-vault`: 1 passed
- `nexus-voice`: 2 passed
- `nexus-workspace`: 3 passed

## Recorded Rust API Contracts (`nexus-api.exe`, `127.0.0.1:8765`)
- `GET /` (public)
- `GET /api/system/health` (public)
- `POST /api/system/self-query` (`X-NEXUS-Token`)
- `GET /api/resources/live` (`X-NEXUS-Token`)
- `GET /api/computer/status` (`X-NEXUS-Token`)
- `POST /api/computer/enable` (`X-NEXUS-Token`)
- `POST /api/computer/emergency-stop` (`X-NEXUS-Token`)
- `POST /api/computer/reset-stop` (`X-NEXUS-Token`)
- `POST /api/computer/act` (`X-NEXUS-Token`)
- `POST /api/computer/sequence` (`X-NEXUS-Token`)
- `POST /api/orchestrator/run` (`X-NEXUS-Token`)
- `GET / POST /api/registry` · `DELETE /api/registry/{id}` (`X-NEXUS-Token`)
- `GET / POST /api/workflows` · `POST /api/workflows/{id}/instantiate` · `POST /api/workflows/{id}/outcome` (`X-NEXUS-Token`)
- `POST /api/system/shutdown` (`X-NEXUS-Token` + `X-NEXUS-Confirm: shutdown`)
- Fallback streaming proxy → Python sidecar (`127.0.0.1:8766`)

## Recorded SQLite Schemas
- **Workflow Store (`backend/data/nexus_workflows.db`):**
  - `nexus_registry_apps (id, name UNIQUE, kind, target, updated_at)`
  - `nexus_workflows (id, name UNIQUE, app_name, intent, version, confidence, verified_count, failure_count, steps_json, updated_at)`
- **Main DB (`backend/data/nexus.db`):** migrations `0001..0017` preserved intact.

**Status: FROZEN — ready to begin Step 1 (MouseDrag / Hold / Global ESC Emergency Stop).**
