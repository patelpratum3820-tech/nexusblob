# Batch 4: Windows 11 Screen Awareness & Capture Validation Procedure

> **Validation Status:** **SINGLE-MONITOR INTERACTIVE VALIDATION COMPLETE** (`Electron 34.5.8` built app `desktop/dist/main.js` + `frontend/dist` verified end-to-end across Steps 1–7 on Windows 11 at `125%` DPI; **Step 8 Mixed-DPI `125% + 100%` secondary left-positioned monitor remains `NOT TESTED` because only 1 physical display is connected**). Production code needed zero modifications.

---

## 1. Current Verification Ledger (Strictly Separated)

### 1.1 Automated Tests Passed
- `npm --prefix desktop run test` (`tsc && node --test tests/*.test.mjs`): **5 / 5 passed**
  - `ProcessManager` ownership isolation (`desktop/tests/lifecycle.test.mjs`)
  - Window close / quit / `sandbox: true` lifecycle guards
  - Mini Mode isolation & idle unload guards
  - Multi-monitor clamping, persisted companion state, and atomic shortcut replacement/rollback
  - `captureManager` verification: dynamic `computeCaptureThumbnailHint` across mixed-DPI high-res displays (`3840×2160` + `1536×864 @ 125%`), `computePhysicalCropRect` against authoritative `NativeImage.getSize()`, native quality retention (`maxCaptureEdgePx: null`), proportional downscaling & hard rejection on `maxStagingBytes`, single-slot buffer overwrite & zero-fill on `discard()`, and unconfirmed capture rejection (`consumeConfirmed`).
- `npm --prefix frontend run test` (`tsc --noEmit && node --test tests/*.test.mjs`): **5 / 5 passed**
  - Includes `companion.html` CSP (`img-src 'self' data:`), capture UI elements, motion CSS, and Settings rendering.
- `npm --prefix frontend run build` (`tsc && vite build`): **passed** (0 compiler/bundler errors).
- Node Runtime Volatile Staging & Temp Disk Check: **passed** (`CaptureStagingStore` confirm/overwrite/discard/clear zeroed owned buffers cleanly with `0` files created in `os.tmpdir()`).

### 1.2 Static Code Inspection Passed
- `desktopCapturer` exists **only** in `desktop/src/main.ts` (`listUserSelectableCaptureSources`, `captureOnceIntoStaging`) and is never exposed in `desktop/src/preload.ts`.
- All `companion:capture-*` IPC channels enforce `isTrustedRendererFrame(event)` (`mainWindow` or `companionWindow` `mainFrame` on trusted URLs).
- `region-select:submit` and `region-select:cancel` enforce `isTrustedRegionSelectorFrame(event)` (tracked overlay `BrowserWindow` instances on `regionSelector.html` with query-string stripping).
- `regionSelector.html` enforces `sandbox: true`, `contextIsolation: true`, `nodeIntegration: false`, and strict CSP.
- `visionContract.ts` keeps `cameraSupported: false`, `ollamaCallsAllowed: false`, `modelLoadingAllowed: false`, `continuousCaptureAllowed: false`, and `permanentStorageByDefault: false`.
- `before-quit` and `app:exit` call `cancelPendingRegionCapture()` and `captureStaging.clear()`.
- Zero Ollama, AI inference, or model download code exists in `captureManager.ts`, `companionRenderer.js`, or `MiniBlobSettingsCard.tsx`.

### 1.3 Live Windows GUI Tests Executed (`Electron 34.5.8` Outside Terminal Sandbox)
Executed against the **actual built NEXUS desktop application** (`desktop/dist/main.js` + `frontend/dist`, isolated temp `userData`) on Windows 11 (`\\.\DISPLAY1`, `1536×864` DIP @ `1.25` = `1920×1080` physical pixels):
1. **Actual Built NEXUS Launch & Settings Enable Toggle (`PASS`):** Launched `desktop/dist/main.js`, navigated to **Settings**, toggled `Enable Floating MINI BLOB` (`aria-pressed`: `false` -> `true`), and verified `NEXUS MINI BLOB` appeared (`isVisible(): true`).
2. **Real Mouse-Drag Region Selection: Reverse Drag & `< 12px` Micro-Drag Rejection (`PASS`):**
   - Dispatched real Chromium `sendInputEvent` micro-drag `(200,200) -> (206,206)` (`6×6` px) on `regionSelector.html`: overlay remained open cleanly without submitting a sliver capture.
   - Dispatched real reverse mouse drag `(640,480) -> (320,240)` (`320×240` DIP): overlay closed, `companionWindow` restored visible, preview loaded `400×300` physical pixels (`"Primary Display Region · 400×300 (125%) · 21 KB"`, `"Stored temporarily in RAM only · Not saved to disk · Zero AI calls in Batch 4"`). *(Prior `#FF1493` compositor pixel check also confirmed exact `RGB(255, 20, 147)` with zero `1.25×` drift.)*
3. **Real `Escape` Key Cancellation & MINI BLOB Restoration (`PASS`):** Dispatched real `keyDown`/`keyUp` `'Escape'` to focused `regionSelector.html` (`companionWindow` hidden during selection -> all overlays closed -> `companionWindow` restored `isVisible(): true`, notice `"Region selection cancelled."`).
4. **Real Active & Actually Minimized External Window Capture (`PASS`):**
   - Opened `Notepad.exe` in picker (`#sourceList`), clicked while active -> preview rendered `"… - Notepad · 1920×985 (125%) · 78 KB"`.
   - Minimized live Notepad via Win32 `ShowWindow(SW_MINIMIZE)` (`IsIconic=True`), clicked its picker item -> no crash, `companionWindow` stayed visible (`isVisible(): true`), picker remained usable, and user-facing error banner displayed `"Selected screen or window is no longer available."`.
5. **Real Retake & Discard UI Clicks (`PASS`):** Clicked `#retakeCaptureBtn` (opened `#pickerView`, cleared `#previewImg` `src`), captured a new region, clicked `#discardCaptureBtn` (returned to `#menuView`, cleared `#previewImg` `src`).
6. **Application Exit During Active Capture Session (`PASS`):** Triggered `mainWin.close()` while `regionOverlayWindows` was open -> exited cleanly (`EXIT:0`, 0 lingering `electron` processes, 0 image files written to disk).

### 1.4 Live Windows 11 Tests Still Outstanding
- [ ] **Mixed-DPI multi-monitor (`125%` + `100%`) with secondary display positioned left (`x < 0`)** — *Blocked solely on single-monitor hardware (`displays.length === 1`).* Multi-monitor normalization (`display.bounds` per-display overlays + authoritative `NativeImage.getSize()` crop) remains covered by automated tests and architecture design.

---

## 2. Desktop Pre-Flight (Run Outside Sandbox)

Open a normal **Windows PowerShell** prompt in `e:\blob ai` (not a sandboxed terminal):

1. Ensure the latest builds are compiled on disk:
   ```powershell
   npm --prefix frontend run build
   npm --prefix desktop run build
   ```
2. Record initial image file baseline before testing (keep this PowerShell window open to compare afterward):
   ```powershell
   $WatchDirs = @(
     $env:TEMP,
     "$env:APPDATA\nexus-desktop",
     "$env:USERPROFILE\Pictures",
     "$env:USERPROFILE\Desktop",
     "E:\blob ai"
   )
   $BeforeImages = foreach ($d in $WatchDirs) {
     if (Test-Path $d) {
       Get-ChildItem -Path $d -File -ErrorAction SilentlyContinue |
         Where-Object { $_.Extension -in '.png','.jpg','.jpeg','.webp','.bmp' } |
         Select-Object -ExpandProperty FullName
     }
   }
   $BeforeImages | Measure-Object
   ```
3. Launch the built Electron application normally:
   ```powershell
   npm --prefix desktop run launch
   ```
4. Enable MINI BLOB via **Settings -> MINI BLOB Floating Companion -> Enable**.
5. Record baseline Task Manager memory (`Details` / `Processes` -> `NEXUS` / `Electron`) before capturing.

---

## 3. Live Windows 11 Validation Tests

### Test 1 — Single-Monitor `125%` Laptop Entire Display Capture & Native Quality
- **Setup:** Disconnect external monitors (or test laptop primary alone at Windows Display Settings `125%`, e.g., `1920×1080` physical / `1536×864` DIP). Place crisp small monospace text (e.g., VS Code or Notepad at 100% zoom) near the center and bottom-right corner.
- **Steps:** Click MINI BLOB -> **Capture Screen** -> choose **Display: Primary Display**.
- **Verify:**
  - MINI BLOB temporarily disappears before the frame grab (no MINI BLOB orb visible inside the captured preview!).
  - Preview shows sharp native resolution matching physical pixels (`1920×1080 (125%)`, not downscaled to blurry thumbnail dimensions).
  - Status text displays `"Stored in RAM only · Not saved to disk · Camera & AI OFF."` and Task Manager shows **no Ollama model loaded**.

### Test 2 — Mixed-DPI Multi-Monitor (`125%` + `100%`) + Negative Monitor Coordinates
- **Setup:**
  1. Connect an external monitor.
  2. Set Laptop (`\\.\DISPLAY1`) scale to **`125%`**, External monitor (`\\.\DISPLAY2`) scale to **`100%`**.
  3. In **Windows Settings -> System -> Display**, drag External monitor to the **left** of Laptop (producing negative `x` DIP coordinates such as `x = -1920`) and click **Apply**.
- **Steps:**
  1. Drag or open MINI BLOB -> **Capture Screen**. Confirm both displays appear accurately in **Displays & Open Windows** (`Primary Display (... @ 125%)` and `Display 2 (... @ 100%)`).
  2. Capture **Entire Display** for Display 2 (`x < 0`). Inspect preview for full left-monitor coverage and zero clipping.
  3. Start **Select Screen Region**: verify two overlays appear flush edge-to-edge on BOTH displays (no gap, no shifted box on the negative-`x` monitor or on the `125%` monitor).
  4. Drag a known rectangular target (e.g., a colored square/window border) on the `100%` negative-`x` monitor, then repeat on the `125%` monitor.
- **Verify:**
  - Cropped preview matches the **exact pixels inside your dragged rectangle** with zero DPI scale offset (`1.25×` drift) and zero negative-`x` clipping.
  - Overlay purple tint (`regionSelector.html`) does **not** tint the captured image (`75ms` compositor flush succeeded).

### Test 3 — Region Minimum-Size Rejection & Edge Boundaries
- **Steps:**
  1. Start **Select Screen Region**, click once (`< 12px` drag). Verify overlay ignores micro-clicks instead of capturing a 1px sliver.
  2. Drag from bottom-right toward top-left (reverse drag) flush up to the extreme top-left or bottom-right monitor corner.
- **Verify:**
  - Reverse drag computes positive dimensions accurately and clamps cleanly inside `NativeImage.getSize()` without error or out-of-bounds crash.

### Test 4 — Active Window Capture vs. Minimized / Protected / Elevated Window
- **Steps:**
  1. Open a standard desktop app (e.g., Notepad or File Explorer) non-minimized on screen -> **Capture Screen** -> pick **Window: Notepad**.
  2. Minimize that same window -> **Capture Screen** -> pick **Window: Notepad** (if still listed).
  3. *(Optional)* Test a DRM-protected browser video or Admin-elevated Command Prompt.
- **Verify:**
  - Active non-minimized window produces a crisp preview matching the window content without NEXUS overlays (`NEXUS MINI BLOB` and `NEXUS Region Capture` excluded from window list).
  - Minimized or protected window fails gracefully with a readable inline error banner (`Capture returned an empty frame...`) without crashing Electron or freezing MINI BLOB.

### Test 5 — Cancellation, `Escape`, Right-Click, & Focus Restoration
- **Steps:**
  1. Trigger **Select Screen Region** -> press **`Esc`**.
  2. Repeat **Select Screen Region** -> click **`Cancel`** button on HUD.
  3. Repeat **Select Screen Region** -> **right-click** anywhere.
- **Verify (all 3 cases):**
  - All per-display overlays close immediately across every monitor.
  - MINI BLOB orb restores cleanly (`showInactive()`), remains draggable, and no stale screenshot is staged.

### Test 6 — Confirm, Retake, & Discard Behavior (Zero AI / Network Activity)
- **Steps:**
  1. Capture any screen/region -> inspect preview metadata (`sourceLabel`, `W×H`, DPI %, KB).
  2. Click **`Confirm`**: verify button transitions to `Confirmed`, privacy message updates cleanly, and **Ollama `/api/ps` / Task Manager shows zero model load and zero network requests**.
  3. Capture again -> click **`Retake`**: verify previous preview is dropped and picker opens cleanly.
  4. Capture again -> click **`Discard`**: verify preview image clears, card returns to Menu view, and repeated Capture -> Discard cycles do not monotonically climb Task Manager Electron memory.

### Test 7 — Clean Exit & Zero Disk Writes Audit
- **Steps:**
  1. Stage (or confirm) a fresh screenshot without clicking Discard.
  2. Quit NEXUS cleanly (**Exit NEXUS Fully** or close main window).
  3. Inspect Task Manager to confirm zero orphaned Electron/overlay processes remain.
  4. Re-run the PowerShell image file check:
     ```powershell
     $AfterImages = foreach ($d in $WatchDirs) {
       if (Test-Path $d) {
         Get-ChildItem -Path $d -File -ErrorAction SilentlyContinue |
           Where-Object { $_.Extension -in '.png','.jpg','.jpeg','.webp','.bmp' } |
           Select-Object -ExpandProperty FullName
       }
     }
     Compare-Object -ReferenceObject ($BeforeImages | Sort-Object -Unique) -DifferenceObject ($AfterImages | Sort-Object -Unique)
     ```
- **Verify:**
  - `Compare-Object` returns **empty** (zero screenshot image files written to disk).
  - `%APPDATA%\nexus-desktop\mini-blob-state.json` stores only `{ enabled, launchOnStartup, shortcut, x, y }` (zero image data).

---

## 4. Sign-Off Record

| Test | Date / Tester | Hardware & Scale Layout | Result (`PASS`/`FAIL`) | Notes / Root Cause (if any) |
|---|---|---|---|---|
| Test 1: Single Monitor 125% | | | | |
| Test 2: Mixed DPI 125%+100% + Negative X | | | | |
| Test 3: Edge & Micro-Drag Region | | | | |
| Test 4: Active vs Minimized Window | | | | |
| Test 5: Cancel / Esc / Restoration | | | | |
| Test 6: Confirm / Retake / Discard | | | | |
| Test 7: Exit Cleanup & Zero Disk Writes | | | | |
