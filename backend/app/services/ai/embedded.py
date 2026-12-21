"""
Embedded Standalone GGUF AI Provider (`llama-server.exe`) for NEXUS.

Runs local GGUF models directly without requiring an external Ollama server:
- Bound strictly to loopback 127.0.0.1:11435.
- Resolves GGUF weights from local `backend/models/` or read-only from existing
  local Ollama blob caches without downloading models.
- Shares `SharedGenerationCoordinator` lock and `MODEL_REGISTRY` allowlist.
- Never spawns or loads a model during startup/status discovery; spawns on demand
  and terminates its single tracked child PID cleanly on switch, unload, or exit.
"""
import asyncio
import atexit
import json
import os
import subprocess
import time
import weakref
from pathlib import Path
from typing import Any, AsyncGenerator, Dict, List, Optional
import httpx

from app.core.config import (
    BASE_DIR,
    EMBEDDED_LLAMA_BINARY_ENV,
    EMBEDDED_LLAMA_HOST,
    EMBEDDED_LLAMA_PORT,
    EMBEDDED_MODELS_DIR,
    OLLAMA_MODELS_DIR_ENV,
)
from app.services.ai.base import BaseAIProvider
from app.services.ai.coordinator import SharedGenerationCoordinator
from app.services.ai.registry import (
    DEFAULT_CHAT_MODEL,
    MODEL_REGISTRY,
    ModelSpec,
    build_custom_model_spec,
    inject_system_prompt,
    validate_chat_model,
)

EMBEDDED_BASE_URL = f"http://{EMBEDDED_LLAMA_HOST}:{EMBEDDED_LLAMA_PORT}"


def default_llama_binary_path() -> Path:
    override = os.environ.get(EMBEDDED_LLAMA_BINARY_ENV, "").strip()
    if override:
        return Path(override)
    exe_name = "llama-server.exe" if os.name == "nt" else "llama-server"
    return BASE_DIR.parent / "olama" / "lib" / "ollama" / exe_name


def default_ollama_models_dir() -> Path:
    override = os.environ.get(OLLAMA_MODELS_DIR_ENV, "").strip()
    if override:
        return Path(override)
    return Path.home() / ".ollama" / "models"


def _is_valid_gguf_file(path: Path) -> bool:
    if not path.is_file():
        return False
    try:
        with open(path, "rb") as fh:
            return fh.read(4) == b"GGUF"
    except OSError:
        return False


def _extract_ollama_manifest_blob(manifest_path: Path, target_ollama_dir: Path) -> Optional[Path]:
    if not manifest_path.is_file():
        return None
    try:
        manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
        for layer in manifest.get("layers", []):
            if layer.get("mediaType") == "application/vnd.ollama.image.model":
                digest = layer.get("digest", "")
                if digest.startswith("sha256:"):
                    blob_name = digest.replace(":", "-")
                    blob_path = target_ollama_dir / "blobs" / blob_name
                    if _is_valid_gguf_file(blob_path):
                        return blob_path
    except Exception:
        return None
    return None


def _tag_matches_builtin(stem: str) -> Optional[str]:
    norm = stem.lower().strip()
    for tag in MODEL_REGISTRY:
        variants = {
            tag.lower().replace(":", "-").replace("/", "_"),
            tag.lower().replace(":", "_").replace("/", "_"),
            tag.lower(),
        }
        if norm in variants:
            return tag
    return None


def resolve_local_gguf_path(
    model_tag: str,
    models_dir: Optional[Path] = None,
    ollama_models_dir: Optional[Path] = None,
) -> Optional[Path]:
    """
    Resolve a local GGUF file path for `model_tag` without network downloads.
    Search order:
    1. Custom dropped `gguf:<stem>` or matching `.gguf` inside `backend/models/` (traversal-safe).
    2. Read-only lookup in local Ollama manifest + blob storage (verified GGUF magic header).
    """
    target_models_dir = models_dir or EMBEDDED_MODELS_DIR
    if model_tag.startswith("gguf:"):
        raw_stem = model_tag[5:].strip()
        if not raw_stem or "/" in raw_stem or "\\" in raw_stem or ".." in raw_stem:
            return None
        candidate = target_models_dir / f"{raw_stem}.gguf"
        try:
            if candidate.resolve().is_relative_to(target_models_dir.resolve()) and _is_valid_gguf_file(candidate):
                return candidate
        except OSError:
            return None
        return None

    safe_base = model_tag.replace(":", "-").replace("/", "_")
    candidates = [
        target_models_dir / f"{safe_base}.gguf",
        target_models_dir / f"{model_tag.replace(':', '_').replace('/', '_')}.gguf",
    ]
    for candidate in candidates:
        if _is_valid_gguf_file(candidate):
            return candidate

    target_ollama_dir = ollama_models_dir or default_ollama_models_dir()
    if ":" in model_tag:
        repo, tag_part = model_tag.split(":", 1)
    else:
        repo, tag_part = model_tag, "latest"

    manifest_path = target_ollama_dir / "manifests" / "registry.ollama.ai" / "library" / repo / tag_part
    return _extract_ollama_manifest_blob(manifest_path, target_ollama_dir)


def discover_custom_local_models(
    models_dir: Optional[Path] = None,
    ollama_models_dir: Optional[Path] = None,
) -> Dict[str, Dict[str, Any]]:
    """
    Scan `backend/models/*.gguf` AND local Ollama manifests for verified non-built-in GGUF models
    so any model downloaded by the user appears automatically in NEXUS.
    """
    discovered: Dict[str, Dict[str, Any]] = {}
    target_models_dir = models_dir or EMBEDDED_MODELS_DIR
    if target_models_dir.is_dir():
        for file_path in sorted(target_models_dir.glob("*.gguf")):
            if not _is_valid_gguf_file(file_path):
                continue
            if _tag_matches_builtin(file_path.stem) is not None:
                continue
            tag = f"gguf:{file_path.stem}"
            size_bytes = file_path.stat().st_size
            size_gb = round(size_bytes / (1024 ** 3), 2)
            discovered[tag] = {
                "path": file_path,
                "size_bytes": size_bytes,
                "size_gb": size_gb,
                "spec": build_custom_model_spec(tag, size_gb=size_gb),
            }

    target_ollama_dir = ollama_models_dir or default_ollama_models_dir()
    lib_root = target_ollama_dir / "manifests" / "registry.ollama.ai" / "library"
    if lib_root.is_dir():
        for repo_dir in sorted(lib_root.iterdir()):
            if not repo_dir.is_dir():
                continue
            for tag_file in sorted(repo_dir.iterdir()):
                if not tag_file.is_file():
                    continue
                tag = f"{repo_dir.name}:{tag_file.name}"
                if tag in MODEL_REGISTRY or tag in discovered:
                    continue
                blob_path = _extract_ollama_manifest_blob(tag_file, target_ollama_dir)
                if blob_path is None:
                    continue
                size_bytes = blob_path.stat().st_size
                size_gb = round(size_bytes / (1024 ** 3), 2)
                discovered[tag] = {
                    "path": blob_path,
                    "size_bytes": size_bytes,
                    "size_gb": size_gb,
                    "spec": build_custom_model_spec(tag, size_gb=size_gb),
                }
    return discovered


def _cleanup_weak_provider(ref: "weakref.ref[EmbeddedLlamaProvider]") -> None:
    inst = ref()
    if inst is not None:
        inst.shutdown_sync()


class EmbeddedLlamaProvider(BaseAIProvider):
    """Local standalone llama.cpp server manager requiring no external Ollama daemon."""

    def __init__(
        self,
        base_url: str = EMBEDDED_BASE_URL,
        binary_path: Optional[Path] = None,
        models_dir: Optional[Path] = None,
        ollama_models_dir: Optional[Path] = None,
        coordinator: Optional[SharedGenerationCoordinator] = None,
        startup_timeout_sec: float = 20.0,
    ):
        if "127.0.0.1" not in base_url and "localhost" not in base_url:
            raise ValueError(f"Security violation: Embedded server endpoint must be localhost, got {base_url}")

        self.base_url = base_url.rstrip("/")
        self._binary_path = binary_path
        self._models_dir = models_dir
        self._ollama_models_dir = ollama_models_dir
        self._startup_timeout_sec = startup_timeout_sec

        self._coordinator = coordinator or SharedGenerationCoordinator()
        self._process: Optional[subprocess.Popen] = None
        self._loaded_model: Optional[str] = None
        self._selected_model: str = DEFAULT_CHAT_MODEL
        if self._models_dir is None:
            try:
                EMBEDDED_MODELS_DIR.mkdir(parents=True, exist_ok=True)
            except OSError:
                pass

        atexit.register(_cleanup_weak_provider, weakref.ref(self))

    @property
    def binary_path(self) -> Path:
        return self._binary_path or default_llama_binary_path()

    @property
    def provider_id(self) -> str:
        return "embedded"

    @property
    def display_name(self) -> str:
        return "NEXUS Embedded Engine (llama.cpp Standalone)"

    @property
    def loaded_model(self) -> Optional[str]:
        if self._process is not None and self._process.poll() is not None:
            self._process = None
            self._loaded_model = None
        return self._loaded_model

    @property
    def selected_model(self) -> str:
        return self._selected_model

    @property
    def is_generating(self) -> bool:
        return self._coordinator.is_locked

    @property
    def active_generation_model(self) -> Optional[str]:
        return self._coordinator.active_model

    def _resolve_model(self, model_tag: str) -> Optional[Path]:
        return resolve_local_gguf_path(
            model_tag,
            models_dir=self._models_dir,
            ollama_models_dir=self._ollama_models_dir,
        )

    def _discovered_custom_specs(self) -> Dict[str, ModelSpec]:
        custom = discover_custom_local_models(
            models_dir=self._models_dir,
            ollama_models_dir=self._ollama_models_dir,
        )
        return {tag: entry["spec"] for tag, entry in custom.items()}

    async def is_available(self) -> bool:
        """
        Check passively (without spawning processes or loading models) whether the
        embedded llama-server binary and at least one chat-allowed GGUF model exist locally.
        """
        if not self.binary_path.is_file():
            return False
        for tag, spec in MODEL_REGISTRY.items():
            if spec.is_chat_allowed and self._resolve_model(tag) is not None:
                return True
        for spec in self._discovered_custom_specs().values():
            if spec.is_chat_allowed:
                return True
        return False

    async def detect_hardware(self) -> Dict[str, Any]:
        from app.services.ai.setup import build_provider_hardware_payload

        avail = await self.is_available()
        return build_provider_hardware_payload(
            embedded_available=avail,
            embedded_binary=str(self.binary_path) if self.binary_path.is_file() else None,
            embedded_endpoint=self.base_url,
            provider_type="embedded",
            phase="embedded-standalone",
        )

    async def list_models(self) -> List[Dict[str, Any]]:
        if not self.binary_path.is_file():
            return []

        current_loaded = self.loaded_model
        discovered: List[Dict[str, Any]] = []
        for tag, spec in MODEL_REGISTRY.items():
            gguf = self._resolve_model(tag)
            if gguf is None:
                continue
            size_bytes = gguf.stat().st_size
            size_gb = round(size_bytes / (1024 ** 3), 2)
            discovered.append({
                "name": tag,
                "display_name": spec.display_name,
                "role": spec.role,
                "role_label": spec.role_label,
                "size_gb": size_gb,
                "size_bytes": size_bytes,
                "family": tag.split(":", 1)[0],
                "is_installed": True,
                "is_loaded": (tag == current_loaded),
                "is_chat_allowed": spec.is_chat_allowed,
                "requires_confirmation": spec.requires_confirmation,
                "min_ram_gb": spec.min_ram_gb,
                "is_experimental": spec.is_experimental,
                "warning_message": spec.warning_message,
                "is_mock": False,
                "provider": "embedded",
                "status": "ready_embedded_gguf",
            })

        custom = discover_custom_local_models(
            models_dir=self._models_dir,
            ollama_models_dir=self._ollama_models_dir,
        )
        for tag, entry in custom.items():
            spec = entry["spec"]
            discovered.append({
                "name": tag,
                "display_name": spec.display_name,
                "role": spec.role,
                "role_label": spec.role_label,
                "size_gb": entry["size_gb"],
                "size_bytes": entry["size_bytes"],
                "family": "custom_gguf" if tag.startswith("gguf:") else tag.split(":", 1)[0],
                "is_installed": True,
                "is_loaded": (tag == current_loaded),
                "is_chat_allowed": spec.is_chat_allowed,
                "requires_confirmation": spec.requires_confirmation,
                "min_ram_gb": spec.min_ram_gb,
                "is_experimental": False,
                "warning_message": spec.warning_message,
                "is_mock": False,
                "provider": "embedded",
                "status": "ready_custom_gguf",
            })
        return discovered

    async def get_catalog_status(self) -> Dict[str, Any]:
        installed = await self.list_models()
        installed_map = {m["name"]: m for m in installed}
        current_loaded = self.loaded_model

        catalog: List[Dict[str, Any]] = []
        seen: set[str] = set()
        for tag, spec in MODEL_REGISTRY.items():
            seen.add(tag)
            inst = installed_map.get(tag)
            is_resident = (tag == current_loaded)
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
                "is_installed": inst is not None,
                "size_gb": inst["size_gb"] if inst else None,
                "parameter_size": "",
                "is_resident": is_resident,
                "is_loaded": is_resident,
                "ownership": "nexus_managed" if is_resident else None,
                "is_selected": (tag == self._selected_model),
                "provider": "embedded",
                "is_mock": False,
            })

        for tag, inst in installed_map.items():
            if tag in seen:
                continue
            is_resident = (tag == current_loaded)
            catalog.append({
                "name": tag,
                "display_name": inst["display_name"],
                "role": inst["role"],
                "role_label": inst["role_label"],
                "is_chat_allowed": inst["is_chat_allowed"],
                "requires_confirmation": inst["requires_confirmation"],
                "min_ram_gb": inst["min_ram_gb"],
                "is_experimental": False,
                "warning_message": inst.get("warning_message"),
                "capabilities": list(build_custom_model_spec(tag, size_gb=inst.get("size_gb")).capabilities),
                "is_installed": True,
                "size_gb": inst["size_gb"],
                "parameter_size": "",
                "is_resident": is_resident,
                "is_loaded": is_resident,
                "ownership": "nexus_managed" if is_resident else None,
                "is_selected": (tag == self._selected_model),
                "provider": "embedded",
                "is_mock": False,
            })

        return {
            "ollama_available": False,
            "embedded_available": await self.is_available(),
            "residency_verified": True,
            "residency_error": None,
            "selected_model": self._selected_model,
            "nexus_managed_model": current_loaded,
            "is_generating": self.is_generating,
            "active_generation_model": self.active_generation_model,
            "models": catalog,
        }

    def shutdown_sync(self) -> None:
        """Synchronously terminate any running NEXUS-owned llama-server child process."""
        proc = self._process
        self._process = None
        self._loaded_model = None
        if proc is None:
            return
        try:
            if proc.poll() is None:
                proc.terminate()
                try:
                    proc.wait(timeout=2.0)
                except subprocess.TimeoutExpired:
                    proc.kill()
                    proc.wait(timeout=2.0)
        except Exception:
            pass

    async def shutdown(self) -> None:
        await asyncio.to_thread(self.shutdown_sync)

    async def _wait_for_server_ready(self, proc: subprocess.Popen) -> None:
        deadline = time.monotonic() + self._startup_timeout_sec
        async with httpx.AsyncClient(timeout=1.0, trust_env=False) as client:
            while time.monotonic() < deadline:
                if proc.poll() is not None:
                    raise RuntimeError(f"Embedded llama-server exited early with code {proc.returncode}.")
                try:
                    resp = await client.get(f"{self.base_url}/health")
                    if resp.status_code == 200:
                        return
                except Exception:
                    pass
                await asyncio.sleep(0.15)
        raise TimeoutError(f"Embedded llama-server failed to become ready within {self._startup_timeout_sec}s.")

    async def _ensure_model_running(self, model_tag: str) -> None:
        if self.loaded_model == model_tag and self._process is not None:
            return

        if self._process is not None:
            await self.shutdown()

        bin_path = self.binary_path
        if not bin_path.is_file():
            raise FileNotFoundError(f"Embedded runtime binary not found at {bin_path}.")

        gguf_path = self._resolve_model(model_tag)
        if gguf_path is None:
            raise FileNotFoundError(
                f"Local GGUF weights for '{model_tag}' were not found. Automatic downloading is disabled."
            )

        host_port = self.base_url.replace("http://", "").replace("https://", "")
        if ":" in host_port:
            host, port_str = host_port.split(":", 1)
        else:
            host, port_str = host_port, str(EMBEDDED_LLAMA_PORT)

        cmd = [
            str(bin_path),
            "-m", str(gguf_path),
            "-a", model_tag,
            "--host", host,
            "--port", port_str,
            "-c", "4096",
            "--no-webui",
        ]

        # Ensure libllama DLL directory on Windows is searchable for llama-server.exe
        env = dict(os.environ)
        bin_dir = str(bin_path.parent)
        env["PATH"] = f"{bin_dir}{os.pathsep}{env.get('PATH', '')}"

        popen_kwargs: Dict[str, Any] = {
            "cwd": bin_dir,
            "env": env,
            "stdin": subprocess.DEVNULL,
            "stdout": subprocess.DEVNULL,
            "stderr": subprocess.DEVNULL,
        }
        if os.name == "nt" and hasattr(subprocess, "CREATE_NO_WINDOW"):
            popen_kwargs["creationflags"] = subprocess.CREATE_NO_WINDOW

        proc = subprocess.Popen(cmd, **popen_kwargs)
        self._process = proc
        try:
            await self._wait_for_server_ready(proc)
            self._loaded_model = model_tag
        except Exception:
            await self.shutdown()
            raise

    async def load_model(self, model_name: str, is_explicit_confirmation: bool = False) -> Dict[str, Any]:
        spec = validate_chat_model(
            model_name,
            is_explicit_confirmation=is_explicit_confirmation,
            discovered_specs=self._discovered_custom_specs(),
        )
        await self._coordinator.acquire(self.provider_id, spec.tag, operation="load")
        try:
            await self._ensure_model_running(spec.tag)
            self._selected_model = spec.tag
            return {
                "success": True,
                "loaded_model": self._loaded_model,
                "provider": self.provider_id,
                "single_residence_guaranteed": True,
            }
        finally:
            self._coordinator.release()

    async def unload_model(self, model_name: str) -> bool:
        if self.loaded_model != model_name:
            return False
        await self.shutdown()
        return True

    async def switch_model(
        self,
        model_name: str,
        is_explicit_confirmation: bool = False,
    ) -> Dict[str, Any]:
        spec = validate_chat_model(
            model_name,
            is_explicit_confirmation=is_explicit_confirmation,
            discovered_specs=self._discovered_custom_specs(),
        )
        await self._coordinator.acquire(self.provider_id, spec.tag, operation="switch")
        try:
            if not self.binary_path.is_file():
                raise ConnectionError(f"Embedded runtime binary missing at {self.binary_path}")

            gguf_path = self._resolve_model(spec.tag)
            if gguf_path is None:
                raise FileNotFoundError(
                    f"Model '{spec.tag}' has no local GGUF file. Automatic downloading is disabled."
                )

            if self.loaded_model and self.loaded_model != spec.tag:
                await self.shutdown()

            self._selected_model = spec.tag
            return {
                "success": True,
                "selected_model": spec.tag,
                "display_name": spec.display_name,
                "role": spec.role,
                "role_label": spec.role_label,
                "is_resident": (self.loaded_model == spec.tag),
                "is_mock": False,
                "provider": "embedded",
            }
        finally:
            self._coordinator.release()

    async def generate_response(
        self,
        messages: List[Dict[str, str]],
        model_name: Optional[str] = None,
        temperature: float = 0.7,
        max_tokens: int = 256,
        is_explicit_confirmation: bool = False,
    ) -> Dict[str, Any]:
        spec = validate_chat_model(
            model_name,
            is_explicit_confirmation=is_explicit_confirmation,
            discovered_specs=self._discovered_custom_specs(),
        )
        target_model = spec.tag
        await self._coordinator.acquire(self.provider_id, target_model)
        try:
            await self._ensure_model_running(target_model)
            prepared = inject_system_prompt(messages, spec)
            payload = {
                "model": target_model,
                "messages": prepared,
                "stream": False,
                "temperature": temperature,
                "max_tokens": max_tokens,
            }

            t0 = time.time()
            async with httpx.AsyncClient(
                timeout=httpx.Timeout(connect=5.0, read=60.0, write=5.0, pool=5.0),
                trust_env=False,
            ) as client:
                try:
                    resp = await client.post(f"{self.base_url}/v1/chat/completions", json=payload)
                except httpx.ConnectError as exc:
                    raise ConnectionError(f"Failed to connect to embedded runtime on {self.base_url}") from exc
                except httpx.TimeoutException as exc:
                    raise TimeoutError("Embedded inference timed out") from exc

            if resp.status_code != 200:
                raise RuntimeError(f"Embedded runtime returned HTTP {resp.status_code}: {resp.text}")

            data = resp.json()
            self._selected_model = target_model
            choices = data.get("choices") or []
            reply = choices[0].get("message", {}).get("content", "") if choices else ""
            usage = data.get("usage") or {}
            timings = data.get("timings") or {}
            tps = round(float(timings.get("predicted_per_second", 0.0)), 1) if timings else 0.0

            return {
                "provider": self.provider_id,
                "model": target_model,
                "role": spec.role,
                "reply": reply,
                "is_mock_response": False,
                "usage": {
                    "prompt_tokens": usage.get("prompt_tokens", 0),
                    "completion_tokens": usage.get("completion_tokens", 0),
                    "total_tokens": usage.get("total_tokens", 0),
                    "tokens_per_second": tps,
                    "duration_seconds": round(time.time() - t0, 2),
                },
            }
        finally:
            self._coordinator.release()

    async def stream_response(
        self,
        messages: List[Dict[str, str]],
        model_name: Optional[str] = None,
        is_explicit_confirmation: bool = False,
    ) -> AsyncGenerator[Dict[str, Any], None]:
        spec = validate_chat_model(
            model_name,
            is_explicit_confirmation=is_explicit_confirmation,
            discovered_specs=self._discovered_custom_specs(),
        )
        target_model = spec.tag
        await self._coordinator.acquire(self.provider_id, target_model)
        try:
            await self._ensure_model_running(target_model)
            prepared = inject_system_prompt(messages, spec)
            stream_max_tokens = (
                768
                if spec.role in ("coding_assistant", "restricted_coding", "restricted_reasoning")
                else 512
            )
            payload = {
                "model": target_model,
                "messages": prepared,
                "stream": True,
                "temperature": 0.7,
                "max_tokens": stream_max_tokens,
            }

            async with httpx.AsyncClient(
                timeout=httpx.Timeout(connect=5.0, read=60.0, write=5.0, pool=5.0),
                trust_env=False,
            ) as client:
                try:
                    async with client.stream("POST", f"{self.base_url}/v1/chat/completions", json=payload) as response:
                        if response.status_code != 200:
                            raise RuntimeError(f"Embedded stream error HTTP {response.status_code}")

                        self._selected_model = target_model
                        emitted_tokens = 0
                        hit_token_limit = False
                        start_t = time.monotonic()

                        async for line in response.aiter_lines():
                            trimmed = line.strip()
                            if not trimmed or not trimmed.startswith("data:"):
                                continue
                            raw_json = trimmed[5:].strip()
                            if raw_json == "[DONE]":
                                elapsed_ms = max(1.0, (time.monotonic() - start_t) * 1000.0)
                                tps = round(emitted_tokens / (elapsed_ms / 1000.0), 1)
                                yield {
                                    "token": "",
                                    "done": True,
                                    "model": target_model,
                                    "role": spec.role,
                                    "provider": self.provider_id,
                                    "is_mock": False,
                                    "eval_count": emitted_tokens,
                                    "eval_duration_ms": round(elapsed_ms, 1),
                                    "tokens_per_second": tps,
                                    "truncated": hit_token_limit,
                                }
                                return

                            try:
                                chunk = json.loads(raw_json)
                            except json.JSONDecodeError:
                                continue

                            choices = chunk.get("choices") or []
                            if choices and choices[0].get("finish_reason") == "length":
                                hit_token_limit = True
                            delta = choices[0].get("delta", {}).get("content", "") if choices else ""
                            if delta:
                                emitted_tokens += 1
                                yield {
                                    "token": delta,
                                    "done": False,
                                    "model": target_model,
                                    "role": spec.role,
                                    "provider": self.provider_id,
                                    "is_mock": False,
                                }
                except httpx.ConnectError as exc:
                    raise ConnectionError(f"Failed to connect to embedded runtime on {self.base_url}") from exc
                except httpx.TimeoutException as exc:
                    raise TimeoutError("Embedded stream inference timed out") from exc
                except asyncio.CancelledError:
                    raise
        finally:
            self._coordinator.release()
