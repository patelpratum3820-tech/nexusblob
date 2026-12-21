"""
Hardware-Aware First-Run Setup, Hardware Intelligence, Recommendation Scoring,
and One-Time Confirmation Lifecycle Service for NEXUS.

Design guarantees:
- Uses shipped local `model_catalog.json` (never scrapes remote Ollama library APIs).
- Distinguishes dedicated discrete GPU VRAM from shared integrated GPU memory.
- Never treats unknown VRAM as 0 capacity or unlimited capacity.
- Scores models into Compatible / Limited / Not recommended using weights, quantization,
  encoder overhead, context length, runtime version compatibility, live RAM/VRAM, and disk.
- Protects download (`pull`), update (`update`), and deletion (`remove`) behind short-lived
  backend HMAC one-time tokens bound to session, action, and exact model tag.
"""
from __future__ import annotations

import hashlib
import hmac
import json
import os
from pathlib import Path
import platform
import re
import secrets
import shutil
import subprocess
import time
from typing import Any, Dict, List, Optional, Tuple

from app.core.config import BASE_DIR
from app.core.security import get_expected_session_token
from app.db.database import get_setting, set_setting
from app.services.ai.benchmarks import load_saved_benchmarks, run_local_model_benchmarks
from app.services.ai.registry import MODEL_REGISTRY, build_custom_model_spec
from app.services.resource_mgr import ResourceManager
from app.services.timeline import record_timeline_event

_CATALOG_PATH = Path(__file__).resolve().parent / "model_catalog.json"
SETUP_DISMISSED_KEY = "first_run_setup_dismissed"

_SAFE_MODEL_TAG_RE = re.compile(r"^[A-Za-z0-9._-]+(?::[A-Za-z0-9._-]+)?$")

# Backend-only per-launch HMAC signing key (NEVER exposed to renderer or Electron preload)
_CONFIRM_SIGNING_KEY = secrets.token_bytes(32)
CONFIRM_TOKEN_TTL_SEC = 90.0
_MAX_PENDING_CONFIRMS = 24
_pending_confirmations: Dict[str, Dict[str, Any]] = {}


def validate_model_tag_syntax(raw_tag: str) -> str:
    clean = (raw_tag or "").strip()
    if not clean or len(clean) > 96 or ".." in clean or "/" in clean or "\\" in clean:
        raise ValueError("Invalid model tag format.")
    if not _SAFE_MODEL_TAG_RE.match(clean):
        raise ValueError(f"Unsupported characters in model tag '{clean}'.")
    return clean


def parse_semver_tuple(version_str: Optional[str]) -> Optional[Tuple[int, int, int]]:
    if not version_str:
        return None
    m = re.search(r"(\d+)\.(\d+)(?:\.(\d+))?", str(version_str))
    if not m:
        return None
    return (int(m.group(1)), int(m.group(2)), int(m.group(3) or 0))


def check_ollama_version_compatibility(
    live_version: Optional[str],
    min_required_version: Optional[str],
) -> Tuple[bool, Optional[str]]:
    if not min_required_version:
        return True, None
    req = parse_semver_tuple(min_required_version)
    if req is None:
        return True, None
    if not live_version:
        return (
            False,
            f"Ollama runtime version unverified; model requires Ollama >= {min_required_version}.",
        )
    live = parse_semver_tuple(live_version)
    if live is None:
        return (
            False,
            f"Unrecognized Ollama version '{live_version}'; requires >= {min_required_version}.",
        )
    if live < req:
        return (
            False,
            f"Ollama v{live_version} is too old; requires Ollama >= v{min_required_version}.",
        )
    return True, None


class ConfirmationTokenStore:
    """
    Short-lived, single-use HMAC confirmation tokens bound strictly to:
    - active NEXUS session digest
    - exact operation (`pull` | `update` | `remove`)
    - exact model tag
    """

    @staticmethod
    def _session_digest() -> str:
        tok = get_expected_session_token()
        return hashlib.sha256(tok.encode("utf-8")).hexdigest()[:24]

    @staticmethod
    def _sign(nonce: str, sess: str, action: str, model_tag: str, exp: float) -> str:
        msg = f"{nonce}|{sess}|{action}|{model_tag}|{int(exp)}".encode("utf-8")
        return hmac.new(_CONFIRM_SIGNING_KEY, msg, hashlib.sha256).hexdigest()

    @classmethod
    def issue(
        cls,
        action: str,
        model_tag: str,
        metadata: Optional[Dict[str, Any]] = None,
        ttl_sec: float = CONFIRM_TOKEN_TTL_SEC,
    ) -> Dict[str, Any]:
        if action not in ("pull", "update", "remove"):
            raise ValueError(f"Unsupported confirmation action '{action}'.")
        clean_tag = validate_model_tag_syntax(model_tag)

        now = time.time()
        # Evict expired entries
        for k in list(_pending_confirmations.keys()):
            if _pending_confirmations[k]["expires_at"] <= now:
                _pending_confirmations.pop(k, None)
        while len(_pending_confirmations) >= _MAX_PENDING_CONFIRMS:
            oldest_key = next(iter(_pending_confirmations))
            _pending_confirmations.pop(oldest_key, None)

        nonce = secrets.token_hex(16)
        sess = cls._session_digest()
        exp = round(now + max(10.0, ttl_sec), 3)
        sig = cls._sign(nonce, sess, action, clean_tag, exp)
        token = f"{nonce}.{int(exp)}.{sig}"
        _pending_confirmations[nonce] = {
            "session": sess,
            "action": action,
            "model_tag": clean_tag,
            "expires_at": exp,
            "metadata": metadata or {},
        }
        return {
            "confirmation_token": token,
            "action": action,
            "model_tag": clean_tag,
            "expires_at": exp,
        }

    @classmethod
    def verify_and_consume(
        cls,
        token: Optional[str],
        expected_action: str,
        expected_model_tag: str,
    ) -> Dict[str, Any]:
        if not token or not isinstance(token, str):
            raise PermissionError("Missing valid backend confirmation token.")
        parts = token.strip().split(".")
        if len(parts) != 3:
            raise PermissionError("Malformed confirmation token.")
        nonce, exp_str, provided_sig = parts
        try:
            exp_val = float(exp_str)
        except ValueError as exc:
            raise PermissionError("Malformed confirmation token expiry.") from exc

        sess = cls._session_digest()
        clean_tag = validate_model_tag_syntax(expected_model_tag)
        expected_sig = cls._sign(nonce, sess, expected_action, clean_tag, exp_val)
        if not hmac.compare_digest(provided_sig.encode("utf-8"), expected_sig.encode("utf-8")):
            raise PermissionError("Invalid or cross-session/cross-action confirmation token signature.")

        entry = _pending_confirmations.pop(nonce, None)
        if entry is None:
            raise PermissionError("Confirmation token already used, unknown, or expired.")
        if time.time() > float(entry["expires_at"]):
            raise PermissionError("Confirmation token has expired. Please confirm again.")
        if (
            entry["session"] != sess
            or entry["action"] != expected_action
            or entry["model_tag"] != clean_tag
        ):
            raise PermissionError("Confirmation token does not match requested operation or model tag.")
        return entry


def load_shipped_catalog() -> Dict[str, Any]:
    """Load the immutable shipped model catalog JSON from disk."""
    with _CATALOG_PATH.open("r", encoding="utf-8") as fh:
        data = json.load(fh)
    if not isinstance(data, dict) or not isinstance(data.get("models"), list):
        raise ValueError("Invalid shipped model_catalog.json format.")
    return data


def get_shipped_catalog_map() -> Dict[str, Dict[str, Any]]:
    data = load_shipped_catalog()
    return {
        str(item["tag"]): dict(item)
        for item in data.get("models", [])
        if isinstance(item, dict) and item.get("tag")
    }


def _read_windows_gpu_telemetry() -> Dict[str, Any]:
    """
    Inspect CPU name + GPU adapter + dedicated VRAM cleanly without confusing integrated
    shared system memory with dedicated VRAM. Uses `nvidia-smi` (short timeout) for NVIDIA
    and discrete registry `qwMemorySize` only for dedicated GPU adapters.
    """
    cpu_name = (platform.processor() or "").strip() or f"{platform.machine()} CPU"
    gpu_name = "Unknown Display Adapter"
    gpu_type = "unknown"  # dedicated | integrated | unknown
    dedicated_vram_gb: Optional[float] = None
    shared_gpu_memory_gb: Optional[float] = None
    accel = "unknown"

    if os.name == "nt":
        try:
            import winreg

            with winreg.OpenKey(
                winreg.HKEY_LOCAL_MACHINE,
                r"HARDWARE\DESCRIPTION\System\CentralProcessor\0",
            ) as key:
                val, _ = winreg.QueryValueEx(key, "ProcessorNameString")
                if val and str(val).strip():
                    cpu_name = " ".join(str(val).strip().split())
        except Exception:
            pass

        candidates: List[Dict[str, Any]] = []
        try:
            import winreg

            base_gpu_key = r"SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}"
            with winreg.OpenKey(winreg.HKEY_LOCAL_MACHINE, base_gpu_key) as class_key:
                for idx in range(0, 8):
                    try:
                        sub_name = winreg.EnumKey(class_key, idx)
                        if not sub_name.isdigit():
                            continue
                        with winreg.OpenKey(class_key, sub_name) as dev_key:
                            desc, _ = winreg.QueryValueEx(dev_key, "DriverDesc")
                            desc_str = " ".join(str(desc).strip().split())
                            if not desc_str or "microsoft basic" in desc_str.lower():
                                continue
                            qw_mem: Optional[int] = None
                            try:
                                raw_qw, _ = winreg.QueryValueEx(dev_key, "HardwareInformation.qwMemorySize")
                                if isinstance(raw_qw, int) and raw_qw > 0:
                                    qw_mem = raw_qw
                                elif isinstance(raw_qw, (bytes, bytearray)) and len(raw_qw) >= 8:
                                    qw_mem = int.from_bytes(raw_qw[:8], "little", signed=False)
                            except OSError:
                                qw_mem = None
                            low = desc_str.lower()
                            is_discrete = any(
                                tok in low
                                for tok in ("nvidia", "geforce", "rtx", "gtx", "quadro", "radeon rx", "arc a", "arc b")
                            )
                            is_integrated = any(
                                tok in low for tok in ("intel(r) uhd", "intel uhd", "iris", "radeon(tm) graphics", "vega")
                            ) and not is_discrete
                            candidates.append({
                                "name": desc_str,
                                "is_discrete": is_discrete,
                                "is_integrated": is_integrated,
                                "qw_mem_bytes": qw_mem,
                            })
                    except OSError:
                        continue
        except Exception:
            pass

        # Prefer discrete adapter if present alongside an iGPU
        chosen = None
        for c in candidates:
            if c["is_discrete"]:
                chosen = c
                break
        if chosen is None and candidates:
            chosen = candidates[0]

        if chosen:
            gpu_name = chosen["name"]
            if chosen["is_discrete"]:
                gpu_type = "dedicated"
                accel = "possible_gpu"
                if "nvidia" in gpu_name.lower():
                    try:
                        creation = subprocess.CREATE_NO_WINDOW if hasattr(subprocess, "CREATE_NO_WINDOW") else 0
                        out = subprocess.check_output(
                            ["nvidia-smi", "--query-gpu=memory.total", "--format=csv,noheader,nounits"],
                            timeout=1.5,
                            stderr=subprocess.DEVNULL,
                            creationflags=creation,
                        ).decode("utf-8", errors="ignore").strip()
                        first_line = out.splitlines()[0].strip() if out else ""
                        if first_line.isdigit() and int(first_line) > 0:
                            dedicated_vram_gb = round(int(first_line) / 1024.0, 2)
                            accel = "verified_cuda"
                    except Exception:
                        pass
                if dedicated_vram_gb is None and chosen.get("qw_mem_bytes"):
                    gb = chosen["qw_mem_bytes"] / (1024 ** 3)
                    if 0.25 <= gb <= 256.0:
                        dedicated_vram_gb = round(gb, 2)
            elif chosen["is_integrated"]:
                gpu_type = "integrated"
                accel = "cpu_only"
                # Integrated adapters share host system RAM (Windows DXGI shares up to ~half of system RAM);
                # never conflate this shared budget with dedicated VRAM.
                dedicated_vram_gb = None
            else:
                gpu_type = "unknown"
                accel = "unknown"

    return {
        "cpu_name": cpu_name,
        "gpu_name": gpu_name,
        "gpu_type": gpu_type,
        "dedicated_vram_gb": dedicated_vram_gb,
        "shared_gpu_memory_gb": shared_gpu_memory_gb,
        "gpu_acceleration_available": accel,
    }


def detect_live_host_hardware(resource_mgr: Optional[ResourceManager] = None) -> Dict[str, Any]:
    """Read live host CPU, RAM, disk, OS, dedicated VRAM, and shared GPU memory safely."""
    rm = resource_mgr or ResourceManager.get_instance()
    metrics = rm.sample_metrics()
    hw = _read_windows_gpu_telemetry()

    disk_root = Path(BASE_DIR.anchor or str(BASE_DIR))
    disk_free_gb: Optional[float] = None
    disk_total_gb: Optional[float] = None
    try:
        usage = shutil.disk_usage(str(disk_root))
        disk_free_gb = round(usage.free / (1024 ** 3), 1)
        disk_total_gb = round(usage.total / (1024 ** 3), 1)
    except Exception:
        pass

    ram_total_gb = metrics.get("ram_total_gb") if isinstance(metrics, dict) else None
    ram_available_gb = metrics.get("ram_available_gb") if isinstance(metrics, dict) else None

    if hw["gpu_type"] == "integrated" and isinstance(ram_total_gb, (int, float)) and ram_total_gb > 0:
        hw["shared_gpu_memory_gb"] = round(float(ram_total_gb) * 0.5, 2)

    unknown_fields: List[str] = []
    if ram_total_gb is None:
        unknown_fields.append("ram_total_gb")
    if ram_available_gb is None:
        unknown_fields.append("ram_available_gb")
    if disk_free_gb is None:
        unknown_fields.append("disk_free_gb")
    if hw["gpu_type"] == "dedicated" and hw["dedicated_vram_gb"] is None:
        unknown_fields.append("dedicated_vram_gb")
    elif hw["gpu_type"] == "unknown":
        unknown_fields.extend(["gpu_type", "dedicated_vram_gb"])

    if not unknown_fields:
        confidence = "high"
    elif "ram_total_gb" in unknown_fields or "ram_available_gb" in unknown_fields:
        confidence = "unavailable"
    else:
        confidence = "partial"

    tier_info = ResourceManager.detect_hardware_tier(ram_total_gb, ram_available_gb)
    return {
        "os_version": f"{platform.system()} {platform.release()} (Build {platform.version()})",
        "cpu_arch": platform.machine() or "x86_64",
        "cpu_name": hw["cpu_name"],
        "cpu_threads": os.cpu_count() or 1,
        "gpu_name": hw["gpu_name"],
        "gpu_type": hw["gpu_type"],
        "has_dedicated_gpu": hw["gpu_type"] == "dedicated",
        "dedicated_vram_gb": hw["dedicated_vram_gb"],
        "shared_gpu_memory_gb": hw["shared_gpu_memory_gb"],
        "gpu_acceleration_available": hw["gpu_acceleration_available"],
        "detection_confidence": confidence,
        "unknown_fields": unknown_fields,
        "ram_total_gb": ram_total_gb,
        "ram_available_gb": ram_available_gb,
        "disk_drive": str(disk_root),
        "disk_free_gb": disk_free_gb,
        "disk_total_gb": disk_total_gb,
        "hardware_tier": tier_info["hardware_tier"],
        "hardware_tier_label": tier_info["hardware_tier_label"],
    }


def build_provider_hardware_payload(**extra_fields: Any) -> Dict[str, Any]:
    """Shared hardware diagnostics builder for Ollama, Embedded, and Mock providers."""
    live = detect_live_host_hardware()
    ram_total = float(live.get("ram_total_gb") or 0.0)
    vram = live.get("dedicated_vram_gb")
    has_gpu = bool(live.get("has_dedicated_gpu"))
    if isinstance(vram, (int, float)) and vram >= 10.0:
        safe_param = "11B"
    elif ram_total >= 24.0 or (isinstance(vram, (int, float)) and vram >= 6.0):
        safe_param = "7B"
    elif ram_total >= 12.0:
        safe_param = "3B-4B"
    else:
        safe_param = "1.5B"
    payload: Dict[str, Any] = {
        "has_nvidia_gpu": "nvidia" in str(live.get("gpu_name", "")).lower(),
        "has_dedicated_gpu": has_gpu,
        "gpu_name": live.get("gpu_name", "Unknown Display Adapter"),
        "gpu_type": live.get("gpu_type", "unknown"),
        "vram_gb": vram,  # Remains None when integrated/unknown; never treated as 0/unlimited capacity
        "dedicated_vram_gb": vram,
        "shared_gpu_memory_gb": live.get("shared_gpu_memory_gb"),
        "gpu_acceleration_available": live.get("gpu_acceleration_available", "unknown"),
        "detection_confidence": live.get("detection_confidence", "partial"),
        "unknown_fields": live.get("unknown_fields", []),
        "cpu_arch": live.get("cpu_arch", "x86_64"),
        "cpu_name": live.get("cpu_name", ""),
        "cpu_threads": live.get("cpu_threads", 1),
        "ram_total_gb": live.get("ram_total_gb"),
        "ram_available_gb": live.get("ram_available_gb"),
        "disk_free_gb": live.get("disk_free_gb"),
        "recommended_execution_device": (
            f"GPU Offload ({vram} GB Dedicated VRAM)"
            if has_gpu and vram is not None
            else "CPU / Shared System Memory"
        ),
        "safe_max_model_param_b": safe_param,
        "concurrency_policy": "Single resident model only (Never concurrent heavy loads)",
    }
    payload.update(extra_fields)
    return payload


def classify_model_fit(
    entry: Dict[str, Any],
    host: Dict[str, Any],
    ollama_version: Optional[str] = None,
    version_check_required: bool = True,
) -> Dict[str, Any]:
    """
    Score model compatibility (`compatible` | `limited` | `not_recommended`) using:
    - weights & quantization
    - vision encoder overhead + image buffer estimate
    - runtime KV cache overhead (bounded context `runtime_num_ctx`)
    - dedicated VRAM vs shared/CPU system RAM (unknown VRAM falls back conservatively to RAM)
    - storage free headroom & minimum Ollama runtime version
    Never fabricates or promises exact inference tok/s.
    """
    ram_total = host.get("ram_total_gb")
    ram_avail = host.get("ram_available_gb")
    disk_free = host.get("disk_free_gb")
    vram_dedicated = host.get("dedicated_vram_gb")
    gpu_type = host.get("gpu_type", "unknown")

    size_gb = float(entry.get("size_gb") or 1.0)
    supports_vision = bool(entry.get("supports_vision", False))
    encoder_overhead = float(entry.get("vision_encoder_overhead_gb") or (0.6 if supports_vision else 0.0))
    runtime_ctx = int(entry.get("runtime_num_ctx") or 4096)
    kv_overhead = round(max(0.25, (runtime_ctx / 4096.0) * (0.45 if supports_vision else 0.3)), 2)
    estimated_runtime_gb = round(size_gb + encoder_overhead + kv_overhead, 2)
    min_free_ram = float(entry.get("min_ram_gb") or 2.0)
    rec_sys_ram = float(entry.get("recommended_system_ram_gb") or 8.0)
    required_disk_gb = round(size_gb * 1.5 + 2.0, 1)

    min_ver = entry.get("min_ollama_version")
    ver_ok, ver_reason = check_ollama_version_compatibility(ollama_version, min_ver)
    if version_check_required and min_ver and ollama_version is not None and not ver_ok:
        return {
            "fit_status": "not_recommended",
            "fit_label": "Not recommended",
            "fit_reason": ver_reason,
            "fits_hardware": False,
            "version_compatible": False,
            "estimated_runtime_gb": estimated_runtime_gb,
        }

    if disk_free is not None and float(disk_free) < required_disk_gb and not entry.get("is_installed"):
        return {
            "fit_status": "not_recommended",
            "fit_label": "Not recommended",
            "fit_reason": f"Needs ~{required_disk_gb} GB free disk ({disk_free} GB free).",
            "fits_hardware": False,
            "version_compatible": ver_ok,
            "estimated_runtime_gb": estimated_runtime_gb,
        }

    # Evaluate GPU offload vs conservative CPU/shared RAM budget (never assume unknown VRAM = unlimited or 0 capacity)
    can_fit_vram = (
        gpu_type == "dedicated"
        and isinstance(vram_dedicated, (int, float))
        and float(vram_dedicated) >= estimated_runtime_gb
    )

    if ram_total is None or ram_avail is None:
        return {
            "fit_status": "limited",
            "fit_label": "Limited",
            "fit_reason": f"RAM telemetry unavailable (~{estimated_runtime_gb} GB est. memory); verify headroom before loading.",
            "fits_hardware": True,
            "version_compatible": ver_ok,
            "estimated_runtime_gb": estimated_runtime_gb,
        }

    tot_ram_f = float(ram_total)
    avail_ram_f = float(ram_avail)

    if not can_fit_vram and tot_ram_f < (rec_sys_ram - 1.5):
        return {
            "fit_status": "not_recommended",
            "fit_label": "Not recommended",
            "fit_reason": (
                f"Estimated {estimated_runtime_gb:.1f} GB runtime memory (weights + encoder + ctx {runtime_ctx}) "
                f"exceeds safe envelope for {tot_ram_f:.1f} GB system RAM without dedicated VRAM."
            ),
            "fits_hardware": False,
            "version_compatible": ver_ok,
            "estimated_runtime_gb": estimated_runtime_gb,
        }

    if can_fit_vram and avail_ram_f >= min_free_ram:
        return {
            "fit_status": "compatible",
            "fit_label": "Compatible",
            "fit_reason": (
                f"Fits dedicated {vram_dedicated:.1f} GB VRAM (~{estimated_runtime_gb:.1f} GB runtime est.) "
                f"with {avail_ram_f:.1f} GB free host RAM."
            ),
            "fits_hardware": True,
            "version_compatible": ver_ok,
            "estimated_runtime_gb": estimated_runtime_gb,
        }

    # CPU / shared-memory path
    limitations = entry.get("limitations") or ""
    if avail_ram_f < max(min_free_ram, estimated_runtime_gb * 0.65):
        return {
            "fit_status": "limited",
            "fit_label": "Limited",
            "fit_reason": (
                f"Shared/CPU runtime (~{estimated_runtime_gb:.1f} GB est.) while {avail_ram_f:.1f} GB RAM is free right now; "
                f"close other apps or unload active model first. {limitations}".strip()
            ),
            "fits_hardware": True,
            "version_compatible": ver_ok,
            "estimated_runtime_gb": estimated_runtime_gb,
        }

    if supports_vision and gpu_type != "dedicated":
        return {
            "fit_status": "limited" if size_gb >= 2.5 else "compatible",
            "fit_label": "Limited" if size_gb >= 2.5 else "Compatible",
            "fit_reason": (
                f"Runs via shared RAM / CPU ({avail_ram_f:.1f} GB free; ~{estimated_runtime_gb:.1f} GB est., "
                f"ctx {runtime_ctx}). {limitations}".strip()
            ),
            "fits_hardware": True,
            "version_compatible": ver_ok,
            "estimated_runtime_gb": estimated_runtime_gb,
        }

    return {
        "fit_status": "compatible",
        "fit_label": "Compatible",
        "fit_reason": f"Within {tot_ram_f:.1f} GB host RAM ({avail_ram_f:.1f} GB free; ~{estimated_runtime_gb:.1f} GB est.).",
        "fits_hardware": True,
        "version_compatible": ver_ok,
        "estimated_runtime_gb": estimated_runtime_gb,
    }


def is_setup_dismissed() -> bool:
    return (get_setting(SETUP_DISMISSED_KEY) or "").strip().lower() in ("1", "true", "yes")


def set_setup_dismissed(dismissed: bool) -> bool:
    set_setting(SETUP_DISMISSED_KEY, "true" if dismissed else "false")
    return dismissed


async def get_hardware_setup_status(
    provider: Any,
    resource_mgr: Optional[ResourceManager] = None,
) -> Dict[str, Any]:
    """Build hardware profile, installed state, provenance/language notices, and model fit scores."""
    rm = resource_mgr or ResourceManager.get_instance()
    host = detect_live_host_hardware(rm)
    catalog_data = load_shipped_catalog()
    benchmarks = load_saved_benchmarks()

    installed_map: Dict[str, Dict[str, Any]] = {}
    ollama_available = False
    ollama_version: Optional[str] = None
    try:
        cat = await provider.get_catalog_status()
        ollama_version = cat.get("ollama_version")
        for m in cat.get("models", []):
            if isinstance(m, dict) and m.get("name") and m.get("is_installed"):
                installed_map[m["name"]] = m
        ollama_available = any(
            m.get("provider") == "ollama" and m.get("is_installed") for m in installed_map.values()
        )
        if not ollama_available:
            ollama_available = bool(await provider.is_available())
        if ollama_available and not ollama_version and hasattr(provider, "get_version"):
            ollama_version = await provider.get_version()
    except Exception:
        pass

    enriched_models: List[Dict[str, Any]] = []
    installed_chat_count = 0
    for item in catalog_data.get("models", []):
        tag = item["tag"]
        inst = installed_map.get(tag)
        is_inst = inst is not None
        fit = classify_model_fit(
            {**item, "is_installed": is_inst},
            host,
            ollama_version=ollama_version,
            version_check_required=bool(ollama_available),
        )
        if is_inst and item.get("is_chat_allowed"):
            installed_chat_count += 1
        bmark = benchmarks.get(tag)
        measured_tps = (
            bmark.get("tokens_per_second")
            if isinstance(bmark, dict) and bmark.get("status") == "ok" and not bmark.get("is_mock")
            else None
        )
        enriched_models.append({
            **item,
            **fit,
            "is_installed": is_inst,
            "installed_size_gb": inst.get("size_gb") if inst else None,
            "installed_digest": inst.get("digest") if inst else None,
            "quantization": inst.get("quantization_level") or item.get("quantization", "") if inst else item.get("quantization", ""),
            "measured_tokens_per_second": measured_tps,
            "benchmarked_at": bmark.get("benchmarked_at") if isinstance(bmark, dict) else None,
        })

    # Include user-installed custom models (e.g. Ollama custom vision tags) not in shipped catalog
    catalog_tags = {item["tag"] for item in catalog_data.get("models", [])}
    for tag, inst in installed_map.items():
        if tag in catalog_tags:
            continue
        custom_entry = {
            "tag": tag,
            "display_name": inst.get("display_name") or tag,
            "size_gb": float(inst.get("size_gb") or 1.5),
            "min_ram_gb": float(inst.get("min_ram_gb") or 2.0),
            "recommended_system_ram_gb": 16.0 if (inst.get("size_gb") or 0) >= 2.5 else 8.0,
            "role": inst.get("role", "custom_local"),
            "role_label": inst.get("role_label", "Custom Local Model"),
            "license": "User-Installed Local Weights",
            "license_provenance_status": "custom",
            "license_summary": "Manually installed local model outside shipped NEXUS catalog.",
            "is_chat_allowed": bool(inst.get("is_chat_allowed", True)),
            "requires_confirmation": bool(inst.get("requires_confirmation", False)),
            "supports_vision": bool(inst.get("supports_vision", False)),
            "vision_verification_status": inst.get("vision_verification_status", "not_applicable"),
            "quantization": inst.get("quantization_level", ""),
            "runtime_num_ctx": int(inst.get("runtime_num_ctx") or 4096),
            "capabilities": list(inst.get("capabilities") or []),
            "is_installed": True,
            "installed_size_gb": inst.get("size_gb"),
            "installed_digest": inst.get("digest"),
        }
        fit = classify_model_fit(custom_entry, host, ollama_version=ollama_version, version_check_required=False)
        enriched_models.append({**custom_entry, **fit})

    dismissed = is_setup_dismissed()
    needs_first_run_setup = (installed_chat_count == 0) and not dismissed

    return {
        "catalog_version": catalog_data.get("catalog_version", "1.0.0"),
        "catalog_source": catalog_data.get("source", "shipped_local_catalog"),
        "host": host,
        "ollama_available": ollama_available,
        "ollama_version": ollama_version,
        "installed_chat_count": installed_chat_count,
        "setup_dismissed": dismissed,
        "needs_first_run_setup": needs_first_run_setup,
        "models": enriched_models,
    }


async def issue_model_lifecycle_intent(
    action: str,
    model_tag: str,
    provider: Any,
    resource_mgr: Optional[ResourceManager] = None,
) -> Dict[str, Any]:
    """
    Validate requested download/update/remove target and issue a single-use, session-bound
    HMAC confirmation token along with explicit disclosure details for UI rendering.
    """
    clean_tag = validate_model_tag_syntax(model_tag)
    catalog_map = get_shipped_catalog_map()
    rm = resource_mgr or ResourceManager.get_instance()
    host = detect_live_host_hardware(rm)
    ollama_ver = await provider.get_version() if hasattr(provider, "get_version") else None
    installed_list = await provider.list_models()
    installed_map = {m.get("name"): m for m in installed_list if isinstance(m, dict) and m.get("name")}

    entry = catalog_map.get(clean_tag)
    inst = installed_map.get(clean_tag)

    if action == "pull":
        if not entry:
            raise ValueError(f"Model '{clean_tag}' is not in the shipped NEXUS model catalog.")
        ver_ok, ver_err = check_ollama_version_compatibility(ollama_ver, entry.get("min_ollama_version"))
        if not ver_ok:
            raise ValueError(ver_err or "Incompatible Ollama runtime version.")
        warning = (
            f"Download {entry.get('display_name')} ({entry.get('size_gb')} GB). "
            f"License: {entry.get('license')}. {entry.get('license_summary', '')}"
        ).strip()
        tok = ConfirmationTokenStore.issue("pull", clean_tag, {"license": entry.get("license")})
        return {
            **tok,
            "license": entry.get("license"),
            "license_provenance_status": entry.get("license_provenance_status", "verified"),
            "size_gb": entry.get("size_gb"),
            "warning_summary": warning,
            "host_ram_available_gb": host.get("ram_available_gb"),
        }

    if action == "update":
        if not inst:
            raise ValueError(f"Model '{clean_tag}' is not currently installed.")
        if entry:
            ver_ok, ver_err = check_ollama_version_compatibility(ollama_ver, entry.get("min_ollama_version"))
            if not ver_ok:
                raise ValueError(ver_err or "Incompatible Ollama runtime version for update.")
        cur_digest = (inst.get("digest") or "unknown")[:16]
        warning = (
            f"Updating existing tag '{clean_tag}' (current digest: {cur_digest}, size: {inst.get('size_gb')} GB) "
            "pulls from local Ollama and may replace local model weights for that tag."
        )
        tok = ConfirmationTokenStore.issue("update", clean_tag, {"current_digest": inst.get("digest")})
        return {
            **tok,
            "current_digest": inst.get("digest"),
            "current_size_gb": inst.get("size_gb"),
            "warning_summary": warning,
        }

    if action == "remove":
        if not inst:
            raise ValueError(f"Model '{clean_tag}' is not currently installed.")
        warning = (
            f"Permanently delete local model '{clean_tag}' ({inst.get('size_gb')} GB) via Ollama. "
            "Blocked if resident or externally active in Ollama /api/ps."
        )
        tok = ConfirmationTokenStore.issue("remove", clean_tag, {"size_gb": inst.get("size_gb")})
        return {
            **tok,
            "size_gb": inst.get("size_gb"),
            "warning_summary": warning,
        }

    raise ValueError(f"Unsupported lifecycle action '{action}'.")


async def pull_and_benchmark_catalog_model(
    model_tag: str,
    confirm_license: bool,
    confirmation_token: Optional[str],
    run_benchmark: bool,
    provider: Any,
    factory: Any,
    resource_mgr: Optional[ResourceManager] = None,
) -> Dict[str, Any]:
    """
    Validate shipped catalog tag, version gate, storage headroom, and single-use HMAC confirmation
    token, then pull locally via `OllamaAIProvider` inside atomic coordinator lease.
    """
    clean_tag = validate_model_tag_syntax(model_tag)
    if not confirm_license:
        raise ValueError("Please acknowledge the model's license terms before downloading.")

    catalog_map = get_shipped_catalog_map()
    entry = catalog_map.get(clean_tag)
    if not entry:
        raise ValueError(f"Model '{clean_tag}' is not in the shipped NEXUS model catalog.")

    ConfirmationTokenStore.verify_and_consume(confirmation_token, "pull", clean_tag)

    rm = resource_mgr or ResourceManager.get_instance()
    host = detect_live_host_hardware(rm)
    disk_free = host.get("disk_free_gb")
    required_disk_gb = round(float(entry.get("size_gb") or 1.0) * 1.5 + 2.0, 1)
    if disk_free is not None and disk_free < required_disk_gb:
        raise ValueError(
            f"Not enough free disk space on {host.get('disk_drive')}: "
            f"{disk_free} GB free, need at least {required_disk_gb} GB to pull safely."
        )

    ollama_prov = factory.ollama_provider
    async with factory.coordinator.lease(ollama_prov.provider_id, clean_tag, operation="pull", allow_nested=True):
        live_ver = await ollama_prov.get_version()
        ver_ok, ver_err = check_ollama_version_compatibility(live_ver, entry.get("min_ollama_version"))
        if not ver_ok:
            raise ValueError(ver_err or "Ollama runtime version does not support this model.")

        pull_result = await ollama_prov.pull_model(clean_tag)

    record_timeline_event(
        event_type="model_setup",
        action="pull_model",
        target=f"{clean_tag} ({entry.get('license', 'open')})",
        result=f"Pulled locally ({entry.get('size_gb')} GB)",
        undoable=False,
    )

    benchmark_result: Optional[Dict[str, Any]] = None
    if run_benchmark and entry.get("is_chat_allowed") and not entry.get("supports_vision"):
        try:
            benchmark_result = await run_local_model_benchmarks(provider, rm, model_names=[clean_tag])
        except Exception as exc:
            benchmark_result = {"error": str(exc)}

    set_setup_dismissed(True)
    return {
        "pulled": True,
        "model": clean_tag,
        "license": entry.get("license"),
        "pull_status": pull_result,
        "benchmark": benchmark_result,
    }


async def update_installed_model(
    model_tag: str,
    confirm_overwrite: bool,
    confirmation_token: Optional[str],
    factory: Any,
    resource_mgr: Optional[ResourceManager] = None,
) -> Dict[str, Any]:
    """Update an installed model tag after explicit weight-replacement confirmation and lease lock."""
    clean_tag = validate_model_tag_syntax(model_tag)
    if not confirm_overwrite:
        raise ValueError("Explicit confirmation that updating replaces weights for this tag is required.")

    ConfirmationTokenStore.verify_and_consume(confirmation_token, "update", clean_tag)
    catalog_entry = get_shipped_catalog_map().get(clean_tag)

    ollama_prov = factory.ollama_provider
    async with factory.coordinator.lease(ollama_prov.provider_id, clean_tag, operation="update", allow_nested=True):
        if catalog_entry:
            live_ver = await ollama_prov.get_version()
            ver_ok, ver_err = check_ollama_version_compatibility(live_ver, catalog_entry.get("min_ollama_version"))
            if not ver_ok:
                raise ValueError(ver_err or "Ollama runtime version does not support updating this model.")

        installed = {m.get("name"): m for m in await ollama_prov.list_models()}
        if clean_tag not in installed:
            raise ValueError(f"Model '{clean_tag}' is not installed locally.")

        pull_res = await ollama_prov.pull_model(clean_tag, allow_custom_installed=True)

    record_timeline_event(
        event_type="model_setup",
        action="update_model",
        target=clean_tag,
        result="Updated local tag weights via Ollama",
        undoable=False,
    )
    return {
        "updated": True,
        "model": clean_tag,
        "pull_status": pull_res,
    }


async def remove_installed_model(
    model_tag: str,
    confirm_tag: str,
    confirm_delete: bool,
    confirmation_token: Optional[str],
    factory: Any,
) -> Dict[str, Any]:
    """
    Safely delete an exact Ollama model tag:
    - Requires matching `confirm_tag`, `confirm_delete=True`, and single-use HMAC confirmation token.
    - Refuses (`RuntimeError` -> 409) if resident in `/api/ps` or if `/api/ps` inspection fails closed.
    """
    clean_tag = validate_model_tag_syntax(model_tag)
    if not confirm_delete:
        raise ValueError("Explicit deletion confirmation checkbox required.")
    if (confirm_tag or "").strip() != clean_tag:
        raise ValueError(f"Confirmation tag mismatch: enter '{clean_tag}' exactly to confirm deletion.")

    ConfirmationTokenStore.verify_and_consume(confirmation_token, "remove", clean_tag)

    ollama_prov = factory.ollama_provider
    async with factory.coordinator.lease(ollama_prov.provider_id, clean_tag, operation="delete", allow_nested=True):
        del_res = await ollama_prov.delete_model(clean_tag)

    # Clear any task assignments referencing the removed tag without touching other slots
    try:
        from app.services.ai.benchmarks import load_task_assignments, save_task_assignments

        cfg = load_task_assignments()
        assigns = dict(cfg.get("assignments") or {})
        changed = False
        for k, v in list(assigns.items()):
            if v == clean_tag:
                del assigns[k]
                changed = True
        if changed:
            save_task_assignments({**cfg, "assignments": assigns})
    except Exception:
        pass

    record_timeline_event(
        event_type="model_setup",
        action="remove_model",
        target=clean_tag,
        result="Removed local model tag cleanly",
        undoable=False,
    )
    return {
        "removed": True,
        "model": clean_tag,
        "delete_status": del_res,
    }
