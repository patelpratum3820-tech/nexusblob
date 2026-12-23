# NexusBlob Reply (Part 4): Hybrid Perception, Interaction Policy & Recovery Center

## Confirmed Architecture Summary

| Layer | Technology | Current NexusBlob Status |
|---|---|---|
| **Perception (Desktop)** | Windows UI Automation + Win32 window state | `rust/crates/nexus-computer/src/desktop.rs` ready; wire live UIA adapter next |
| **Perception (Web)** | Chrome/Edge CDP DOM / Accessibility | Live in `backend/app/services/browser_agent.py`; port to Rust CDP next |
| **Perception (Visual)** | Offline `Windows.Media.Ocr` + optional Vision model | Live & verified in `backend/app/services/screen_observe.py` |
| **Execution** | Pure Rust Win32 `SendInput` + `/api/computer/sequence` | Live in `rust/crates/nexus-computer/src/win32_input.rs` (`49/49` -> `51/51` tests PASS) |
| **Workflow Memory & Registry** | Pure Rust SQLite (`nexus_workflows.db`) | Live in `rust/crates/nexus-api/src/workflows.rs` (`/api/registry`, `/api/workflows`) |
| **Emergency Stop** | UI button + atomic `EmergencyStop` + 15-min auto-lock | Live; add **global `ESC` hotkey** + auto-release held keys/mouse buttons |
| **Recovery System** | Operation Journal + Move Undo + Recycle Bin + Backups | Python 24h move undo exists; build unified **Rust Recovery Journal + UI** next |

## Honest Note on Recovery Guarantees
- **Recoverable:** tracked moves/renames (journal), files sent to Windows Recycle Bin (matched by original path + metadata), and edits with a pre-edit backup copy.
- **Not guaranteed:** permanent deletes (`Shift+Delete`), overwrites without a backup, and external app actions that expose no undo. NexusBlob must never claim guaranteed recovery in those cases.

## Full Plan Index (`docs/skydive_plan/`)
1. `01_user_prompt.md` — Part 1 prompt (Skydive live streaming & mouse/keyboard)
2. `02_architecture_reply.md` — Part 1 reply (Is 3B possible? Hybrid architecture)
3. `03_user_prompt_part2.md` — Part 2 prompt (Semantic/Visual, Planner, Voice, Overlay, Permissions)
4. `04_nexusblob_mapping.md` — Part 2 reply (Mapping to NexusBlob crates & safety rules)
5. `05_user_prompt_part3.md` — Part 3 prompt (Hybrid models, Adaptive Workflows, App Registry)
6. `06_user_prompt_part4.md` — Part 4 prompt (Interaction Policy, Error Recovery, Recovery Center)
7. `07_recovery_reply.md` — This summary & next implementation steps

## Recommended Next Build Steps (100% Pure Rust)
1. **Global `ESC` Emergency Stop + `MouseDrag` / `MouseDown` / `MouseUp` / `KeyDown` / `KeyUp`** (with auto-release of held inputs).
2. **Rust Recovery Journal (`rust/crates/nexus-api/src/recovery.rs`)** — SQLite table recording original path, operation, metadata, backup path, result, and recovery status + `/api/recovery` endpoints.
3. **Click-through Electron Desktop Overlay** (`setIgnoreMouseEvents(true)`) showing live bounding boxes, click ripples, and Stop hint.
4. **Complete Python → Rust migration** (OCR, CDP WebSocket, SQLite chat streaming) so the sidecar can be removed completely.
