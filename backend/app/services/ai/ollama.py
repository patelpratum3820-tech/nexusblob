"""
Ollama AI Provider for NEXUS.
Phase 2.4: Safe Multi-Model Integration, Concurrency Lock, Ownership Isolation & Streaming.

Strict constraints:
- Localhost only (http://127.0.0.1:11434).
- Chat allowlist enforced on backend via MODEL_REGISTRY (never trusts frontend alone).
- Phi-4-mini restricted: requires explicit confirmation and >= 4.0 GB available RAM.
- Nomic embeddings blocked from chat inference.
- Single active NEXUS-managed chat model at a time; model switching blocked during active generation.
- Model ownership: track pre-existing models in /api/ps before inference; never unload externally owned models.
- Never launch, stop, restart, or terminate Ollama or its child processes.
- Never log prompt or response contents to console, telemetry, or disk.
- Clean upstream cancellation via socket closure on client disconnect.
"""
import asyncio
import base64
import json
import os
import re
import time
from pathlib import Path
from typing import Any, AsyncGenerator, Callable, Dict, List, Optional, Set, Tuple


def _downscale_vision_image_in_memory(image_bytes: bytes, max_long_edge: int = 1024) -> bytes:
    """
    Downscale oversized capture PNGs strictly in RAM before base64 encoding so
    CPU-only vision models (e.g. qwen3-vl:2b) don't spend minutes on 2000+ visual tokens.
    Falls back cleanly to original bytes if Pillow is unavailable or image already fits.
    """
    if not image_bytes:
        return image_bytes
    try:
        import io
        from PIL import Image
        with Image.open(io.BytesIO(image_bytes)) as img:
            w, h = img.size
            if max(w, h) <= max_long_edge:
                return image_bytes
            img.thumbnail((max_long_edge, max_long_edge))
            buf = io.BytesIO()
            img.convert("RGB").save(buf, format="JPEG", quality=85, optimize=True)
            out = buf.getvalue()
            return out if out and len(out) < len(image_bytes) else image_bytes
    except Exception:
        return image_bytes


def _managed_model_state_path() -> Path:
    custom = (os.environ.get("NEXUS_MANAGED_MODEL_STATE_PATH") or "").strip()
    if custom:
        return Path(custom)
    return Path(__file__).resolve().parents[3] / "data" / "nexus_managed_model.json"


def _read_persisted_managed_model() -> Optional[str]:
    path = _managed_model_state_path()
    try:
        if not path.is_file():
            return None
        data = json.loads(path.read_text(encoding="utf-8"))
        model = str(data.get("model") or "").strip()
        return model or None
    except Exception:
        return None


def _write_persisted_managed_model(model_name: Optional[str]) -> None:
    path = _managed_model_state_path()
    try:
        if not model_name:
            if path.is_file():
                path.unlink()
            return
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(
            json.dumps({"model": str(model_name).strip(), "updated_at": time.time()}),
            encoding="utf-8",
        )
    except Exception:
        pass
import httpcore
import httpx
from app.services.ai.base import BaseAIProvider
from app.services.ai.coordinator import SharedGenerationCoordinator
from app.services.ai.process_inspector import OllamaProcessInspector
from app.services.ai.registry import (
    DEFAULT_CHAT_MODEL,
    MODEL_REGISTRY,
    ConfirmationRequiredError,
    ModelSpec,
    build_custom_model_spec,
    inject_system_prompt,
    inject_vision_system_prompt,
    validate_chat_model,
    validate_vision_model,
)

OLLAMA_HOST = "127.0.0.1"
OLLAMA_PORT = 11434
OLLAMA_BASE_URL = f"http://{OLLAMA_HOST}:{OLLAMA_PORT}"

# Preserved Phase 2.3 constant for backward compatibility
PHASE_2_3_ALLOWED_MODEL = DEFAULT_CHAT_MODEL

# Synchronized architecture role map
TAG_TO_ROLE_MAP = {tag: spec.role for tag, spec in MODEL_REGISTRY.items()}


class OwnershipInspectionError(RuntimeError):
    """Raised when Ollama /api/ps residency inspection fails and model ownership cannot be verified."""
    pass


class PreSendCancelledError(RuntimeError):
    """Raised when an upstream request was aborted BEFORE transmitting bytes to Ollama."""
    pass


class UpstreamCancellationConfirmedError(RuntimeError):
    """Raised when upstream inference termination is authoritatively confirmed."""
    pass


class EmptyVisionReplyError(ValueError):
    """Raised after confirmed upstream completion when the model outputs empty text."""
    pass
    pass


class _SocketBindingBackend(httpcore.AsyncNetworkBackend):
    """Wrap httpcore TCP connect to capture socket loopback tuple before sending HTTP bytes."""

    def __init__(
        self,
        inner: httpcore.AsyncNetworkBackend,
        on_connected: Callable[[str, int, str, int], None],
    ):
        self._inner = inner
        self._on_connected = on_connected

    async def connect_tcp(
        self,
        host: str,
        port: int,
        timeout: Optional[float] = None,
        local_address: Optional[str] = None,
        socket_options: Any = None,
    ) -> httpcore.AsyncNetworkStream:
        stream = await self._inner.connect_tcp(
            host,
            port,
            timeout=timeout,
            local_address=local_address,
            socket_options=socket_options,
        )
        sock = stream.get_extra_info("socket")
        if sock is not None:
            try:
                local_ip, local_port = sock.getsockname()[:2]
                remote_ip, remote_port = sock.getpeername()[:2]
                self._on_connected(str(local_ip), int(local_port), str(remote_ip), int(remote_port))
            except Exception:
                pass
        return stream

    async def connect_unix_socket(
        self,
        path: str,
        timeout: Optional[float] = None,
        socket_options: Any = None,
    ) -> httpcore.AsyncNetworkStream:
        return await self._inner.connect_unix_socket(
            path, timeout=timeout, socket_options=socket_options
        )

    async def sleep(self, seconds: float) -> None:
        await self._inner.sleep(seconds)


class OllamaAIProvider(BaseAIProvider):
    def __init__(
        self,
        base_url: str = OLLAMA_BASE_URL,
        timeout_sec: float = 2.0,
        coordinator: Optional[SharedGenerationCoordinator] = None,
    ):
        # Strict security constraint: must always be localhost
        if "127.0.0.1" not in base_url and "localhost" not in base_url:
            raise ValueError(f"Security violation: Ollama endpoint must be localhost (127.0.0.1), got {base_url}")
        self.base_url = base_url
        self.timeout_sec = timeout_sec
        self._cached_version: Optional[str] = None
        self._last_available: Optional[bool] = None

        # Ownership & selection tracking
        self._ownership_initialized: bool = False
        self._pre_existing_models: Set[str] = set()
        self._nexus_managed_model: Optional[str] = None
        self._selected_model: str = DEFAULT_CHAT_MODEL

        # Shared cross-provider generation/model-management coordinator
        self._coordinator = coordinator or SharedGenerationCoordinator()
        self._generation_lock = self._coordinator.lock

    @property
    def provider_id(self) -> str:
        return "ollama"

    @property
    def display_name(self) -> str:
        ver = self._cached_version or "local"
        return f"Ollama Local Engine (v{ver})"

    @property
    def loaded_model(self) -> Optional[str]:
        return self._nexus_managed_model

    @property
    def selected_model(self) -> str:
        return self._selected_model

    @property
    def is_nexus_managed(self) -> bool:
        return self._nexus_managed_model is not None

    @property
    def _is_generating(self) -> bool:
        return self._coordinator.is_locked

    @_is_generating.setter
    def _is_generating(self, value: bool) -> None:
        self._coordinator._is_active = bool(value)
        if value and not self._coordinator._active_provider_id:
            self._coordinator._active_provider_id = self.provider_id

    @property
    def _active_generation_model(self) -> Optional[str]:
        return self._coordinator.active_model

    @_active_generation_model.setter
    def _active_generation_model(self, value: Optional[str]) -> None:
        self._coordinator._active_model = value

    @property
    def is_generating(self) -> bool:
        return self._coordinator.is_locked

    @property
    def active_generation_model(self) -> Optional[str]:
        return self._coordinator.active_model

    async def _acquire_generation_lock(self, target_model: str) -> None:
        """Acquire the shared cross-provider generation lock."""
        await self._coordinator.acquire(self.provider_id, target_model)

    def _release_generation_lock(self) -> None:
        """Safely release the shared cross-provider generation lock."""
        self._coordinator.release()

    async def _get_local_response(self, path: str) -> httpx.Response:
        """Issue an async non-proxied GET request against local Ollama loopback."""
        async with httpx.AsyncClient(
            timeout=self.timeout_sec,
            trust_env=False,
            headers={"User-Agent": "NEXUS-Core/1.0"},
        ) as client:
            return await client.get(f"{self.base_url}{path}")

    async def is_available(self) -> bool:
        """
        Safely inspects if the local Ollama daemon is reachable on 127.0.0.1:11434.
        Never starts, restarts, or terminates Ollama.
        """
        try:
            response = await self._get_local_response("/api/version")
            if response.status_code == 200:
                data = response.json()
                self._cached_version = data.get("version", "unknown")
                self._last_available = True
                return True
            self._last_available = False
            self._cached_version = None
        except (httpx.HTTPError, json.JSONDecodeError, ValueError, OSError):
            self._last_available = False
            self._cached_version = None
        except Exception:
            self._last_available = False
            self._cached_version = None
        return False

    async def get_version(self) -> Optional[str]:
        if not self._cached_version:
            await self.is_available()
        return self._cached_version

    async def detect_hardware(self) -> Dict[str, Any]:
        """Detect live local hardware profile and Ollama integration status."""
        from app.services.ai.setup import build_provider_hardware_payload

        avail = await self.is_available()
        return build_provider_hardware_payload(
            ollama_available=avail,
            ollama_version=self._cached_version,
            ollama_endpoint=self.base_url,
            provider_type="ollama",
            phase="2.4-multimodel",
        )

    async def _fetch_model_show_capabilities(self, tag: str) -> Optional[List[str]]:
        """Query local /api/show capability metadata (primary source for custom vision support)."""
        try:
            async with httpx.AsyncClient(
                timeout=2.5,
                trust_env=False,
                headers={"User-Agent": "NEXUS-Core/1.0"},
            ) as client:
                resp = await client.post(f"{self.base_url}/api/show", json={"name": tag})
                if resp.status_code != 200:
                    return None
                data = resp.json()
                caps = data.get("capabilities")
                if isinstance(caps, list):
                    return [str(c).strip().lower() for c in caps if str(c).strip()]
        except Exception:
            return None
        return None

    async def list_models(self) -> List[Dict[str, Any]]:
        """
        Discovers installed models from Ollama /api/tags and maps them to NEXUS roles.
        Uses exact discovered tags. Uses /api/show capability metadata for non-catalog models.
        """
        if not await self.is_available():
            return []

        try:
            response = await self._get_local_response("/api/tags")
            if response.status_code != 200:
                return []
            payload = response.json()
        except Exception:
            return []

        raw_models = payload.get("models", [])
        discovered: List[Dict[str, Any]] = []

        for m in raw_models:
            tag = m.get("name", "")
            size_bytes = m.get("size", 0)
            size_gb = round(size_bytes / (1024 ** 3), 2)
            modified_at = m.get("modified_at", "")
            digest = m.get("digest", "")
            details = m.get("details", {})

            spec = MODEL_REGISTRY.get(tag)
            show_caps: Optional[List[str]] = None
            custom_spec: Optional[ModelSpec] = None
            if spec is None:
                show_caps = await self._fetch_model_show_capabilities(tag)
                custom_spec = build_custom_model_spec(
                    tag,
                    size_gb=size_gb,
                    show_capabilities=show_caps,
                )
            eff_spec = spec or custom_spec
            role = spec.role if spec else TAG_TO_ROLE_MAP.get(
                tag,
                "custom_vision" if eff_spec.supports_vision else "unassigned",
            )

            family = details.get("family", "")
            if not family:
                if "gemma" in tag:
                    family = "gemma"
                elif "qwen" in tag:
                    family = "qwen"
                elif "phi" in tag:
                    family = "phi"
                elif "moondream" in tag:
                    family = "moondream"
                elif "llama" in tag:
                    family = "llama"
                elif "nomic" in tag:
                    family = "nomic"
                else:
                    family = "unknown"

            discovered.append({
                "name": tag,
                "display_name": eff_spec.display_name,
                "role": role,
                "role_label": eff_spec.role_label,
                "size_gb": size_gb,
                "size_bytes": size_bytes,
                "family": family,
                "parameter_size": details.get("parameter_size", ""),
                "quantization_level": details.get("quantization_level", ""),
                "modified_at": modified_at,
                "digest": digest,
                "is_installed": True,
                "is_loaded": (tag == self._nexus_managed_model),
                "is_chat_allowed": eff_spec.is_chat_allowed,
                "requires_confirmation": eff_spec.requires_confirmation,
                "min_ram_gb": eff_spec.min_ram_gb,
                "is_experimental": eff_spec.is_experimental,
                "warning_message": eff_spec.warning_message,
                "capabilities": list(eff_spec.capabilities),
                "show_capabilities": show_caps,
                "supports_vision": bool(eff_spec.supports_vision),
                "vision_verification_status": eff_spec.vision_verification_status,
                "runtime_num_ctx": eff_spec.runtime_num_ctx,
                "language_support": eff_spec.language_support,
                "min_ollama_version": eff_spec.min_ollama_version,
                "is_mock": False,
                "provider": "ollama",
                "status": "ready_local"
            })

        return discovered

    async def inspect_running_models(self) -> List[Dict[str, Any]]:
        """
        Inspects running models in /api/ps.
        Reports ownership safely: 'nexus_managed' vs 'external_unowned'.
        Fails closed by raising OwnershipInspectionError on reachability, HTTP, timeout,
        or JSON payload errors so failures are never mistaken for empty residency.
        """
        if not await self.is_available():
            raise OwnershipInspectionError(
                f"Cannot verify Ollama model residency: daemon unreachable at {self.base_url}."
            )
        try:
            response = await self._get_local_response("/api/ps")
            if response.status_code != 200:
                raise OwnershipInspectionError(
                    f"Ollama /api/ps returned HTTP {response.status_code}; model ownership cannot be established."
                )
            payload = response.json()
        except OwnershipInspectionError:
            raise
        except (httpx.TimeoutException, httpx.HTTPError, OSError) as exc:
            raise OwnershipInspectionError(
                f"Failed to query Ollama /api/ps ({exc}); model ownership cannot be established."
            ) from exc
        except (json.JSONDecodeError, ValueError) as exc:
            raise OwnershipInspectionError(
                f"Malformed JSON from Ollama /api/ps ({exc}); model ownership cannot be established."
            ) from exc
        except Exception as exc:
            raise OwnershipInspectionError(
                f"Unexpected error inspecting Ollama /api/ps ({exc}); model ownership cannot be established."
            ) from exc

        if not isinstance(payload, dict) or not isinstance(payload.get("models"), list):
            raise OwnershipInspectionError(
                "Malformed /api/ps payload structure from Ollama; expected JSON object with 'models' list."
            )

        models = payload["models"]
        return [
            {
                "name": m.get("name", ""),
                "size_vram_gb": round(m.get("size_vram", 0) / (1024 ** 3), 2),
                "expires_at": m.get("expires_at", ""),
                "ownership": (
                    "nexus_managed"
                    if m.get("name") == self._nexus_managed_model
                    else "external_unowned"
                )
            }
            for m in models
            if isinstance(m, dict)
        ]

    async def get_catalog_status(self) -> Dict[str, Any]:
        """
        Build a complete, accurate model catalog distinguishing installed models,
        currently resident models, ownership, and chat eligibility.
        """
        ollama_avail = await self.is_available()
        installed_models = await self.list_models() if ollama_avail else []
        residency_verified = False
        residency_error: Optional[str] = None
        running_models: List[Dict[str, Any]] = []

        if ollama_avail:
            try:
                running_models = await self.inspect_running_models()
                residency_verified = True
            except OwnershipInspectionError as exc:
                residency_error = str(exc)

        installed_map = {m["name"]: m for m in installed_models}
        running_map = {m["name"]: m for m in running_models}

        catalog: List[Dict[str, Any]] = []
        seen: set[str] = set()
        for tag, spec in MODEL_REGISTRY.items():
            seen.add(tag)
            inst = installed_map.get(tag)
            run = running_map.get(tag)
            is_resident = run is not None
            ownership = run.get("ownership") if run else (
                "nexus_managed" if tag == self._nexus_managed_model else None
            )

            catalog.append({
                "name": spec.tag,
                "display_name": spec.display_name,
                "role": spec.role,
                "role_label": spec.role_label,
                "is_chat_allowed": spec.is_chat_allowed,
                "requires_confirmation": spec.requires_confirmation,
                "min_ram_gb": spec.min_ram_gb,
                "is_experimental": spec.is_experimental,
                "warning_message": spec.warning_message,
                "capabilities": list(spec.capabilities),
                "supports_vision": bool(spec.supports_vision),
                "vision_verification_status": spec.vision_verification_status,
                "runtime_num_ctx": spec.runtime_num_ctx,
                "language_support": spec.language_support,
                "min_ollama_version": spec.min_ollama_version,
                "quantization_level": inst.get("quantization_level", "") if inst else "",
                "digest": inst.get("digest", "") if inst else "",
                "is_installed": inst is not None,
                "size_gb": inst["size_gb"] if inst else None,
                "parameter_size": inst.get("parameter_size", "") if inst else "",
                "is_resident": is_resident,
                "is_loaded": (tag == self._nexus_managed_model),
                "ownership": ownership,
                "is_selected": (tag == self._selected_model),
                "provider": "ollama",
                "is_mock": False,
            })

        for tag, inst in installed_map.items():
            if tag in seen:
                continue
            run = running_map.get(tag)
            is_resident = run is not None
            ownership = run.get("ownership") if run else (
                "nexus_managed" if tag == self._nexus_managed_model else None
            )
            catalog.append({
                "name": tag,
                "display_name": inst["display_name"],
                "role": inst["role"],
                "role_label": inst["role_label"],
                "is_chat_allowed": inst["is_chat_allowed"],
                "requires_confirmation": inst["requires_confirmation"],
                "min_ram_gb": inst["min_ram_gb"],
                "is_experimental": inst.get("is_experimental", False),
                "warning_message": inst.get("warning_message"),
                "capabilities": list(inst.get("capabilities") or []),
                "show_capabilities": inst.get("show_capabilities"),
                "supports_vision": bool(inst.get("supports_vision", False)),
                "vision_verification_status": inst.get("vision_verification_status", "not_applicable"),
                "runtime_num_ctx": inst.get("runtime_num_ctx", 4096),
                "language_support": inst.get("language_support", "Multilingual"),
                "quantization_level": inst.get("quantization_level", ""),
                "digest": inst.get("digest", ""),
                "is_installed": True,
                "size_gb": inst.get("size_gb"),
                "parameter_size": inst.get("parameter_size", ""),
                "is_resident": is_resident,
                "is_loaded": (tag == self._nexus_managed_model),
                "ownership": ownership,
                "is_selected": (tag == self._selected_model),
                "provider": "ollama",
                "is_mock": False,
            })

        return {
            "ollama_available": ollama_avail,
            "residency_verified": residency_verified,
            "residency_error": residency_error,
            "selected_model": self._selected_model,
            "nexus_managed_model": self._nexus_managed_model,
            "is_generating": self._is_generating,
            "active_generation_model": self._active_generation_model,
            "models": catalog,
        }

    async def _ensure_ownership_checked(
        self,
        target_model: str,
        required_ram_gb: Optional[float] = None,
        resource_mgr: Optional[Any] = None,
    ) -> None:
        """
        Inspects /api/ps before loading/inference:
        - Determines externally owned vs NEXUS-managed resident models.
        - Never unloads externally owned models.
        - Evaluates post-switch headroom BEFORE unloading prior NEXUS model, unloads safely,
          re-checks live post-unload RAM, and attempts /api/ps-verified rollback restoration if needed.
        """
        running = await self.inspect_running_models()
        running_by_name = {m["name"]: m for m in running}
        running_names = set(running_by_name.keys())

        if not self._ownership_initialized:
            self._pre_existing_models = running_names
            self._ownership_initialized = True

        # Recognize our own persisted model across restarts / Rust planner calls.
        # Guardrail: ONLY adopt when the running model name exactly matches the persisted record.
        if not self._nexus_managed_model:
            persisted = _read_persisted_managed_model()
            if persisted and persisted in running_names:
                self._nexus_managed_model = persisted

        # Any model running in Ollama that is NOT currently tracked as NEXUS-managed is external
        other_external = [
            name for name in running_names
            if name != target_model and name != self._nexus_managed_model
        ]
        if other_external:
            raise RuntimeError(
                f"External model '{other_external[0]}' is already resident in Ollama. "
                "NEXUS does not unload externally owned models to preserve user workflow. "
                f"Please unload it externally before starting '{target_model}'."
            )

        # If NEXUS manages a different model, verify projected post-switch admission BEFORE unloading it
        if self._nexus_managed_model and self._nexus_managed_model != target_model:
            prev_model = self._nexus_managed_model
            prev_spec = MODEL_REGISTRY.get(prev_model)
            prev_run = running_by_name.get(prev_model) or {}
            reclaimable_gb = float(
                prev_run.get("size_vram_gb")
                or (prev_spec.size_gb if prev_spec else 1.2)
                or 1.2
            )
            if resource_mgr is not None and required_ram_gb is not None:
                ok_proj, reason_proj = resource_mgr.check_inference_admission(
                    min_ram_override_gb=required_ram_gb,
                    reclaimable_ram_gb=reclaimable_gb,
                )
                if not ok_proj:
                    raise RuntimeError(
                        f"Insufficient projected headroom even after unloading '{prev_model}': {reason_proj}"
                    )

            unloaded = await self.unload_model(prev_model)
            if not unloaded:
                raise RuntimeError(
                    f"Failed to safely unload NEXUS-managed model '{prev_model}'. "
                    f"Aborting model switch to '{target_model}'."
                )

            if resource_mgr is not None and required_ram_gb is not None:
                ok_live, reason_live = resource_mgr.check_inference_admission(
                    min_ram_override_gb=required_ram_gb,
                )
                if not ok_live:
                    restored = await self._attempt_restore_model(prev_model, resource_mgr=resource_mgr)
                    restore_note = (
                        f"Previous model '{prev_model}' was safely restored and verified resident."
                        if restored
                        else f"Previous model '{prev_model}' could not be restored cleanly and remains unloaded."
                    )
                    raise RuntimeError(
                        f"Post-unload live memory check failed for '{target_model}': {reason_live}. {restore_note}"
                    )

        if target_model in running_names and target_model != self._nexus_managed_model:
            # Target model was already resident externally; preserve external ownership
            self._nexus_managed_model = None
        else:
            # NEXUS manages this target model
            self._nexus_managed_model = target_model
            _write_persisted_managed_model(target_model)

    async def _attempt_restore_model(self, model_tag: str, resource_mgr: Optional[Any] = None) -> bool:
        """
        Attempt safe restoration of a previously NEXUS-managed model after post-unload switch failure.
        Never claims restoration unless /api/ps explicitly confirms residency.
        """
        spec = MODEL_REGISTRY.get(model_tag)
        min_ram = spec.min_ram_gb if spec else 1.5
        if resource_mgr is not None:
            ok_prev, _ = resource_mgr.check_inference_admission(min_ram_override_gb=min_ram)
            if not ok_prev:
                return False
        try:
            async with httpx.AsyncClient(
                timeout=8.0,
                trust_env=False,
                headers={"User-Agent": "NEXUS-Core/1.0"},
            ) as client:
                res = await client.post(
                    f"{self.base_url}/api/generate",
                    json={"model": model_tag, "prompt": "", "keep_alive": "5m", "stream": False},
                )
                if res.status_code != 200:
                    return False
            running = await self.inspect_running_models()
            if any(m.get("name") == model_tag for m in running):
                self._nexus_managed_model = model_tag
                return True
        except Exception:
            pass
        return False

    async def load_model(self, model_name: str, is_explicit_confirmation: bool = False) -> Dict[str, Any]:
        """
        Explicit model preloading is disabled in Phase 2.2 / Phase 2.3.
        Models are loaded safely on-demand via inference requests to /api/chat.
        """
        return {
            "success": False,
            "error": "Explicit model preloading is disabled in Phase 2.2 / Phase 2.3. Models are loaded on-demand via inference.",
            "loaded_model": self._nexus_managed_model
        }

    async def unload_model(self, model_name: str) -> bool:
        """
        Safely unloads model only if NEXUS explicitly manages it.
        Never unloads externally owned models. Returns False if unload fails.
        """
        if self._nexus_managed_model != model_name:
            return False

        try:
            async with httpx.AsyncClient(timeout=5.0, trust_env=False) as client:
                res = await client.post(
                    f"{self.base_url}/api/generate",
                    json={"model": model_name, "keep_alive": 0}
                )
                if res.status_code == 200:
                    self._nexus_managed_model = None
                    _write_persisted_managed_model(None)
                    return True
                return False
        except Exception:
            return False

    async def unload_model_confirmed(self, model_name: str) -> bool:
        """
        Explicitly unload a resident Ollama model ONLY after the user clicks
        'Unload & Retry' in the UI (never called automatically).
        """
        clean = (model_name or "").strip()
        if not clean:
            return False
        try:
            async with httpx.AsyncClient(timeout=5.0, trust_env=False) as client:
                res = await client.post(
                    f"{self.base_url}/api/generate",
                    json={"model": clean, "keep_alive": 0}
                )
                if res.status_code == 200:
                    if self._nexus_managed_model == clean:
                        self._nexus_managed_model = None
                    if _read_persisted_managed_model() == clean:
                        _write_persisted_managed_model(None)
                    return True
                return False
        except Exception:
            return False

    async def pull_model(self, model_tag: str, allow_custom_installed: bool = False) -> Dict[str, Any]:
        """
        Explicitly pull a shipped catalog model (or update an explicitly confirmed installed tag)
        through local Ollama (`127.0.0.1:11434/api/pull`) inside atomic coordinator lease.
        """
        from app.services.ai.setup import get_shipped_catalog_map

        clean_tag = (model_tag or "").strip()
        if not allow_custom_installed and clean_tag not in get_shipped_catalog_map():
            raise ValueError(f"Model '{clean_tag}' is not in the shipped NEXUS model catalog.")

        if not await self.is_available():
            raise ConnectionError(f"Local Ollama daemon is unreachable at {self.base_url}.")

        async with self._coordinator.lease(self.provider_id, clean_tag, operation="pull", allow_nested=True):
            try:
                async with httpx.AsyncClient(
                    timeout=httpx.Timeout(connect=10.0, read=600.0, write=10.0, pool=10.0),
                    trust_env=False,
                    headers={"User-Agent": "NEXUS-Core/1.0"},
                ) as client:
                    res = await client.post(
                        f"{self.base_url}/api/pull",
                        json={"model": clean_tag, "stream": False},
                    )
                if res.status_code != 200:
                    detail = res.text[:240] if hasattr(res, "text") else f"HTTP {res.status_code}"
                    raise RuntimeError(f"Ollama pull failed ({res.status_code}): {detail}")
                payload = res.json() if res.content else {"status": "success"}
                if isinstance(payload, dict) and payload.get("error"):
                    raise RuntimeError(str(payload["error"]))
                return {
                    "model": clean_tag,
                    "status": payload.get("status", "success") if isinstance(payload, dict) else "success",
                }
            except httpx.ConnectError as exc:
                raise ConnectionError(f"Failed to connect to local Ollama on {self.base_url}") from exc
            except httpx.TimeoutException as exc:
                raise TimeoutError("Local Ollama pull timed out.") from exc

    async def delete_model(self, model_tag: str) -> Dict[str, Any]:
        """
        Safely delete an exact local Ollama model tag via `/api/delete`:
        - Refuses fail-closed if `/api/ps` reports the model resident (even if previously tracked by NEXUS).
        - Refuses fail-closed if `/api/ps` residency cannot be verified.
        """
        clean_tag = (model_tag or "").strip()
        if not clean_tag:
            raise ValueError("Model tag is required for deletion.")

        if not await self.is_available():
            raise ConnectionError(f"Local Ollama daemon is unreachable at {self.base_url}.")

        async with self._coordinator.lease(self.provider_id, clean_tag, operation="delete", allow_nested=True):
            running = await self.inspect_running_models()
            if any(m.get("name") == clean_tag for m in running):
                raise RuntimeError(
                    f"Model '{clean_tag}' is currently resident in Ollama (/api/ps). "
                    "Deletion is refused whenever a model is resident or ownership/activity is uncertain."
                )

            try:
                async with httpx.AsyncClient(
                    timeout=15.0,
                    trust_env=False,
                    headers={"User-Agent": "NEXUS-Core/1.0"},
                ) as client:
                    res = await client.request(
                        "DELETE",
                        f"{self.base_url}/api/delete",
                        json={"name": clean_tag},
                    )
                if res.status_code == 404:
                    raise FileNotFoundError(f"Model '{clean_tag}' was not found in local Ollama.")
                if res.status_code != 200:
                    detail = res.text[:240] if hasattr(res, "text") else f"HTTP {res.status_code}"
                    raise RuntimeError(f"Ollama delete failed ({res.status_code}): {detail}")
                if self._selected_model == clean_tag:
                    self._selected_model = DEFAULT_CHAT_MODEL
                return {"model": clean_tag, "status": "deleted"}
            except httpx.ConnectError as exc:
                raise ConnectionError(f"Failed to connect to local Ollama on {self.base_url}") from exc
            except httpx.TimeoutException as exc:
                raise TimeoutError("Local Ollama delete timed out.") from exc

    async def _validate_with_installed(
        self,
        model_name: Optional[str],
        is_explicit_confirmation: bool = False,
        installed_models: Optional[List[Dict[str, Any]]] = None,
    ) -> ModelSpec:
        target = (model_name or "").strip() or DEFAULT_CHAT_MODEL
        if target in MODEL_REGISTRY:
            return validate_chat_model(target, is_explicit_confirmation=is_explicit_confirmation)
        mods = installed_models if installed_models is not None else await self.list_models()
        discovered = {
            m["name"]: build_custom_model_spec(
                m["name"],
                size_gb=m.get("size_gb"),
                show_capabilities=m.get("show_capabilities"),
            )
            for m in mods
            if isinstance(m, dict) and m.get("name")
        }
        return validate_chat_model(
            target,
            is_explicit_confirmation=is_explicit_confirmation,
            discovered_specs=discovered,
        )

    async def switch_model(
        self,
        model_name: str,
        is_explicit_confirmation: bool = False
    ) -> Dict[str, Any]:
        """
        Safely switch the selected chat model:
        1. Validates model against allowlist (or verified installed Ollama models) and confirmation gate.
        2. Rejects switching if generation is currently active.
        3. Verifies model is installed locally (if Ollama is available; never auto-downloads).
        4. Unloads prior NEXUS-managed model if needed (never unloads external models).
        """
        avail = await self.is_available()
        installed = await self.list_models() if avail else []
        spec = await self._validate_with_installed(
            model_name,
            is_explicit_confirmation=is_explicit_confirmation,
            installed_models=installed,
        )
        await self._acquire_generation_lock(spec.tag)
        try:
            if not avail:
                raise ConnectionError(f"Local Ollama daemon is unreachable at {self.base_url}")

            installed_names = {m["name"] for m in installed}
            if spec.tag not in installed_names:
                raise FileNotFoundError(
                    f"Model '{spec.tag}' is not installed in local Ollama. "
                    "Automatic downloading is disabled."
                )

            # Inspect residency & safely unload prior NEXUS-managed model if switching away
            running = await self.inspect_running_models()
            running_names = {m["name"] for m in running}
            if not self._nexus_managed_model:
                persisted = _read_persisted_managed_model()
                if persisted and persisted in running_names:
                    self._nexus_managed_model = persisted
            other_external = [
                name for name in running_names
                if name != spec.tag and name != self._nexus_managed_model
            ]
            if other_external:
                raise RuntimeError(
                    f"External model '{other_external[0]}' is already resident in Ollama. "
                    "NEXUS will not unload externally owned models."
                )

            if self._nexus_managed_model and self._nexus_managed_model != spec.tag:
                prev = self._nexus_managed_model
                unloaded = await self.unload_model(prev)
                if not unloaded:
                    raise RuntimeError(
                        f"Failed to safely unload NEXUS-managed model '{prev}'. Switch aborted."
                    )

            self._selected_model = spec.tag
            return {
                "success": True,
                "selected_model": spec.tag,
                "display_name": spec.display_name,
                "role": spec.role,
                "role_label": spec.role_label,
                "is_resident": spec.tag in running_names,
                "is_mock": False,
            }
        finally:
            self._release_generation_lock()

    def _validate_phase_2_3_model(self, model_name: Optional[str]) -> str:
        """Legacy Phase 2.3 validation helper preserved for backward-compatible regression tests."""
        target = model_name or PHASE_2_3_ALLOWED_MODEL
        if target != PHASE_2_3_ALLOWED_MODEL:
            raise ValueError(
                f"Phase 2.3 model restriction: Only '{PHASE_2_3_ALLOWED_MODEL}' is permitted for inference. "
                f"Received request for '{target}'."
            )
        return target

    def _validate_phase_2_4_model(
        self,
        model_name: Optional[str],
        is_explicit_confirmation: bool = False
    ):
        """Phase 2.4 allowlist validation returning the validated ModelSpec."""
        return validate_chat_model(model_name, is_explicit_confirmation=is_explicit_confirmation)

    async def generate_response(
        self,
        messages: List[Dict[str, str]],
        model_name: Optional[str] = None,
        temperature: float = 0.7,
        max_tokens: int = 256,
        is_explicit_confirmation: bool = False
    ) -> Dict[str, Any]:
        """
        Synchronous non-streaming generation via Ollama /api/chat.
        Enforces allowlist validation, concurrency lock, ownership tracking, and zero prompt logging.
        """
        spec = await self._validate_with_installed(model_name, is_explicit_confirmation=is_explicit_confirmation)
        target_model = spec.tag

        was_already_managed = (self._nexus_managed_model == target_model)

        async with self._coordinator.lease(self.provider_id, target_model, operation="generation"):
            if not await self.is_available():
                return {
                    "provider": self.provider_id,
                    "model": target_model,
                    "reply": "NEXUS Phase 2.2 Local AI Discovery: Local Ollama engine is offline or unreachable.",
                    "is_mock_response": False,
                    "usage": {"prompt_tokens": 0, "completion_tokens": 0, "total_tokens": 0}
                }

            await self._ensure_ownership_checked(target_model)
            prepared_messages = inject_system_prompt(messages, spec)

            payload = {
                "model": target_model,
                "messages": prepared_messages,
                "stream": False,
                "options": {
                    "temperature": temperature,
                    "num_predict": max_tokens
                }
            }

            start_time = time.time()
            async with httpx.AsyncClient(
                timeout=httpx.Timeout(connect=5.0, read=60.0, write=5.0, pool=5.0),
                trust_env=False,
            ) as client:
                try:
                    response = await client.post(f"{self.base_url}/api/chat", json=payload)
                except httpx.ConnectError:
                    if not was_already_managed and self._nexus_managed_model == target_model:
                        self._nexus_managed_model = None
                    raise ConnectionError(f"Failed to connect to local Ollama on {self.base_url}")
                except httpx.TimeoutException:
                    if not was_already_managed and self._nexus_managed_model == target_model:
                        self._nexus_managed_model = None
                    raise TimeoutError("Ollama inference timed out")

                if response.status_code == 404:
                    if not was_already_managed and self._nexus_managed_model == target_model:
                        self._nexus_managed_model = None
                    raise FileNotFoundError(
                        f"Model '{target_model}' not found in Ollama. Automatic downloading is disabled."
                    )

                if response.status_code != 200:
                    if not was_already_managed and self._nexus_managed_model == target_model:
                        self._nexus_managed_model = None
                    raise RuntimeError(f"Ollama returned HTTP {response.status_code}: {response.text}")

                data = response.json()

            self._selected_model = target_model
            reply = data.get("message", {}).get("content", "")
            eval_count = data.get("eval_count", 0)
            eval_duration = data.get("eval_duration", 1)
            tokens_per_sec = round(eval_count / (eval_duration / 1e9), 1) if eval_duration > 0 else 0.0

            return {
                "provider": self.provider_id,
                "model": target_model,
                "role": spec.role,
                "reply": reply,
                "is_mock_response": False,
                "usage": {
                    "prompt_tokens": data.get("prompt_eval_count", 0),
                    "completion_tokens": eval_count,
                    "total_tokens": data.get("prompt_eval_count", 0) + eval_count,
                    "tokens_per_second": tokens_per_sec,
                    "duration_seconds": round(time.time() - start_time, 2)
                }
            }

    async def stream_response(
        self,
        messages: List[Dict[str, str]],
        model_name: Optional[str] = None,
        is_explicit_confirmation: bool = False
    ) -> AsyncGenerator[Dict[str, Any], None]:
        """
        Progressive asynchronous streaming from Ollama /api/chat.
        Enforces allowlist validation, concurrency lock, ownership isolation, and clean upstream closure.
        """
        spec = await self._validate_with_installed(model_name, is_explicit_confirmation=is_explicit_confirmation)
        target_model = spec.tag

        was_already_managed = (self._nexus_managed_model == target_model)

        async with self._coordinator.lease(self.provider_id, target_model, operation="generation"):
            if not await self.is_available():
                raise ConnectionError(f"Ollama stream service is not reachable on {self.base_url}")

            await self._ensure_ownership_checked(target_model)
            prepared_messages = inject_system_prompt(messages, spec)

            stream_num_predict = (
                768
                if spec.role in ("coding_assistant", "restricted_coding", "restricted_reasoning")
                else 512
            )
            payload = {
                "model": target_model,
                "messages": prepared_messages,
                "stream": True,
                "options": {
                    "temperature": 0.7,
                    "num_predict": stream_num_predict
                }
            }

            stream_started = False
            async with httpx.AsyncClient(
                timeout=httpx.Timeout(connect=5.0, read=60.0, write=5.0, pool=5.0),
                trust_env=False,
            ) as client:
                try:
                    async with client.stream("POST", f"{self.base_url}/api/chat", json=payload) as response:
                        if response.status_code == 404:
                            if not was_already_managed and self._nexus_managed_model == target_model:
                                self._nexus_managed_model = None
                            raise FileNotFoundError(
                                f"Model '{target_model}' not found in Ollama. Automatic downloading is disabled."
                            )
                        if response.status_code != 200:
                            if not was_already_managed and self._nexus_managed_model == target_model:
                                self._nexus_managed_model = None
                            raise RuntimeError(f"Ollama stream error HTTP {response.status_code}")

                        stream_started = True
                        self._selected_model = target_model

                        async for line in response.aiter_lines():
                            if not line or not line.strip():
                                continue

                            try:
                                chunk = json.loads(line)
                            except json.JSONDecodeError:
                                continue

                            delta = chunk.get("message", {}).get("content", "")
                            is_done = chunk.get("done", False)

                            if not is_done:
                                if delta:
                                    yield {
                                        "token": delta,
                                        "done": False,
                                        "model": target_model,
                                        "role": spec.role,
                                        "provider": self.provider_id,
                                        "is_mock": False
                                    }
                            else:
                                eval_count = chunk.get("eval_count", 0)
                                eval_duration = chunk.get("eval_duration", 1)
                                tps = round(eval_count / (eval_duration / 1e9), 1) if eval_duration > 0 else 0.0

                                yield {
                                    "token": delta,
                                    "done": True,
                                    "model": target_model,
                                    "role": spec.role,
                                    "provider": self.provider_id,
                                    "is_mock": False,
                                    "eval_count": eval_count,
                                    "eval_duration_ms": round(eval_duration / 1e6, 1),
                                    "tokens_per_second": tps,
                                    "truncated": chunk.get("done_reason") == "length"
                                }
                                break
                except httpx.ConnectError as exc:
                    if not stream_started and not was_already_managed and self._nexus_managed_model == target_model:
                        self._nexus_managed_model = None
                    raise ConnectionError(f"Failed to connect to local Ollama on {self.base_url}") from exc
                except httpx.TimeoutException as exc:
                    if not stream_started and not was_already_managed and self._nexus_managed_model == target_model:
                        self._nexus_managed_model = None
                    raise TimeoutError("Ollama stream inference timed out") from exc
                except asyncio.CancelledError:
                    if not stream_started and not was_already_managed and self._nexus_managed_model == target_model:
                        self._nexus_managed_model = None
                    raise

    async def _prepare_vision_execution(
        self,
        messages: List[Dict[str, str]],
        image_bytes: bytes,
        model_name: str,
        *,
        temperature: float,
        max_tokens: int,
        stream: bool,
        is_explicit_confirmation: bool,
    ) -> Tuple[Any, List[Dict[str, Any]], Dict[str, Any]]:
        """Validate vision model, prepare system-guarded messages + base64 payload."""
        avail = await self.is_available()
        if not avail:
            raise ConnectionError(f"Local Ollama daemon is unreachable at {self.base_url}.")

        installed = await self.list_models()
        discovered = {
            m["name"]: build_custom_model_spec(
                m["name"],
                size_gb=m.get("size_gb"),
                show_capabilities=m.get("show_capabilities"),
            )
            for m in installed
            if isinstance(m, dict) and m.get("name") and m["name"] not in MODEL_REGISTRY
        }
        spec = validate_vision_model(
            model_name,
            is_explicit_confirmation=is_explicit_confirmation,
            discovered_specs=discovered,
        )
        def _norm_tag(t: str) -> str:
            low = (t or "").strip().lower()
            return low[:-7] if low.endswith(":latest") else low

        installed_names = [m.get("name") for m in installed if isinstance(m, dict) and m.get("name")]
        wanted_norm = _norm_tag(spec.tag)
        matched_installed = next(
            (n for n in installed_names if n.lower() == spec.tag.lower() or _norm_tag(n) == wanted_norm),
            None,
        )
        if not matched_installed:
            vision_tags = [
                n for n in installed_names
                if (n in MODEL_REGISTRY and MODEL_REGISTRY[n].supports_vision)
                or (n in discovered and discovered[n].supports_vision)
            ]
            if vision_tags:
                raise FileNotFoundError(
                    f"Vision model '{spec.tag}' is not installed in local Ollama. "
                    f"Installed vision models: {', '.join(vision_tags)}."
                )
            raise FileNotFoundError(
                f"Vision model '{spec.tag}' is not installed in local Ollama (no vision models found in /api/tags)."
            )
        resolved_tag = matched_installed

        prepared_messages = inject_vision_system_prompt(messages, spec)
        optimized_bytes = _downscale_vision_image_in_memory(image_bytes, max_long_edge=1024)
        b64_img = base64.b64encode(optimized_bytes).decode("ascii")
        # Attach screenshot to the FIRST user turn so multi-turn follow-up histories
        # keep `[system, user(turn1 + image), assistant(reply1), user(turn2)]` cleanly.
        for idx in range(len(prepared_messages)):
            if prepared_messages[idx].get("role") == "user":
                prepared_messages[idx] = {**prepared_messages[idx], "images": [b64_img]}
                break

        payload = {
            "model": resolved_tag,
            "messages": prepared_messages,
            "stream": stream,
            "think": False,
            "keep_alive": "5m",
            "options": {
                "temperature": temperature,
                "num_predict": max(int(max_tokens or 512), 2048),
                "num_ctx": max(int(spec.runtime_num_ctx or 4096), 4096),
                # Leave ~40% CPU headroom so Windows, Chrome, and NexusBlob stay responsive.
                "num_thread": max(1, min(6, int((os.cpu_count() or 4) * 0.6))),
            },
        }
        return spec, prepared_messages, payload

    def _build_vision_http_client(
        self,
        *,
        inspector: OllamaProcessInspector,
        prior_listener: Optional[Dict[str, Any]],
        request_id: str,
        target_model: str,
        write_recovery_fn: Optional[Callable[[Dict[str, Any]], None]],
        mark_sent_fn: Optional[Callable[[], None]],
        latest_binding_ref: Dict[str, Any],
    ) -> httpx.AsyncClient:
        """Create AsyncClient with loopback peer-PID binding & durable in-flight marker."""
        def _on_socket_connected(lip: str, lport: int, rip: str, rport: int) -> None:
            binding = inspector.bind_socket_and_tree(
                lip,
                lport,
                rip,
                rport,
                prior_listener=prior_listener,
            )
            latest_binding_ref.clear()
            latest_binding_ref.update(binding)
            if write_recovery_fn is not None:
                write_recovery_fn({
                    "request_id": request_id,
                    "model": target_model,
                    "state": "in_flight",
                    **latest_binding_ref,
                    "started_at": time.time(),
                })
            if mark_sent_fn is not None:
                mark_sent_fn()

        if write_recovery_fn is not None:
            write_recovery_fn({
                "request_id": request_id,
                "model": target_model,
                "state": "in_flight",
                **latest_binding_ref,
                "started_at": time.time(),
            })

        transport = httpx.AsyncHTTPTransport(retries=0)
        try:
            pool = getattr(transport, "_pool", None)
            if pool is not None and hasattr(pool, "_network_backend"):
                pool._network_backend = _SocketBindingBackend(pool._network_backend, _on_socket_connected)
        except Exception:
            pass

        return httpx.AsyncClient(
            transport=transport,
            timeout=httpx.Timeout(connect=5.0, read=240.0, write=10.0, pool=5.0),
            trust_env=False,
            headers={"User-Agent": "NEXUS-Core/1.0"},
        )

    def _clear_on_clean_error(
        self,
        was_already_managed: bool,
        target_model: str,
        clear_recovery_fn: Optional[Callable[[], None]],
        *,
        reset_managed: bool = True,
    ) -> None:
        if reset_managed and not was_already_managed and self._nexus_managed_model == target_model:
            self._nexus_managed_model = None
        if clear_recovery_fn is not None:
            clear_recovery_fn()

    async def generate_vision_response(
        self,
        messages: List[Dict[str, str]],
        image_bytes: bytes,
        model_name: str,
        request_id: str,
        abort_event: Optional[asyncio.Event] = None,
        resource_mgr: Optional[Any] = None,
        write_recovery_fn: Optional[Callable[[Dict[str, Any]], None]] = None,
        clear_recovery_fn: Optional[Callable[[], None]] = None,
        mark_sent_fn: Optional[Callable[[], None]] = None,
        process_inspector: Optional[OllamaProcessInspector] = None,
        prior_listener: Optional[Dict[str, Any]] = None,
        temperature: float = 0.2,
        max_tokens: int = 512,
        is_explicit_confirmation: bool = True,
    ) -> Dict[str, Any]:
        """
        Backend-owned local multimodal vision inference via Ollama `/api/chat`:
        - Validates model against installed `/api/show` or catalog vision metadata.
        - Enforces ownership check + post-switch headroom + restoration rollback if needed.
        - Binds the active loopback TCP peer PID + creation-time worker tree before sending payload bytes.
        - Durably writes SQLite `in_flight` recovery state BEFORE upstream transmission.
        - Never exposes tools or shell access; passes bounded `num_ctx`.
        """
        inspector = process_inspector or OllamaProcessInspector()
        t_start = time.monotonic()
        spec, _prepared_messages, payload = await self._prepare_vision_execution(
            messages,
            image_bytes,
            model_name,
            temperature=temperature,
            max_tokens=max_tokens,
            stream=False,
            is_explicit_confirmation=is_explicit_confirmation,
        )
        target_model = spec.tag

        if abort_event and abort_event.is_set():
            raise PreSendCancelledError("Vision request cancelled before acquiring generation reservation.")

        async with self._coordinator.lease(self.provider_id, target_model, operation="vision", allow_nested=True):
            was_already_managed = (self._nexus_managed_model == target_model)
            await self._ensure_ownership_checked(
                target_model,
                required_ram_gb=spec.min_ram_gb,
                resource_mgr=resource_mgr,
            )
            t_load_checked = time.monotonic()
            t_first_token: Optional[float] = None
            t_http_start = time.monotonic()

            if abort_event and abort_event.is_set():
                raise PreSendCancelledError("Vision request cancelled prior to upstream transmission.")

            latest_binding: Dict[str, Any] = OllamaProcessInspector._unbound_result("pre_connect")
            start_time = time.time()

            async with self._build_vision_http_client(
                inspector=inspector,
                prior_listener=prior_listener,
                request_id=request_id,
                target_model=target_model,
                write_recovery_fn=write_recovery_fn,
                mark_sent_fn=mark_sent_fn,
                latest_binding_ref=latest_binding,
            ) as client:
                if abort_event and abort_event.is_set():
                    if clear_recovery_fn is not None:
                        clear_recovery_fn()
                    raise PreSendCancelledError("Vision request cancelled before HTTP transmission.")

                if mark_sent_fn is not None:
                    mark_sent_fn()

                try:
                    response = await client.post(f"{self.base_url}/api/chat", json=payload)
                except httpx.ConnectError as exc:
                    self._clear_on_clean_error(was_already_managed, target_model, clear_recovery_fn)
                    raise ConnectionError(f"Failed to connect to local Ollama on {self.base_url}") from exc
                except httpx.TimeoutException as exc:
                    raise TimeoutError("Upstream Ollama vision inference timed out; outcome uncertain.") from exc
                except httpx.HTTPError as exc:
                    raise RuntimeError(f"Upstream Ollama transport interrupted ({type(exc).__name__}); outcome uncertain.") from exc

                if response.status_code == 499:
                    self._clear_on_clean_error(was_already_managed, target_model, clear_recovery_fn, reset_managed=False)
                    raise UpstreamCancellationConfirmedError("Upstream confirmed inference cancellation.")

                if response.status_code == 404:
                    self._clear_on_clean_error(was_already_managed, target_model, clear_recovery_fn)
                    raise FileNotFoundError(f"Vision model '{target_model}' not found in Ollama.")

                if response.status_code != 200:
                    self._clear_on_clean_error(was_already_managed, target_model, clear_recovery_fn, reset_managed=False)
                    raise RuntimeError(f"Ollama returned HTTP {response.status_code}: {response.text[:240]}")

                data = response.json()
                if data.get("done") is True and data.get("done_reason") == "cancelled":
                    self._clear_on_clean_error(was_already_managed, target_model, clear_recovery_fn, reset_managed=False)
                    raise UpstreamCancellationConfirmedError("Upstream returned confirmed cancelled marker.")

            if clear_recovery_fn is not None:
                clear_recovery_fn()

            msg_obj = data.get("message", {}) or {}
            raw_content = msg_obj.get("content", "")
            raw_thinking = msg_obj.get("thinking", "")
            reply = raw_content if isinstance(raw_content, str) else ""
            reply = re.sub(r"<think>.*?</think>", "", reply, flags=re.DOTALL).strip()
            if not reply and isinstance(raw_thinking, str) and raw_thinking.strip():
                reply = re.sub(r"</?think>", "", raw_thinking).strip()
            if not reply:
                raise EmptyVisionReplyError(
                    "The local vision model returned an empty response. Try rephrasing your question or retrying."
                )
            eval_count = int(data.get("eval_count", 0) or 0)
            eval_duration = int(data.get("eval_duration", 1) or 1)
            tps = round(eval_count / (eval_duration / 1e9), 1) if eval_duration > 0 else 0.0

            return {
                "provider": self.provider_id,
                "model": target_model,
                "display_name": spec.display_name,
                "role": spec.role,
                "reply": reply,
                "is_mock_response": False,
                "request_id": request_id,
                "binding": latest_binding,
                "usage": {
                    "prompt_tokens": int(data.get("prompt_eval_count", 0) or 0),
                    "completion_tokens": eval_count,
                    "total_tokens": int(data.get("prompt_eval_count", 0) or 0) + eval_count,
                    "tokens_per_second": tps,
                    "duration_seconds": round(time.time() - start_time, 2),
                },
            }

    async def stream_vision_response(
        self,
        messages: List[Dict[str, str]],
        image_bytes: bytes,
        model_name: str,
        request_id: str,
        abort_event: Optional[asyncio.Event] = None,
        resource_mgr: Optional[Any] = None,
        write_recovery_fn: Optional[Callable[[Dict[str, Any]], None]] = None,
        clear_recovery_fn: Optional[Callable[[], None]] = None,
        mark_sent_fn: Optional[Callable[[], None]] = None,
        process_inspector: Optional[OllamaProcessInspector] = None,
        prior_listener: Optional[Dict[str, Any]] = None,
        temperature: float = 0.2,
        max_tokens: int = 512,
        is_explicit_confirmation: bool = True,
    ) -> AsyncGenerator[Dict[str, Any], None]:
        """
        Backend-owned streaming multimodal vision inference via Ollama `/api/chat`.
        Yields `{"event": "token", ...}` deltas and a final `{"event": "done", ...}` summary.
        Preserves durable SQLite recovery marker if upstream times out, disconnects before `done: true`,
        or task is interrupted mid-generation.
        """
        inspector = process_inspector or OllamaProcessInspector()
        t_start = time.monotonic()
        spec, _prepared_messages, payload = await self._prepare_vision_execution(
            messages,
            image_bytes,
            model_name,
            temperature=temperature,
            max_tokens=max_tokens,
            stream=True,
            is_explicit_confirmation=is_explicit_confirmation,
        )
        target_model = spec.tag

        if abort_event and abort_event.is_set():
            raise PreSendCancelledError("Vision stream cancelled before acquiring generation reservation.")

        async with self._coordinator.lease(self.provider_id, target_model, operation="vision", allow_nested=True):
            was_already_managed = (self._nexus_managed_model == target_model)
            await self._ensure_ownership_checked(
                target_model,
                required_ram_gb=spec.min_ram_gb,
                resource_mgr=resource_mgr,
            )
            t_load_checked = time.monotonic()
            t_first_token: Optional[float] = None
            t_http_start = time.monotonic()

            if abort_event and abort_event.is_set():
                raise PreSendCancelledError("Vision stream cancelled prior to upstream transmission.")

            latest_binding: Dict[str, Any] = OllamaProcessInspector._unbound_result("pre_connect")
            start_time = time.time()
            chunks: List[str] = []
            thinking_chunks: List[str] = []
            final_meta: Dict[str, Any] = {}

            async with self._build_vision_http_client(
                inspector=inspector,
                prior_listener=prior_listener,
                request_id=request_id,
                target_model=target_model,
                write_recovery_fn=write_recovery_fn,
                mark_sent_fn=mark_sent_fn,
                latest_binding_ref=latest_binding,
            ) as client:
                if abort_event and abort_event.is_set():
                    if clear_recovery_fn is not None:
                        clear_recovery_fn()
                    raise PreSendCancelledError("Vision stream cancelled before HTTP transmission.")

                if mark_sent_fn is not None:
                    mark_sent_fn()

                try:
                    async with client.stream("POST", f"{self.base_url}/api/chat", json=payload) as response:
                        if response.status_code == 499:
                            self._clear_on_clean_error(was_already_managed, target_model, clear_recovery_fn, reset_managed=False)
                            raise UpstreamCancellationConfirmedError("Upstream confirmed inference cancellation.")

                        if response.status_code == 404:
                            self._clear_on_clean_error(was_already_managed, target_model, clear_recovery_fn)
                            raise FileNotFoundError(f"Vision model '{target_model}' not found in Ollama.")

                        if response.status_code != 200:
                            err_body = (await response.aread()).decode("utf-8", errors="replace")[:240]
                            self._clear_on_clean_error(was_already_managed, target_model, clear_recovery_fn, reset_managed=False)
                            raise RuntimeError(f"Ollama returned HTTP {response.status_code}: {err_body}")

                        async for line in response.aiter_lines():
                            if abort_event and abort_event.is_set():
                                self._clear_on_clean_error(was_already_managed, target_model, clear_recovery_fn, reset_managed=False)
                                raise UpstreamCancellationConfirmedError("Vision stream aborted by caller; upstream socket closed.")
                            clean_line = (line or "").strip()
                            if not clean_line:
                                continue
                            try:
                                chunk = json.loads(clean_line)
                            except json.JSONDecodeError:
                                continue

                            if chunk.get("done") is True and chunk.get("done_reason") == "cancelled":
                                self._clear_on_clean_error(was_already_managed, target_model, clear_recovery_fn, reset_managed=False)
                                raise UpstreamCancellationConfirmedError("Upstream returned confirmed cancelled marker.")

                            msg_obj = chunk.get("message") or {}
                            delta = msg_obj.get("content", "")
                            thinking_delta = msg_obj.get("thinking", "")
                            if isinstance(thinking_delta, str) and thinking_delta:
                                thinking_chunks.append(thinking_delta)
                            if isinstance(delta, str) and delta:
                                if t_first_token is None:
                                    t_first_token = time.monotonic()
                                    print(
                                        f"[vision_timing] first_token model={target_model} "
                                        f"load_check_ms={int((t_load_checked - t_start) * 1000)} "
                                        f"ttft_ms={int((t_first_token - t_http_start) * 1000)}",
                                        flush=True,
                                    )
                                chunks.append(delta)
                                yield {
                                    "event": "token",
                                    "token": delta,
                                    "done": False,
                                    "provider": self.provider_id,
                                    "model": target_model,
                                    "display_name": spec.display_name,
                                    "role": spec.role,
                                    "request_id": request_id,
                                }

                            if chunk.get("done") is True:
                                final_meta = chunk
                                break

                except httpx.ConnectError as exc:
                    self._clear_on_clean_error(was_already_managed, target_model, clear_recovery_fn)
                    raise ConnectionError(f"Failed to connect to local Ollama on {self.base_url}") from exc
                except httpx.TimeoutException as exc:
                    raise TimeoutError("Upstream Ollama vision stream timed out; outcome uncertain.") from exc
                except httpx.HTTPError as exc:
                    raise RuntimeError(f"Upstream Ollama stream interrupted ({type(exc).__name__}); outcome uncertain.") from exc

            if final_meta.get("done") is not True:
                # Preserve durable recovery record because upstream stream ended without `done: true`
                raise RuntimeError("Upstream Ollama vision stream ended without completion confirmation; outcome uncertain.")

            if clear_recovery_fn is not None:
                clear_recovery_fn()

            full_reply = re.sub(r"<think>.*?</think>", "", "".join(chunks), flags=re.DOTALL).strip()
            if not full_reply and thinking_chunks:
                full_reply = re.sub(r"</?think>", "", "".join(thinking_chunks)).strip()
                if full_reply:
                    yield {
                        "event": "token",
                        "token": full_reply,
                        "done": False,
                        "provider": self.provider_id,
                        "model": target_model,
                        "display_name": spec.display_name,
                        "role": spec.role,
                        "request_id": request_id,
                    }
            if not full_reply:
                raise EmptyVisionReplyError(
                    "The local vision model returned an empty response. Try rephrasing your question or retrying."
                )

            eval_count = int(final_meta.get("eval_count", 0) or 0)
            eval_duration = int(final_meta.get("eval_duration", 1) or 1)
            load_ms = int((final_meta.get("load_duration", 0) or 0) / 1e6)
            prompt_eval_ms = int((final_meta.get("prompt_eval_duration", 0) or 0) / 1e6)
            prompt_tokens = int(final_meta.get("prompt_eval_count", 0) or 0)
            eval_ms = int(eval_duration / 1e6)
            total_ms = int((time.monotonic() - t_start) * 1000)
            ttft_ms = int((t_first_token - t_http_start) * 1000) if t_first_token is not None else -1
            print(
                f"[vision_timing] done model={target_model} "
                f"img_kb={round(len(image_bytes) / 1024, 1)} "
                f"load_check_ms={int((t_load_checked - t_start) * 1000)} "
                f"load_ms={load_ms} prompt_eval_ms={prompt_eval_ms} prompt_tokens={prompt_tokens} "
                f"ttft_ms={ttft_ms} eval_ms={eval_ms} eval_tokens={eval_count} total_ms={total_ms}",
                flush=True,
            )
            tps = round(eval_count / (eval_duration / 1e9), 1) if eval_duration > 0 else 0.0

            yield {
                "event": "done",
                "token": "",
                "done": True,
                "provider": self.provider_id,
                "model": target_model,
                "display_name": spec.display_name,
                "role": spec.role,
                "reply": full_reply,
                "is_mock_response": False,
                "request_id": request_id,
                "binding": latest_binding,
                "usage": {
                    "prompt_tokens": int(final_meta.get("prompt_eval_count", 0) or 0),
                    "completion_tokens": eval_count,
                    "total_tokens": int(final_meta.get("prompt_eval_count", 0) or 0) + eval_count,
                    "tokens_per_second": tps,
                    "duration_seconds": round(time.time() - start_time, 2),
                },
            }
