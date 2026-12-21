"""
Process-Isolated Image Validator & Normalizer for NEXUS Vision Pipeline.

Security guarantees:
- Magic-byte signature + fast IHDR/SOF dimension bounds checked before spawning.
- Full image decode runs inside a killable child subprocess with `Image.MAX_IMAGE_PIXELS`
  and `DecompressionBombWarning` promoted to a fatal error.
- Reopens image freshly after `Image.verify()` before calling `load()`.
- Attaches a Win32 Job Object memory cap (when OS allows assignment) + hard `proc.kill()` timeout.
- Re-enforces byte, dimension, and pixel caps on the normalized output PNG.
- Zero temporary disk files and zero screenshot logging.
"""
from __future__ import annotations

import ctypes
from ctypes import wintypes
import io
import json
import os
import struct
import subprocess
import sys
from typing import Any, Dict, Optional, Tuple
import warnings

MAX_IMAGE_INPUT_BYTES = 24 * 1024 * 1024
MAX_IMAGE_BASE64_CHARS = 32 * 1024 * 1024
MAX_IMAGE_DIMENSION_PX = 8192
MAX_IMAGE_TOTAL_PIXELS = 33_177_600  # 8K UHD upper pixel ceiling
DEFAULT_DECODER_TIMEOUT_SEC = 6.0
DEFAULT_DECODER_JOB_MEMORY_BYTES = 512 * 1024 * 1024


class ImageValidationError(ValueError):
    """Raised when an image fails format, size, pixel, decode, or timeout bounds."""

    def __init__(self, message: str, status_code: int = 400):
        super().__init__(message)
        self.status_code = status_code


def _parse_png_dimensions(raw: bytes) -> Optional[Tuple[int, int]]:
    if len(raw) < 24 or not raw.startswith(b"\x89PNG\r\n\x1a\n"):
        return None
    if raw[12:16] != b"IHDR":
        return None
    w, h = struct.unpack(">II", raw[16:24])
    return int(w), int(h)


def _parse_jpeg_dimensions(raw: bytes) -> Optional[Tuple[int, int]]:
    if len(raw) < 4 or not raw.startswith(b"\xff\xd8\xff"):
        return None
    idx = 2
    n = len(raw)
    sof_markers = {
        0xC0, 0xC1, 0xC2, 0xC3, 0xC5, 0xC6, 0xC7,
        0xC9, 0xCA, 0xCB, 0xCD, 0xCE, 0xCF,
    }
    while idx + 3 < n:
        if raw[idx] != 0xFF:
            idx += 1
            continue
        while idx < n and raw[idx] == 0xFF:
            idx += 1
        if idx >= n:
            break
        marker = raw[idx]
        idx += 1
        if marker in (0xD8, 0xD9) or (0xD0 <= marker <= 0xD7):
            continue
        if idx + 1 >= n:
            break
        seg_len = struct.unpack(">H", raw[idx : idx + 2])[0]
        if seg_len < 2 or idx + seg_len > n:
            break
        if marker in sof_markers and seg_len >= 7 and idx + 7 <= n:
            h, w = struct.unpack(">HH", raw[idx + 3 : idx + 7])
            return int(w), int(h)
        idx += seg_len
    return None


def inspect_image_header_fast(
    raw: bytes,
    max_bytes: int = MAX_IMAGE_INPUT_BYTES,
) -> Tuple[str, int, int]:
    """Verify magic bytes and early header dimensions before full decoding."""
    if not raw:
        raise ImageValidationError("Image payload is empty.", status_code=400)
    if len(raw) > max_bytes:
        raise ImageValidationError(
            f"Image payload ({len(raw)} bytes) exceeds {max_bytes} byte limit.",
            status_code=413,
        )

    if raw.startswith(b"\x89PNG\r\n\x1a\n"):
        dims = _parse_png_dimensions(raw)
        fmt = "PNG"
    elif raw.startswith(b"\xff\xd8\xff"):
        dims = _parse_jpeg_dimensions(raw)
        fmt = "JPEG"
    else:
        raise ImageValidationError(
            "Unsupported image format: only valid PNG or JPEG images are allowed.",
            status_code=400,
        )

    if not dims:
        raise ImageValidationError(f"Malformed {fmt} header: missing image dimensions.", status_code=400)

    w, h = dims
    if w <= 0 or h <= 0:
        raise ImageValidationError("Invalid zero or negative image dimensions.", status_code=400)
    if w > MAX_IMAGE_DIMENSION_PX or h > MAX_IMAGE_DIMENSION_PX:
        raise ImageValidationError(
            f"Image dimensions ({w}×{h}) exceed {MAX_IMAGE_DIMENSION_PX}px maximum edge limit.",
            status_code=400,
        )
    if (w * h) > MAX_IMAGE_TOTAL_PIXELS:
        raise ImageValidationError(
            f"Image pixel count ({w * h}) exceeds {MAX_IMAGE_TOTAL_PIXELS} maximum pixel ceiling.",
            status_code=400,
        )
    return fmt, w, h


def _decode_normalize_in_current_process(
    raw: bytes,
    max_edge_px: Optional[int] = None,
    max_output_bytes: int = MAX_IMAGE_INPUT_BYTES,
) -> Tuple[bytes, int, int]:
    """
    Execute hardened Pillow verification + full reopened pixel decode + RGB PNG normalization.
    Promotes DecompressionBombWarning to fatal exception.
    """
    from PIL import Image

    Image.MAX_IMAGE_PIXELS = MAX_IMAGE_TOTAL_PIXELS
    warnings.simplefilter("error", Image.DecompressionBombWarning)

    inspect_image_header_fast(raw, max_bytes=max_output_bytes)

    # Pass 1: integrity verification (exhausts image stream by Pillow contract)
    with Image.open(io.BytesIO(raw)) as verify_img:
        verify_img.verify()

    # Pass 2: reopen freshly before performing full pixel decode
    with Image.open(io.BytesIO(raw)) as img:
        if img.format not in ("PNG", "JPEG"):
            raise ImageValidationError("Unsupported decoded format; only PNG and JPEG allowed.")
        w, h = img.size
        if (
            w <= 0
            or h <= 0
            or w > MAX_IMAGE_DIMENSION_PX
            or h > MAX_IMAGE_DIMENSION_PX
            or (w * h) > MAX_IMAGE_TOTAL_PIXELS
        ):
            raise ImageValidationError("Image exceeds pixel or dimension bounds.")

        img.load()
        normalized = img.convert("RGB") if img.mode != "RGB" else img.copy()

    if max_edge_px is not None and max_edge_px > 0:
        cur_w, cur_h = normalized.size
        long_edge = max(cur_w, cur_h)
        if long_edge > max_edge_px:
            scale = max_edge_px / float(long_edge)
            new_size = (max(1, round(cur_w * scale)), max(1, round(cur_h * scale)))
            normalized = normalized.resize(new_size, Image.Resampling.LANCZOS)

    out_w, out_h = normalized.size
    if (
        out_w <= 0
        or out_h <= 0
        or out_w > MAX_IMAGE_DIMENSION_PX
        or out_h > MAX_IMAGE_DIMENSION_PX
        or (out_w * out_h) > MAX_IMAGE_TOTAL_PIXELS
    ):
        raise ImageValidationError("Normalized output image exceeds dimension/pixel limits.")

    out_buf = io.BytesIO()
    normalized.save(out_buf, format="PNG", optimize=True)
    out_bytes = out_buf.getvalue()
    if len(out_bytes) > max_output_bytes:
        raise ImageValidationError(
            f"Normalized PNG ({len(out_bytes)} bytes) exceeds {max_output_bytes} byte limit.",
            status_code=413,
        )
    return out_bytes, out_w, out_h


def _create_win32_memory_job(limit_bytes: int) -> Optional[int]:
    if os.name != "nt":
        return None
    try:
        k32 = ctypes.WinDLL("kernel32", use_last_error=True)

        class IO_COUNTERS(ctypes.Structure):
            _fields_ = [
                ("ReadOperationCount", ctypes.c_uint64),
                ("WriteOperationCount", ctypes.c_uint64),
                ("OtherOperationCount", ctypes.c_uint64),
                ("ReadTransferCount", ctypes.c_uint64),
                ("WriteTransferCount", ctypes.c_uint64),
                ("OtherTransferCount", ctypes.c_uint64),
            ]

        class JOBOBJECT_BASIC_LIMIT_INFORMATION(ctypes.Structure):
            _fields_ = [
                ("PerProcessUserTimeLimit", ctypes.c_int64),
                ("PerJobUserTimeLimit", ctypes.c_int64),
                ("LimitFlags", wintypes.DWORD),
                ("MinimumWorkingSetSize", ctypes.c_size_t),
                ("MaximumWorkingSetSize", ctypes.c_size_t),
                ("ActiveProcessLimit", wintypes.DWORD),
                ("Affinity", ctypes.c_size_t),
                ("PriorityClass", wintypes.DWORD),
                ("SchedulingClass", wintypes.DWORD),
            ]

        class JOBOBJECT_EXTENDED_LIMIT_INFORMATION(ctypes.Structure):
            _fields_ = [
                ("BasicLimitInformation", JOBOBJECT_BASIC_LIMIT_INFORMATION),
                ("IoInfo", IO_COUNTERS),
                ("ProcessMemoryLimit", ctypes.c_size_t),
                ("JobMemoryLimit", ctypes.c_size_t),
                ("PeakProcessMemoryUsed", ctypes.c_size_t),
                ("PeakJobMemoryUsed", ctypes.c_size_t),
            ]

        JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE = 0x2000
        JOB_OBJECT_LIMIT_PROCESS_MEMORY = 0x0100
        JobObjectExtendedLimitInformation = 9

        job = k32.CreateJobObjectW(None, None)
        if not job:
            return None

        info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION()
        info.BasicLimitInformation.LimitFlags = (
            JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_PROCESS_MEMORY
        )
        info.ProcessMemoryLimit = ctypes.c_size_t(limit_bytes)

        ok = k32.SetInformationJobObject(
            job,
            JobObjectExtendedLimitInformation,
            ctypes.byref(info),
            ctypes.sizeof(info),
        )
        if not ok:
            k32.CloseHandle(job)
            return None
        return int(job)
    except Exception:
        return None


def _query_win32_job_peak_bytes(job_handle: Optional[int]) -> Optional[int]:
    if os.name != "nt" or not job_handle:
        return None
    try:
        k32 = ctypes.WinDLL("kernel32", use_last_error=True)

        class IO_COUNTERS(ctypes.Structure):
            _fields_ = [
                ("ReadOperationCount", ctypes.c_uint64),
                ("WriteOperationCount", ctypes.c_uint64),
                ("OtherOperationCount", ctypes.c_uint64),
                ("ReadTransferCount", ctypes.c_uint64),
                ("WriteTransferCount", ctypes.c_uint64),
                ("OtherTransferCount", ctypes.c_uint64),
            ]

        class JOBOBJECT_BASIC_LIMIT_INFORMATION(ctypes.Structure):
            _fields_ = [
                ("PerProcessUserTimeLimit", ctypes.c_int64),
                ("PerJobUserTimeLimit", ctypes.c_int64),
                ("LimitFlags", wintypes.DWORD),
                ("MinimumWorkingSetSize", ctypes.c_size_t),
                ("MaximumWorkingSetSize", ctypes.c_size_t),
                ("ActiveProcessLimit", wintypes.DWORD),
                ("Affinity", ctypes.c_size_t),
                ("PriorityClass", wintypes.DWORD),
                ("SchedulingClass", wintypes.DWORD),
            ]

        class JOBOBJECT_EXTENDED_LIMIT_INFORMATION(ctypes.Structure):
            _fields_ = [
                ("BasicLimitInformation", JOBOBJECT_BASIC_LIMIT_INFORMATION),
                ("IoInfo", IO_COUNTERS),
                ("ProcessMemoryLimit", ctypes.c_size_t),
                ("JobMemoryLimit", ctypes.c_size_t),
                ("PeakProcessMemoryUsed", ctypes.c_size_t),
                ("PeakJobMemoryUsed", ctypes.c_size_t),
            ]

        info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION()
        ret_len = wintypes.DWORD(0)
        ok = k32.QueryInformationJobObject(
            wintypes.HANDLE(job_handle),
            9,
            ctypes.byref(info),
            ctypes.sizeof(info),
            ctypes.byref(ret_len),
        )
        if ok:
            return int(info.PeakProcessMemoryUsed)
    except Exception:
        pass
    return None


def decode_and_normalize_image_isolated(
    raw: bytes,
    max_edge_px: Optional[int] = None,
    max_bytes: int = MAX_IMAGE_INPUT_BYTES,
    timeout_sec: float = DEFAULT_DECODER_TIMEOUT_SEC,
    job_memory_limit_bytes: int = DEFAULT_DECODER_JOB_MEMORY_BYTES,
) -> Dict[str, Any]:
    """
    Validate & normalize an untrusted image inside a killable isolated subprocess.
    Returns `{ normalized_bytes, width, height, peak_memory_bytes, os_job_limit_applied }`.
    """
    inspect_image_header_fast(raw, max_bytes=max_bytes)

    backend_dir = os.path.abspath(os.path.join(os.path.dirname(__file__), "..", "..", ".."))
    env = {
        **os.environ,
        "PYTHONPATH": backend_dir,
        "PYTHONUNBUFFERED": "1",
    }
    cmd = [
        sys.executable,
        "-m",
        "app.services.ai.vision_decoder",
        str(max_edge_px if max_edge_px is not None else 0),
        str(max_bytes),
    ]

    creationflags = subprocess.CREATE_NO_WINDOW if os.name == "nt" and hasattr(subprocess, "CREATE_NO_WINDOW") else 0
    job_handle = _create_win32_memory_job(job_memory_limit_bytes)
    os_job_limit_applied = False
    proc = subprocess.Popen(
        cmd,
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        cwd=backend_dir,
        env=env,
        creationflags=creationflags,
    )

    try:
        if job_handle and os.name == "nt" and hasattr(proc, "_handle"):
            try:
                k32 = ctypes.WinDLL("kernel32", use_last_error=True)
                if k32.AssignProcessToJobObject(wintypes.HANDLE(job_handle), wintypes.HANDLE(int(proc._handle))):
                    os_job_limit_applied = True
            except Exception:
                os_job_limit_applied = False

        try:
            stdout_data, stderr_data = proc.communicate(input=raw, timeout=timeout_sec)
        except subprocess.TimeoutExpired:
            proc.kill()
            proc.wait()
            raise ImageValidationError(
                f"Image decode exceeded hard {timeout_sec:.1f}s timeout and was terminated.",
                status_code=408,
            )

        peak_mem_bytes = _query_win32_job_peak_bytes(job_handle)
        if proc.returncode != 0:
            err_text = (stderr_data or b"").decode("utf-8", errors="replace").strip()
            if not err_text:
                err_text = f"Isolated decoder failed (exit code {proc.returncode})."
            code = 413 if "exceeds" in err_text.lower() and "byte" in err_text.lower() else 400
            raise ImageValidationError(err_text[:280], status_code=code)

        # Frame protocol: 4-byte big-endian JSON header length + JSON + normalized PNG bytes
        if len(stdout_data) < 4:
            raise ImageValidationError("Malformed decoder response.")
        hdr_len = struct.unpack(">I", stdout_data[:4])[0]
        if hdr_len <= 0 or 4 + hdr_len > len(stdout_data):
            raise ImageValidationError("Malformed decoder header length.")
        meta = json.loads(stdout_data[4 : 4 + hdr_len].decode("utf-8"))
        norm_bytes = stdout_data[4 + hdr_len :]
        if len(norm_bytes) > max_bytes:
            raise ImageValidationError("Normalized image exceeds byte limit.", status_code=413)

        return {
            "normalized_bytes": norm_bytes,
            "width": int(meta["width"]),
            "height": int(meta["height"]),
            "peak_memory_bytes": peak_mem_bytes or meta.get("peak_rss_bytes"),
            "os_job_limit_applied": os_job_limit_applied,
        }
    finally:
        if job_handle and os.name == "nt":
            try:
                ctypes.WinDLL("kernel32").CloseHandle(wintypes.HANDLE(job_handle))
            except Exception:
                pass


def _worker_main() -> int:
    try:
        max_edge_arg = int(sys.argv[1]) if len(sys.argv) > 1 else 0
        max_bytes_arg = int(sys.argv[2]) if len(sys.argv) > 2 else MAX_IMAGE_INPUT_BYTES
        max_edge = max_edge_arg if max_edge_arg > 0 else None
        raw = sys.stdin.buffer.read(max_bytes_arg + 1)
        if len(raw) > max_bytes_arg:
            sys.stderr.write(f"Image payload exceeds {max_bytes_arg} byte limit.\n")
            return 2

        out_bytes, w, h = _decode_normalize_in_current_process(
            raw,
            max_edge_px=max_edge,
            max_output_bytes=max_bytes_arg,
        )
        peak_rss: Optional[int] = None
        if os.name == "nt":
            try:
                class PROCESS_MEMORY_COUNTERS(ctypes.Structure):
                    _fields_ = [
                        ("cb", wintypes.DWORD),
                        ("PageFaultCount", wintypes.DWORD),
                        ("PeakWorkingSetSize", ctypes.c_size_t),
                        ("WorkingSetSize", ctypes.c_size_t),
                        ("QuotaPeakPagedPoolUsage", ctypes.c_size_t),
                        ("QuotaPagedPoolUsage", ctypes.c_size_t),
                        ("QuotaPeakNonPagedPoolUsage", ctypes.c_size_t),
                        ("QuotaNonPagedPoolUsage", ctypes.c_size_t),
                        ("PagefileUsage", ctypes.c_size_t),
                        ("PeakPagefileUsage", ctypes.c_size_t),
                    ]
                psapi = ctypes.WinDLL("psapi")
                k32 = ctypes.WinDLL("kernel32")
                pmc = PROCESS_MEMORY_COUNTERS()
                pmc.cb = ctypes.sizeof(pmc)
                if psapi.GetProcessMemoryInfo(k32.GetCurrentProcess(), ctypes.byref(pmc), pmc.cb):
                    peak_rss = int(pmc.PeakWorkingSetSize)
            except Exception:
                pass

        meta_bytes = json.dumps({
            "width": w,
            "height": h,
            "peak_rss_bytes": peak_rss,
        }).encode("utf-8")
        sys.stdout.buffer.write(struct.pack(">I", len(meta_bytes)) + meta_bytes + out_bytes)
        sys.stdout.buffer.flush()
        return 0
    except Exception as exc:
        sys.stderr.write(f"{exc}\n")
        return 1


if __name__ == "__main__":
    raise SystemExit(_worker_main())
