"""
Screen Observation & Offline Windows OCR Service.

Provides:
- Active foreground window metadata via `win32gui` (blocks sensitive OS/shell windows).
- In-memory screen capture via `PIL.ImageGrab` (never leaves screenshot files behind).
- Built-in offline `Windows.Media.Ocr` via PowerShell WinRT (zero extra installs).
- Exact bounding-box matching (`find_best_ocr_match`) so NexusBlob can verify what
  text/control exists at a coordinate BEFORE clicking.

Security invariant:
- Every observed string is permanently tagged `untrusted_screen_observation` so text
  on screen can never trigger OS or shell actions.
"""
from __future__ import annotations

import json
import os
import subprocess
import tempfile
from pathlib import Path
from typing import Any, Dict, List, Optional

UNTRUSTED_SCREEN_SOURCE = "untrusted_screen_observation"

BLOCKED_SYSTEM_EXES = frozenset(
    {
        "cmd.exe",
        "powershell.exe",
        "pwsh.exe",
        "conhost.exe",
        "taskmgr.exe",
        "regedit.exe",
        "mmc.exe",
        "consent.exe",
        "lsass.exe",
        "winlogon.exe",
        "csrss.exe",
    }
)


def is_blocked_exe(exe_name: str) -> bool:
    return Path(exe_name or "").name.lower() in BLOCKED_SYSTEM_EXES


def get_active_window_info() -> Dict[str, Any]:
    """Return metadata for the currently focused foreground window."""
    try:
        import win32gui
        import win32process
        import psutil

        hwnd = win32gui.GetForegroundWindow()
        if not hwnd:
            return {"hwnd": 0, "pid": 0, "title": "", "exe_name": "", "blocked": False}
        title = win32gui.GetWindowText(hwnd) or ""
        _, pid = win32process.GetWindowThreadProcessId(hwnd)
        exe_name = ""
        if pid:
            try:
                exe_name = Path(psutil.Process(pid).exe()).name
            except Exception:
                exe_name = ""
        return {
            "hwnd": int(hwnd),
            "pid": int(pid or 0),
            "title": title,
            "exe_name": exe_name,
            "blocked": is_blocked_exe(exe_name),
        }
    except Exception:
        return {"hwnd": 0, "pid": 0, "title": "", "exe_name": "", "blocked": False}


def find_best_ocr_match(blocks: List[Dict[str, Any]], query: str) -> Optional[Dict[str, Any]]:
    """Find the best matching OCR block for a target text query (case-insensitive)."""
    q = (query or "").strip().lower()
    if not q or not blocks:
        return None

    exact = [b for b in blocks if str(b.get("text", "")).strip().lower() == q]
    if exact:
        return exact[0]

    contains = [b for b in blocks if q in str(b.get("text", "")).lower()]
    if contains:
        contains.sort(key=lambda b: len(str(b.get("text", ""))))
        return contains[0]

    q_words = [w for w in q.split() if len(w) >= 2]
    if not q_words:
        return None

    best_score = 0.0
    best_block: Optional[Dict[str, Any]] = None
    for b in blocks:
        text_low = str(b.get("text", "")).lower()
        hits = sum(1 for w in q_words if w in text_low)
        score = hits / len(q_words)
        if score > best_score and score >= 0.5:
            best_score = score
            best_block = b
    return best_block


_WINDOWS_OCR_PS = r"""
param([string]$ImagePath)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Runtime.WindowsRuntime
$asTaskGeneric = ([System.WindowsRuntimeSystemExtensions].GetMethods() | Where-Object {
    $_.Name -eq 'AsTask' -and $_.GetParameters().Count -eq 1 -and $_.GetParameters()[0].ParameterType.Name -eq 'IAsyncOperation`1'
})[0]
Function Await($WinRtTask, $ResultType) {
    $asTask = $asTaskGeneric.MakeGenericMethod($ResultType)
    $netTask = $asTask.Invoke($null, @($WinRtTask))
    $netTask.Wait(-1) | Out-Null
    $netTask.Result
}
[Windows.Storage.StorageFile,Windows.Storage,ContentType=WindowsRuntime] | Out-Null
[Windows.Graphics.Imaging.BitmapDecoder,Windows.Graphics.Imaging,ContentType=WindowsRuntime] | Out-Null
[Windows.Media.Ocr.OcrEngine,Windows.Foundation,ContentType=WindowsRuntime] | Out-Null

$file = Await ([Windows.Storage.StorageFile]::GetFileFromPathAsync($ImagePath)) ([Windows.Storage.StorageFile])
$stream = Await ($file.OpenAsync([Windows.Storage.FileAccessMode]::Read)) ([Windows.Storage.Streams.IRandomAccessStream])
$decoder = Await ([Windows.Graphics.Imaging.BitmapDecoder]::CreateAsync($stream)) ([Windows.Graphics.Imaging.BitmapDecoder])
$bitmap = Await ($decoder.GetSoftwareBitmapAsync()) ([Windows.Graphics.Imaging.SoftwareBitmap])
$engine = [Windows.Media.Ocr.OcrEngine]::TryCreateFromUserProfileLanguages()
if (-not $engine) {
    Write-Output "[]"
    exit 0
}
$result = Await ($engine.RecognizeAsync($bitmap)) ([Windows.Media.Ocr.OcrResult])
$items = New-Object System.Collections.Generic.List[object]
foreach ($line in $result.Lines) {
    if ($line.Words.Count -eq 0) { continue }
    $minX = [double]::PositiveInfinity
    $minY = [double]::PositiveInfinity
    $maxX = 0.0
    $maxY = 0.0
    foreach ($w in $line.Words) {
        $r = $w.BoundingRect
        if ($r.X -lt $minX) { $minX = $r.X }
        if ($r.Y -lt $minY) { $minY = $r.Y }
        if (($r.X + $r.Width) -gt $maxX) { $maxX = $r.X + $r.Width }
        if (($r.Y + $r.Height) -gt $maxY) { $maxY = $r.Y + $r.Height }
    }
    $width = [Math]::Max(1, [Math]::Round($maxX - $minX))
    $height = [Math]::Max(1, [Math]::Round($maxY - $minY))
    $x = [Math]::Round($minX)
    $y = [Math]::Round($minY)
    $items.Add(@{
        text = $line.Text
        x = [int]$x
        y = [int]$y
        width = [int]$width
        height = [int]$height
        center_x = [int]($x + $width / 2)
        center_y = [int]($y + $height / 2)
    })
}
$stream.Dispose()
ConvertTo-Json -InputObject $items -Compress -Depth 4
"""


def run_windows_ocr_on_image(image) -> List[Dict[str, Any]]:
    """Run built-in Windows.Media.Ocr on a PIL Image; deletes temporary files immediately."""
    tmp_path: Optional[str] = None
    ps_path: Optional[str] = None
    try:
        fd, tmp_path = tempfile.mkstemp(prefix="nexus_ocr_", suffix=".png")
        os.close(fd)
        image.save(tmp_path, format="PNG")

        ps_fd, ps_path = tempfile.mkstemp(prefix="nexus_ocr_", suffix=".ps1")
        with os.fdopen(ps_fd, "w", encoding="utf-8") as ps_file:
            ps_file.write(_WINDOWS_OCR_PS)

        proc = subprocess.run(
            ["powershell", "-NoProfile", "-ExecutionPolicy", "Bypass", "-File", ps_path, "-ImagePath", tmp_path],
            capture_output=True,
            text=True,
            timeout=15,
            check=False,
        )
        if proc.returncode != 0:
            return []
        raw = (proc.stdout or "").strip()
        if not raw:
            return []
        parsed = json.loads(raw)
        if isinstance(parsed, dict):
            return [parsed]
        return parsed if isinstance(parsed, list) else []
    except Exception:
        return []
    finally:
        for path_to_remove in (tmp_path, ps_path):
            if path_to_remove and os.path.exists(path_to_remove):
                try:
                    os.remove(path_to_remove)
                except OSError:
                    pass


def observe_screen(query: Optional[str] = None, max_blocks: int = 80) -> Dict[str, Any]:
    """Capture the primary screen, run offline Windows OCR, and optionally locate `query`."""
    win = get_active_window_info()
    if win.get("blocked"):
        return {
            "source": UNTRUSTED_SCREEN_SOURCE,
            "ok": False,
            "error": f"Screen observation blocked for protected process: {win.get('exe_name')}",
            "active_window": win,
            "screen_width": 0,
            "screen_height": 0,
            "ocr_available": False,
            "blocks": [],
            "match": None,
        }

    try:
        from PIL import ImageGrab

        img = ImageGrab.grab()
        width, height = img.size
        blocks = run_windows_ocr_on_image(img)[:max(1, min(200, int(max_blocks)))]
        match = find_best_ocr_match(blocks, query) if query else None
        return {
            "source": UNTRUSTED_SCREEN_SOURCE,
            "ok": True,
            "active_window": win,
            "screen_width": int(width),
            "screen_height": int(height),
            "ocr_available": len(blocks) > 0,
            "blocks": blocks,
            "match": match,
        }
    except Exception as exc:
        return {
            "source": UNTRUSTED_SCREEN_SOURCE,
            "ok": False,
            "error": str(exc),
            "active_window": win,
            "screen_width": 0,
            "screen_height": 0,
            "ocr_available": False,
            "blocks": [],
            "match": None,
        }
