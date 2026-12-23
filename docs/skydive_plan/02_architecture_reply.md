# NexusBlob Reply: Is a Skydive-Style Computer-Use Agent Possible With a 3B Local Model?

## Short, Honest Answer

| Approach | Possible on a 3B Local Model? | Why |
|---|---|---|
| **Full Skydive-style end-to-end live video + audio streaming** | **No (not yet on consumer hardware)** | Continuous real-time desktop video tokenization + multimodal reasoning + low-latency streaming control requires massive cloud-scale GPUs and a specialized vision-language backbone far beyond a 3B local model. |
| **Hybrid Real-Time Computer-Use Agent (NexusBlob Architecture)** | **Yes — 100% possible and practical** | By letting **Rust Win32**, **Chrome/Edge CDP**, **Windows UI Automation**, and **offline `Windows.Media.Ocr`** handle observation and input — and giving the **3B model** only tiny structured JSON decisions — a 3B model (e.g. `qwen2.5:3b`, `llama3.2:3b`) becomes fast, reliable, and genuinely useful on ordinary laptops. |

---

## Why Pure 3B Video Streaming Fails vs. Why Hybrid 3B Succeeds

### Pure Video-to-Action (Skydive-style)
- Streams 1–30 FPS raw desktop frames into a multimodal transformer continuously.
- Even a single 1080p frame produces hundreds/thousands of vision tokens.
- A 3B model on laptop CPU/iGPU takes several seconds *per frame*, cannot accurately predict pixel coordinates `(x=850, y=120)` consistently across arbitrary resolutions, and quickly saturates RAM.

### NexusBlob Hybrid 3B Architecture
Instead of asking a 3B model to *be* the eyes, parser, and hands all at once:

```text
User Request (Chat / Voice / MINI BLOB)
        |
        v
1. Understand & Plan (3B Model -> compact JSON plan)
        |
        v
2. Observe Cheaply (Event-driven, NOT heavy video!)
   - Layer A: Active Window / Process state (Win32, < 1 ms)
   - Layer B: Browser DOM elements (CDP, ~25 numbered elements)
   - Layer C: Windows UI Automation / Accessibility tree
   - Layer D: Offline Windows.Media.Ocr (exact text bounding boxes)
   - Layer E: Optional local Vision model (only when needed)
        |
        v
3. Safety & Permission Gateway
   - Emergency Stop, Enable Control, idle auto-lock
   - Untrusted DOM/OCR taint tagging (prompt-injection protection)
   - Blocked sensitive processes (cmd, powershell, taskmgr, regedit)
        |
        v
4. Execute (100% Pure Rust Win32 SendInput)
   - Mouse: Move, Click, Double-click, Right-click, Scroll, (next: Drag, Hold)
   - Keyboard: Type Unicode, Enter/Esc/Tab/Backspace, Hotkeys (Ctrl+L/C/V/A, Alt+Tab, Win)
        |
        v
5. Verify State Change (Did window title / URL / OCR text change?)
   - Success -> report to user
   - Changed / Error -> retry or recover -> otherwise stop safely
```

**Result:** On a 3B model, the LLM never guesses blind pixels — it picks a real element index (`[4] button "Play"`) or exact OCR label (`"Starboy"`), and Rust executes it with deterministic precision.

---

## Example Walkthrough: `"Open Spotify, search for Starboy by The Weeknd, and play it"`

| Step | What Runs | How It Works (3B-Friendly) |
|---|---|---|
| **1. Understand** | 3B planner / deterministic router | Extracts `{ app: "spotify", query: "Starboy The Weeknd", goal: "play" }`. |
| **2. Observe** | Win32 window list | Checks whether Spotify desktop or Spotify Web tab is already open. |
| **3. Launch** | Rust launcher / `Win` + type `Spotify` + `Enter` | Focuses existing Spotify window or opens it cleanly. |
| **4. Focus Search** | Win32 `SendInput` | Uses `Ctrl+K` / `Ctrl+L` or OCR-located search box click. |
| **5. Type & Submit** | Win32 `KEYEVENTF_UNICODE` | Types `"Starboy The Weeknd"` visibly and presses `Enter`. |
| **6. Observe Results** | Offline OCR / UIA / CDP DOM | Confirms `"Starboy"` and `"The Weeknd"` appear on screen. |
| **7. Play** | Rust Win32 click | Clicks the verified `"Starboy"` / `"Play"` target center. |
| **8. Verify** | Window title / media session state | Checks if playback actually started; reports honest success or failure. |

---

## Mouse & Keyboard Control Matrix (Current vs. Next)

### A. Mouse Control (`rust/crates/nexus-computer/src/win32_input.rs`)
| Operation | Current Status | Notes |
|---|---|---|
| Move | **Done (Rust live)** | `SetCursorPos(x, y)` with bounds check |
| Click (Left / Right / Middle) | **Done (Rust live)** | `SendInput` `MOUSEEVENTF_*` |
| Double-click | **Done (Rust live)** | 2x left click sequence |
| Scroll | **Done (Rust live)** | `MOUSEEVENTF_WHEEL`, clamped delta |
| Drag | **Planned** | Add `MouseDrag { from_x, from_y, to_x, to_y }` |
| Hold (down / up) | **Planned** | Add `MouseDown` / `MouseUp` primitives |

### B. Keyboard Control (`rust/crates/nexus-computer/src/win32_input.rs`)
| Operation | Current Status | Notes |
|---|---|---|
| Normal text input | **Done (Rust live)** | Unicode `KEYEVENTF_UNICODE` |
| `Enter`, `Escape`, `Tab`, `Backspace` | **Done (Rust live)** | Mapped in `map_key_name_to_vk` |
| `Ctrl+C`, `Ctrl+V`, `Ctrl+A`, `Ctrl+L`, `Alt+Tab` | **Done (Rust live)** | Press in order, release in reverse |
| `Win` key | **Done (mapped)** | Dangerous combos (`Win+R`, `Win+X`, `Win+L`) require explicit confirm |
| Holding keys (duration) | **Planned** | Add `KeyDown` / `KeyUp` with auto-release safety timer |

---

## Hardware Scalability (Never Hardcode to One Laptop)
- **4–8 GB RAM (Basic / 3B CPU):** Fast deterministic router + UIA/OCR + compact JSON 3B model.
- **8–16 GB RAM (Balanced / 3B–7B):** Above + Chrome/Edge CDP multi-step browser loop + optional local vision (`moondream`).
- **16–32+ GB RAM / Dedicated GPU (Advanced / 7B–32B+):** Faster frame-diff observation + stronger visual grounding + longer autonomous multi-step plans.

## Recommended Next Implementation Order (All Pure Rust)
1. **Complete Mouse/Keyboard Primitives:** add `MouseDrag`, `MouseDown/Up`, and `KeyDown/Up` (with auto-release on Emergency Stop) to `win32_input.rs`.
2. **Real Event-Driven Screen Observer (Rust):** lightweight window-change + frame-diff detector so NexusBlob reacts when an app finishes opening instead of relying on fixed `sleep(3500)`.
3. **Verify Loop:** after clicking Play / opening an app, verify actual window title, URL, or OCR text before reporting `"Done"`.
4. **3B JSON Planner (Rust):** connect `nexus-providers` (Ollama / GGUF) so a 3B model generates structured multi-step plans cleanly without Python.
5. **Migrate Remaining Sidecar Routes:** finish moving OCR, CDP WebSocket, and SQLite chat streaming to Rust so the Python sidecar can be retired completely.

---

## Bottom Line
- **Raw Skydive live-video model locally on 3B:** **No** (needs cloud-scale GPUs).
- **Real, fast, responsive Skydive-like *experience* on 3B locally using Rust + UIA + CDP + OCR + event-driven frame diffs:** **Yes — completely achievable**, and NexusBlob already has the core pieces built and tested in Rust.
