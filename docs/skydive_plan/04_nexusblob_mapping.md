# NexusBlob Mapping for Skydive Architecture (Part 2)

Every section from your Part 2 reference maps cleanly onto existing NexusBlob modules — no duplicate systems needed.

| Skydive Concept | NexusBlob Module | Current Status |
|---|---|---|
| **C. Semantic interaction** (DOM / UIA / accessibility names) | `backend/app/services/browser_agent.py` (CDP) & `rust/crates/nexus-computer/src/{browser,desktop}.rs` | CDP live; Windows UIA adapter in Rust ready to wire |
| **C. Visual interaction** (bounding boxes / OCR) | `backend/app/services/screen_observe.py` (`Windows.Media.Ocr`) & `rust/crates/nexus-computer/src/observe.rs` | Live & verified on Windows; port to Rust next |
| **4. Structured Task Planner** (`"play something relaxing"` → JSON plan) | `rust/crates/nexus-api/src/orchestrator.rs` & `rust/crates/nexus-computer/src/planner.rs` | Deterministic fast path live; 3B JSON planner next |
| **5. Voice control & interruption** (barge-in `"Stop"` / `"Wait"`) | `rust/crates/nexus-voice/` & `backend/app/services/voice.py` | Barge-in already tested in `nexus-voice`; Push-to-Talk stays default for privacy |
| **6. Click-through Desktop Overlay** | Electron transparent `BrowserWindow` (`setIgnoreMouseEvents(true)`) | Not built yet — clean isolated addition |
| **7. Permission Matrix & Safety Stack** | `rust/crates/nexus-permissions/` + `ControlledInputEngine` + `EmergencyStop` | Core enforced in Rust; add semantic button-label guard (`Delete`/`Send`/`Pay`/`Install`) |

## Key Safety Rules Adopted
- **Seeing a button does not authorize clicking it:** if OCR or CDP detects a button labelled `Delete`, `Remove`, `Send`, `Pay`, `Buy`, `Checkout`, `Install`, or `Uninstall`, the Permission Gateway pauses and requires **explicit user confirmation** before executing the click.
- **Overlay stays strictly click-through:** `overlayWindow.setIgnoreMouseEvents(true, { forward: true })`, never stealing focus or blocking user mouse clicks.
- **Human input always wins:** any manual mouse move/Escape/Emergency Stop immediately cancels active sequences.
- **Passwords stay out of prompts:** both CDP snapshot and UIA redaction already strip password fields (`[REDACTED PASSWORD FIELD]`).

## Next Build Options (Pick One)
- **A. Complete Rust Mouse & Keyboard Primitives:** add `MouseDrag`, `MouseDown`/`MouseUp`, and `KeyDown`/`KeyUp` (with auto-release on Emergency Stop) to `rust/crates/nexus-computer/src/win32_input.rs`.
- **B. Click-Through Electron Desktop Overlay:** transparent always-on-top window showing click ripple, OCR bounding box highlight, and live action status pill without intercepting mouse clicks.
- **C. Consequential Button Guard:** block OCR/CDP clicks on `Delete` / `Send` / `Pay` / `Buy` / `Install` / `Uninstall` unless explicitly confirmed.
