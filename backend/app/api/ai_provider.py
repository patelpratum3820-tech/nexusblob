"""
AI Provider API endpoints for NEXUS.
Phase 2.4: Safe Multi-Model AI Integration, Backend Validation, Concurrency Locking,
Resource Admission Gating, SSE Streaming, and Clean Upstream Cancellation.
"""
from collections import OrderedDict
from fastapi import APIRouter, HTTPException, Request
from starlette.responses import StreamingResponse
from pydantic import BaseModel
from typing import List, Dict, Any, Optional, AsyncGenerator, Tuple
from contextlib import aclosing
import hashlib
import json
import asyncio
import time
import python_multipart.multipart as mp
from app.core.security import get_expected_session_token
from app.db.database import (
    clear_recovery_record_strict,
    write_recovery_record_strict,
)
from app.services.ai.base import BaseAIProvider
from app.services.ai.factory import AIProviderFactory
from app.services.ai.benchmarks import (
    TASK_DEFINITIONS,
    compute_auto_task_assignments,
    load_saved_benchmarks,
    load_task_assignments,
    run_local_model_benchmarks,
    save_task_assignments,
)
from app.services.ai.ollama import (
    EmptyVisionReplyError,
    PreSendCancelledError,
    UpstreamCancellationConfirmedError,
)
from app.services.ai.setup import (
    get_hardware_setup_status,
    issue_model_lifecycle_intent,
    pull_and_benchmark_catalog_model,
    remove_installed_model,
    set_setup_dismissed,
    update_installed_model,
)
from app.services.ai.registry import (
    ConfirmationRequiredError,
    MODEL_REGISTRY,
    ModelSpec,
    build_custom_model_spec,
    validate_chat_model,
)
from app.services.ai.task_router import recommend_model_route, recommend_vision_model
from app.services.ai.vision_decoder import (
    MAX_IMAGE_INPUT_BYTES,
    ImageValidationError,
    decode_and_normalize_image_isolated,
)
from app.services.timeline import record_timeline_event

async def _validate_request_model(model_name: Optional[str], is_explicit_confirmation: bool = False) -> ModelSpec:
    target = (model_name or "").strip()
    if not target or target in MODEL_REGISTRY:
        return validate_chat_model(model_name, is_explicit_confirmation=is_explicit_confirmation)

    # Check active provider's locally discovered custom models (.gguf or installed Ollama tags)
    try:
        cat = await provider.get_catalog_status()
        discovered = {
            m["name"]: build_custom_model_spec(m["name"], size_gb=m.get("size_gb"))
            for m in cat.get("models", [])
            if isinstance(m, dict) and m.get("name") and m.get("is_installed")
        }
    except Exception:
        discovered = {}

    return validate_chat_model(
        model_name,
        is_explicit_confirmation=is_explicit_confirmation,
        discovered_specs=discovered,
    )
from app.services.resource_mgr import ResourceManager

router = APIRouter(prefix="/api/ai", tags=["AI Provider"])
factory = AIProviderFactory.get_instance()
resource_mgr = ResourceManager.get_instance()


class ChatMessage(BaseModel):
    role: str
    content: str


class ChatRequest(BaseModel):
    messages: List[ChatMessage]
    model_name: Optional[str] = "gemma3:1b"
    temperature: Optional[float] = 0.7
    max_tokens: Optional[int] = 256
    is_explicit_confirmation: Optional[bool] = False


class LoadModelRequest(BaseModel):
    model_name: str
    is_explicit_confirmation: Optional[bool] = False
    confirm_external_unload: Optional[bool] = False


class SwitchModelRequest(BaseModel):
    model_name: str
    is_explicit_confirmation: Optional[bool] = False


class ProviderModeRequest(BaseModel):
    mode: str  # "auto", "embedded", "ollama", "mock"


class RouteDecisionRequest(BaseModel):
    prompt: str = ""
    current_model: str = "gemma3:1b"
    auto_routing: bool = True
    active_tab: str = "chat"
    has_code_context: bool = False


class BenchmarkRunRequest(BaseModel):
    model_names: Optional[List[str]] = None


class TaskAssignmentsRequest(BaseModel):
    mode: str = "auto"  # "auto" | "manual"
    assignments: Optional[Dict[str, str]] = None


class SetupDismissRequest(BaseModel):
    dismissed: bool = True


class ConfirmIntentRequest(BaseModel):
    action: str  # "pull" | "update" | "remove"
    model_tag: str


class SetupPullRequest(BaseModel):
    model_tag: str
    confirm_license: bool = False
    confirmation_token: Optional[str] = None
    run_benchmark: bool = True


class SetupUpdateRequest(BaseModel):
    model_tag: str
    confirm_overwrite: bool = False
    confirmation_token: Optional[str] = None


class SetupRemoveRequest(BaseModel):
    model_tag: str
    confirm_tag: str = ""
    confirm_delete: bool = False
    confirmation_token: Optional[str] = None


class IdleUnloadRequest(BaseModel):
    idle_seconds: int = 300
    reason: str = "mini_mode_idle"


class DynamicAIProviderProxy(BaseAIProvider):
    """
    Transparent proxy exposing the active AI provider (Ollama, Embedded GGUF, or Mock).
    Delegates ownership state directly to the authoritative underlying provider
    without maintaining stale shadow copies.
    """
    def __init__(self, provider_factory: AIProviderFactory):
        self._factory = provider_factory
        self._preferred_selected_model: Optional[str] = None

    async def _resolve_provider_for_model(self, model_name: Optional[str]) -> BaseAIProvider:
        if self._factory.mode in ("mock", "ollama", "embedded"):
            return await self._factory.get_active_provider()

        target = (model_name or "").strip() or "gemma3:1b"
        ollama = self._factory.ollama_provider
        embedded = self._factory.embedded_provider

        ollama_avail = await ollama.is_available()
        embedded_avail = await embedded.is_available()

        if target.startswith("gguf:") and embedded_avail:
            return embedded

        if ollama_avail:
            try:
                ollama_models = await ollama.list_models()
                ollama_names = {m.get("name") for m in ollama_models if isinstance(m, dict)}
                if not ollama_names or target in ollama_names:
                    return ollama
            except Exception:
                return ollama

        if embedded_avail and embedded._resolve_model(target) is not None:
            return embedded

        return await self._factory.get_active_provider()

    async def _enforce_single_residence_before(self, target_prov: BaseAIProvider) -> None:
        if self._factory.mode != "auto":
            return
        ollama = self._factory.ollama_provider
        embedded = self._factory.embedded_provider
        if target_prov is ollama and embedded.loaded_model is not None:
            await embedded.shutdown()
        elif target_prov is embedded and getattr(ollama, "_nexus_managed_model", None):
            try:
                await ollama.unload_model(ollama._nexus_managed_model)
            except Exception:
                pass

    def _sync_owner(self) -> BaseAIProvider:
        if self._factory.mode == "mock":
            return self._factory.mock_provider
        if self._factory.mode == "embedded":
            return self._factory.embedded_provider
        if self._factory.mode == "ollama":
            return self._factory.ollama_provider
        active_id = self._factory.coordinator.active_provider_id
        if active_id == "embedded":
            return self._factory.embedded_provider
        if active_id == "mock":
            return self._factory.mock_provider
        if active_id == "ollama":
            return self._factory.ollama_provider
        if self._factory.embedded_provider.loaded_model is not None:
            return self._factory.embedded_provider
        return self._factory.ollama_provider

    @property
    def provider_id(self) -> str:
        return self._sync_owner().provider_id

    @property
    def display_name(self) -> str:
        return self._sync_owner().display_name

    @property
    def loaded_model(self) -> Optional[str]:
        if self._factory.mode == "mock":
            return self._factory.mock_provider.loaded_model
        if self._factory.mode == "embedded":
            return self._factory.embedded_provider.loaded_model
        if self._factory.mode == "ollama":
            return self._factory.ollama_provider.loaded_model
        if self._factory.ollama_provider.loaded_model is not None:
            return self._factory.ollama_provider.loaded_model
        if self._factory.embedded_provider.loaded_model is not None:
            return self._factory.embedded_provider.loaded_model
        return self._factory.mock_provider.loaded_model

    async def is_available(self) -> bool:
        active = await self._factory.get_active_provider()
        return await active.is_available()

    async def get_version(self) -> Optional[str]:
        return await self._factory.ollama_provider.get_version()

    async def detect_hardware(self) -> Dict[str, Any]:
        active = await self._factory.get_active_provider()
        return await active.detect_hardware()

    async def list_models(self) -> List[Dict[str, Any]]:
        if self._factory.mode in ("mock", "ollama", "embedded"):
            active = await self._factory.get_active_provider()
            return await active.list_models()
        cat = await self.get_catalog_status()
        return [m for m in cat.get("models", []) if m.get("is_installed")]

    async def get_catalog_status(self) -> Dict[str, Any]:
        if self._factory.mode in ("mock", "ollama", "embedded"):
            active = await self._factory.get_active_provider()
            return await active.get_catalog_status()

        ollama = self._factory.ollama_provider
        embedded = self._factory.embedded_provider
        ollama_avail = await ollama.is_available()
        embedded_avail = await embedded.is_available()

        if not ollama_avail and not embedded_avail:
            return await self._factory.mock_provider.get_catalog_status()

        if ollama_avail and not embedded_avail:
            return await ollama.get_catalog_status()

        if embedded_avail and not ollama_avail:
            return await embedded.get_catalog_status()

        # Merge Ollama models + local backend/models/*.gguf models cleanly
        ollama_cat = await ollama.get_catalog_status()
        embed_cat = await embedded.get_catalog_status()

        embed_by_name = {
            m["name"]: m
            for m in embed_cat.get("models", [])
            if isinstance(m, dict) and m.get("name")
        }
        merged_models: List[Dict[str, Any]] = []
        seen: set[str] = set()

        for m in ollama_cat.get("models", []):
            name = m.get("name")
            if not name:
                continue
            seen.add(name)
            em = embed_by_name.get(name)
            if not m.get("is_installed") and em and em.get("is_installed"):
                m = {
                    **m,
                    "is_installed": True,
                    "size_gb": em.get("size_gb"),
                    "is_resident": bool(em.get("is_resident")),
                    "is_loaded": bool(em.get("is_loaded")),
                    "ownership": em.get("ownership"),
                    "provider": "embedded",
                }
            elif em and em.get("is_resident"):
                m = {
                    **m,
                    "is_resident": True,
                    "is_loaded": True,
                    "ownership": em.get("ownership"),
                    "provider": "embedded",
                }
            merged_models.append(m)

        for name, em in embed_by_name.items():
            if name not in seen and em.get("is_installed"):
                seen.add(name)
                merged_models.append(em)

        selected = self._preferred_selected_model or ollama_cat.get("selected_model") or embed_cat.get("selected_model")
        for m in merged_models:
            m["is_selected"] = (m.get("name") == selected)

        return {
            **ollama_cat,
            "embedded_available": True,
            "selected_model": selected,
            "nexus_managed_model": embed_cat.get("nexus_managed_model") or ollama_cat.get("nexus_managed_model"),
            "models": merged_models,
        }

    async def load_model(self, model_name: str, is_explicit_confirmation: bool = False) -> Dict[str, Any]:
        target_prov = await self._resolve_provider_for_model(model_name)
        await self._enforce_single_residence_before(target_prov)
        res = await target_prov.load_model(model_name, is_explicit_confirmation)
        if res.get("success"):
            self._preferred_selected_model = res.get("loaded_model") or model_name
        return res

    async def unload_model(self, model_name: str) -> bool:
        active = await self._factory.get_active_provider()
        if active.provider_id == "mock":
            return await self._factory.mock_provider.unload_model(model_name)
        if active.provider_id == "embedded":
            unloaded = await self._factory.embedded_provider.unload_model(model_name)
            if not unloaded and self._factory.mock_provider.loaded_model == model_name:
                return await self._factory.mock_provider.unload_model(model_name)
            return unloaded
        unloaded = await self._factory.ollama_provider.unload_model(model_name)
        if not unloaded and self._factory.embedded_provider.loaded_model == model_name:
            return await self._factory.embedded_provider.unload_model(model_name)
        if not unloaded and self._factory.mock_provider.loaded_model == model_name:
            return await self._factory.mock_provider.unload_model(model_name)
        return unloaded

    async def switch_model(self, model_name: str, is_explicit_confirmation: bool = False) -> Dict[str, Any]:
        target_prov = await self._resolve_provider_for_model(model_name)
        await self._enforce_single_residence_before(target_prov)
        res = await target_prov.switch_model(model_name, is_explicit_confirmation)
        if res.get("success"):
            self._preferred_selected_model = res.get("selected_model") or model_name
        return res

    async def generate_response(
        self,
        messages: List[Dict[str, str]],
        model_name: Optional[str] = None,
        temperature: float = 0.7,
        max_tokens: int = 256,
        is_explicit_confirmation: bool = False
    ) -> Dict[str, Any]:
        target_prov = await self._resolve_provider_for_model(model_name)
        await self._enforce_single_residence_before(target_prov)
        return await target_prov.generate_response(
            messages,
            model_name,
            temperature,
            max_tokens,
            is_explicit_confirmation=is_explicit_confirmation,
        )

    async def stream_response(
        self,
        messages: List[Dict[str, str]],
        model_name: Optional[str] = None,
        is_explicit_confirmation: bool = False
    ) -> AsyncGenerator[Dict[str, Any], None]:
        target_prov = await self._resolve_provider_for_model(model_name)
        await self._enforce_single_residence_before(target_prov)
        async with aclosing(
            target_prov.stream_response(
                messages,
                model_name,
                is_explicit_confirmation=is_explicit_confirmation,
            )
        ) as stream:
            async for chunk in stream:
                yield chunk


provider = DynamicAIProviderProxy(factory)


@router.get("/status")
async def get_provider_status():
    """Returns current active provider, live Ollama availability, and fallback transparency."""
    return await factory.get_status()


@router.get("/hardware")
async def get_hardware_info():
    """Returns detected hardware profile."""
    return await provider.detect_hardware()


@router.get("/models")
async def list_models():
    """Returns discovered installed models from live Ollama or visible mock fallback."""
    return await provider.list_models()


@router.get("/catalog")
async def get_model_catalog():
    """
    Returns full model role catalog distinguishing installed models,
    currently resident models, ownership, confirmation gates, and active generation lock.
    """
    return await provider.get_catalog_status()


@router.post("/route-decision")
async def get_route_decision(req: RouteDecisionRequest):
    """Deterministically select and explain which local model fits the current prompt."""
    catalog = await provider.get_catalog_status()
    return recommend_model_route(
        prompt=req.prompt,
        catalog_models=catalog.get("models", []),
        current_model=req.current_model,
        auto_routing=req.auto_routing,
        active_tab=req.active_tab,
        has_code_context=req.has_code_context,
        resource_mgr=resource_mgr,
    )


@router.get("/benchmarks")
async def get_benchmarks():
    """Return saved per-PC model benchmark results alongside installed catalog models."""
    catalog = await provider.get_catalog_status()
    return {
        "benchmarks": load_saved_benchmarks(),
        "models": catalog.get("models", []),
        "task_definitions": TASK_DEFINITIONS,
    }


@router.post("/benchmarks/run")
async def trigger_benchmarks(req: BenchmarkRunRequest):
    """Run timed on-demand local benchmarks ONLY when explicitly triggered from Settings."""
    if factory.coordinator.is_locked:
        raise HTTPException(
            status_code=409,
            detail="Cannot run benchmarks while AI generation or model switching is active.",
        )
    try:
        return await run_local_model_benchmarks(provider, resource_mgr, model_names=req.model_names)
    except ValueError as exc:
        raise HTTPException(status_code=400, detail=str(exc))


@router.get("/task-assignments")
async def get_task_assignments():
    """Return saved manual/auto task-to-model assignments and deterministic criteria recommendations."""
    catalog = await provider.get_catalog_status()
    saved = load_task_assignments()
    recommended_auto = compute_auto_task_assignments(
        catalog.get("models", []),
        benchmarks_map=load_saved_benchmarks(),
        resource_mgr=resource_mgr,
    )
    return {
        "saved": saved,
        "recommended_auto": recommended_auto,
        "task_definitions": TASK_DEFINITIONS,
        "models": catalog.get("models", []),
    }


@router.post("/task-assignments")
async def update_task_assignments(req: TaskAssignmentsRequest):
    """Save manual task-to-model rules or compute & persist Auto criteria+benchmark ranking."""
    catalog = await provider.get_catalog_status()
    if req.mode == "auto":
        auto_plan = compute_auto_task_assignments(
            catalog.get("models", []),
            benchmarks_map=load_saved_benchmarks(),
            resource_mgr=resource_mgr,
        )
        saved = save_task_assignments({
            "mode": "auto",
            "assignments": auto_plan["assignments"],
            "reasons": auto_plan["reasons"],
        })
        return {"saved": saved, "recommended_auto": auto_plan, "task_definitions": TASK_DEFINITIONS}

    if req.mode != "manual":
        raise HTTPException(status_code=400, detail="Mode must be 'auto' or 'manual'.")

    clean_map: Dict[str, str] = {}
    reasons: Dict[str, str] = {}
    for task_key, model_tag in (req.assignments or {}).items():
        try:
            spec = await _validate_request_model(model_tag, is_explicit_confirmation=True)
        except ValueError as exc:
            raise HTTPException(status_code=400, detail=str(exc))
        clean_map[task_key] = spec.tag
        reasons[task_key] = f"User assigned {spec.display_name} manually."

    saved = save_task_assignments({"mode": "manual", "assignments": clean_map, "reasons": reasons})
    auto_plan = compute_auto_task_assignments(
        catalog.get("models", []),
        benchmarks_map=load_saved_benchmarks(),
        resource_mgr=resource_mgr,
    )
    return {"saved": saved, "recommended_auto": auto_plan, "task_definitions": TASK_DEFINITIONS}


@router.get("/setup/status")
async def get_setup_status():
    """Return live host hardware profile, shipped model catalog with licenses, and fit recommendations."""
    return await get_hardware_setup_status(provider, resource_mgr=resource_mgr)


@router.post("/setup/dismiss")
def dismiss_setup(req: SetupDismissRequest):
    """Persist whether the first-run hardware setup banner has been dismissed."""
    return {"setup_dismissed": set_setup_dismissed(bool(req.dismissed))}


@router.post("/setup/confirm-intent")
async def setup_confirm_intent(req: ConfirmIntentRequest):
    """Issue a short-lived, single-use backend HMAC confirmation token for pull/update/remove."""
    try:
        return await issue_model_lifecycle_intent(
            action=req.action,
            model_tag=req.model_tag,
            provider=provider,
            resource_mgr=resource_mgr,
        )
    except ValueError as exc:
        raise HTTPException(status_code=400, detail=str(exc))
    except ConnectionError as exc:
        raise HTTPException(status_code=503, detail=str(exc))
    except RuntimeError as exc:
        raise HTTPException(status_code=409, detail=str(exc))


@router.post("/setup/pull")
async def setup_pull_model(req: SetupPullRequest):
    """
    Pull a model from the shipped catalog via local Ollama ONLY after license confirmation
    and a verified one-time backend HMAC confirmation token.
    """
    try:
        return await pull_and_benchmark_catalog_model(
            model_tag=req.model_tag,
            confirm_license=req.confirm_license,
            confirmation_token=req.confirmation_token,
            run_benchmark=req.run_benchmark,
            provider=provider,
            factory=factory,
            resource_mgr=resource_mgr,
        )
    except PermissionError as exc:
        raise HTTPException(status_code=403, detail=str(exc))
    except ValueError as exc:
        raise HTTPException(status_code=400, detail=str(exc))
    except ConnectionError as exc:
        raise HTTPException(status_code=503, detail=str(exc))
    except RuntimeError as exc:
        raise HTTPException(status_code=409, detail=str(exc))
    except TimeoutError as exc:
        raise HTTPException(status_code=504, detail=str(exc))


@router.post("/setup/update")
async def setup_update_model(req: SetupUpdateRequest):
    """Update an installed model tag after explicit weight-replacement confirmation + HMAC token."""
    try:
        return await update_installed_model(
            model_tag=req.model_tag,
            confirm_overwrite=req.confirm_overwrite,
            confirmation_token=req.confirmation_token,
            factory=factory,
            resource_mgr=resource_mgr,
        )
    except PermissionError as exc:
        raise HTTPException(status_code=403, detail=str(exc))
    except ValueError as exc:
        raise HTTPException(status_code=400, detail=str(exc))
    except ConnectionError as exc:
        raise HTTPException(status_code=503, detail=str(exc))
    except RuntimeError as exc:
        raise HTTPException(status_code=409, detail=str(exc))
    except TimeoutError as exc:
        raise HTTPException(status_code=504, detail=str(exc))


@router.post("/setup/remove")
async def setup_remove_model(req: SetupRemoveRequest):
    """
    Safely delete an exact Ollama model tag after matching tag input + HMAC token.
    Refuses fail-closed if resident in /api/ps or quarantined.
    """
    try:
        return await remove_installed_model(
            model_tag=req.model_tag,
            confirm_tag=req.confirm_tag,
            confirm_delete=req.confirm_delete,
            confirmation_token=req.confirmation_token,
            factory=factory,
        )
    except PermissionError as exc:
        raise HTTPException(status_code=403, detail=str(exc))
    except ValueError as exc:
        raise HTTPException(status_code=400, detail=str(exc))
    except FileNotFoundError as exc:
        raise HTTPException(status_code=404, detail=str(exc))
    except ConnectionError as exc:
        raise HTTPException(status_code=503, detail=str(exc))
    except RuntimeError as exc:
        raise HTTPException(status_code=409, detail=str(exc))
    except TimeoutError as exc:
        raise HTTPException(status_code=504, detail=str(exc))


@router.get("/quarantine")
async def get_quarantine_state(recheck: bool = False):
    """Read-only coordinator quarantine inspection (optional authoritative process-tree recheck)."""
    if recheck:
        await factory.coordinator.recheck_quarantine()
    return factory.coordinator.get_quarantine_status()


@router.get("/running-unowned")
async def list_running_unowned():
    """Inspects running models in Ollama /api/ps without claiming ownership or unloading."""
    try:
        return await factory.ollama_provider.inspect_running_models()
    except RuntimeError as e:
        raise HTTPException(status_code=503, detail=str(e))


@router.post("/mode")
def set_provider_mode(req: ProviderModeRequest):
    """Switch active provider mode between 'auto', 'embedded', 'ollama', and 'mock'."""
    try:
        factory.set_mode(req.mode)
    except ValueError as e:
        raise HTTPException(status_code=400, detail=str(e))
    except RuntimeError as e:
        raise HTTPException(status_code=409, detail=str(e))
    return {"status": "updated", "mode": factory.mode}


def _assert_not_quarantined() -> None:
    if factory.coordinator.is_quarantined:
        raise HTTPException(
            status_code=409,
            detail=factory.coordinator.quarantine_reason
            or "Previous Ollama upstream inference may still be active; NEXUS is quarantined fail-closed.",
        )


@router.post("/switch")
async def switch_model(req: SwitchModelRequest):
    """
    Validate and safely switch the selected active chat model.
    Enforces quarantine guard, allowlist, explicit confirmation for Phi-4, resource admission,
    and active generation lock.
    """
    _assert_not_quarantined()
    try:
        spec = await _validate_request_model(req.model_name, is_explicit_confirmation=bool(req.is_explicit_confirmation))
    except ConfirmationRequiredError as e:
        raise HTTPException(status_code=403, detail=str(e))
    except ValueError as e:
        raise HTTPException(status_code=400, detail=str(e))

    admitted, reason = resource_mgr.check_inference_admission(min_ram_override_gb=spec.min_ram_gb)
    if not admitted:
        raise HTTPException(status_code=429, detail=reason)

    try:
        return await provider.switch_model(spec.tag, is_explicit_confirmation=bool(req.is_explicit_confirmation))
    except FileNotFoundError as e:
        raise HTTPException(status_code=404, detail=str(e))
    except RuntimeError as e:
        raise HTTPException(status_code=409, detail=str(e))
    except ConnectionError as e:
        raise HTTPException(status_code=503, detail=str(e))


def _sanitize_chat_history_for_llm(messages: List[Dict[str, str]]) -> List[Dict[str, str]]:
    """
    Exclude synthetic NEXUS notice/error turns from prior assistant context so small local
    models never parrot old '[Notice: ...]' or '[Inference error: ...]' messages on new turns.
    """
    filtered: List[Dict[str, str]] = []
    for m in messages:
        role = (m.get("role") or "").strip().lower()
        content = (m.get("content") or "").strip()
        if role == "assistant" and (
            content.startswith("[Notice:")
            or content.startswith("[Inference error:")
            or content == "[Stopped]"
        ):
            continue
        filtered.append(m)
    return filtered or messages[-1:]


@router.post("/chat")
async def chat_inference(req: ChatRequest):
    """
    Synchronous non-streaming inference.
    Enforces quarantine guard, backend model validation, Phi-4 confirmation, resource admission, and concurrency lock.
    """
    _assert_not_quarantined()
    try:
        spec = await _validate_request_model(req.model_name, is_explicit_confirmation=bool(req.is_explicit_confirmation))
    except ConfirmationRequiredError as e:
        raise HTTPException(status_code=403, detail=str(e))
    except ValueError as e:
        raise HTTPException(status_code=400, detail=str(e))

    # Resource Admission Gate (uses 4.0 GB floor for Phi-4, >= 2.0 GB otherwise)
    admitted, reason = resource_mgr.check_inference_admission(min_ram_override_gb=spec.min_ram_gb)
    if not admitted:
        raise HTTPException(status_code=429, detail=reason)

    msgs = _sanitize_chat_history_for_llm([{"role": m.role, "content": m.content} for m in req.messages])
    try:
        return await provider.generate_response(
            msgs,
            spec.tag,
            req.temperature,
            req.max_tokens or 256,
            is_explicit_confirmation=bool(req.is_explicit_confirmation),
        )
    except ConfirmationRequiredError as e:
        raise HTTPException(status_code=403, detail=str(e))
    except ValueError as e:
        raise HTTPException(status_code=400, detail=str(e))
    except FileNotFoundError as e:
        raise HTTPException(status_code=404, detail=str(e))
    except RuntimeError as e:
        # Active generation conflict or ownership conflict
        raise HTTPException(status_code=409, detail=str(e))
    except (ConnectionError, TimeoutError) as e:
        raise HTTPException(status_code=503, detail=str(e))


@router.post("/stream")
async def stream_chat(req: ChatRequest, request: Request):
    """
    Progressive Server-Sent Events (SSE) streaming endpoint.
    Enforces quarantine guard, backend model validation, Phi-4 confirmation, resource admission,
    concurrency locking, and guaranteed upstream socket cleanup on disconnect.
    """
    if factory.coordinator.is_quarantined:
        q_msg = (
            factory.coordinator.quarantine_reason
            or "Previous Ollama operation is unresolved; NEXUS is quarantined fail-closed."
        )
        async def _quarantine_err():
            yield f"data: {json.dumps({'error': q_msg, 'done': True, 'concurrency_or_ownership_error': True})}\n\n"
        return StreamingResponse(_quarantine_err(), media_type="text/event-stream")

    # 1. Backend Model Validation (never trusts frontend alone)
    try:
        spec = await _validate_request_model(req.model_name, is_explicit_confirmation=bool(req.is_explicit_confirmation))
    except ConfirmationRequiredError as e:
        err_msg = str(e)
        async def _confirm_err():
            yield f"data: {json.dumps({'error': err_msg, 'done': True, 'confirmation_required': True})}\n\n"
        return StreamingResponse(_confirm_err(), media_type="text/event-stream")
    except ValueError as e:
        err_msg = str(e)
        async def _val_err():
            yield f"data: {json.dumps({'error': err_msg, 'done': True, 'validation_error': True})}\n\n"
        return StreamingResponse(_val_err(), media_type="text/event-stream")

    # 2. Resource Admission Gate (4.0 GB minimum for Phi-4, >= 2.0 GB otherwise)
    admitted, reason = resource_mgr.check_inference_admission(min_ram_override_gb=spec.min_ram_gb)
    if not admitted:
        async def _error_stream():
            yield f"data: {json.dumps({'error': reason, 'done': True, 'admission_rejected': True})}\n\n"
        return StreamingResponse(_error_stream(), media_type="text/event-stream")

    msgs = _sanitize_chat_history_for_llm([{"role": m.role, "content": m.content} for m in req.messages])

    async def event_generator():
        try:
            async with aclosing(
                provider.stream_response(
                    msgs,
                    spec.tag,
                    is_explicit_confirmation=bool(req.is_explicit_confirmation),
                )
            ) as stream:
                async for chunk in stream:
                    if await request.is_disconnected():
                        break
                    yield f"data: {json.dumps(chunk)}\n\n"
        except asyncio.CancelledError:
            # Clean task cancellation triggered by client abort; aclosing closes stream
            pass
        except ConfirmationRequiredError as e:
            yield f"data: {json.dumps({'error': str(e), 'done': True, 'confirmation_required': True})}\n\n"
        except ValueError as e:
            yield f"data: {json.dumps({'error': str(e), 'done': True, 'validation_error': True})}\n\n"
        except FileNotFoundError as e:
            yield f"data: {json.dumps({'error': str(e), 'done': True, 'model_missing': True})}\n\n"
        except RuntimeError as e:
            yield f"data: {json.dumps({'error': str(e), 'done': True, 'concurrency_or_ownership_error': True})}\n\n"
        except Exception as e:
            yield f"data: {json.dumps({'error': f'Inference error: {str(e)}', 'done': True})}\n\n"

    return StreamingResponse(
        event_generator(),
        media_type="text/event-stream",
        headers={
            "Cache-Control": "no-cache",
            "Connection": "keep-alive",
            "X-Accel-Buffering": "no"
        }
    )


@router.post("/load")
async def load_model(req: LoadModelRequest):
    """
    Legacy model load route guarded by quarantine check, Phase 2.4 allowlist, Phi-4 confirmation,
    resource admission, and active generation lock. Never reports success unless loaded.
    """
    _assert_not_quarantined()
    try:
        spec = await _validate_request_model(req.model_name, is_explicit_confirmation=bool(req.is_explicit_confirmation))
    except ConfirmationRequiredError as e:
        raise HTTPException(status_code=403, detail=str(e))
    except ValueError as e:
        raise HTTPException(status_code=400, detail=str(e))

    admitted, reason = resource_mgr.check_inference_admission(min_ram_override_gb=spec.min_ram_gb)
    if not admitted:
        raise HTTPException(status_code=429, detail=reason)

    try:
        res = await provider.load_model(spec.tag, bool(req.is_explicit_confirmation))
    except RuntimeError as e:
        raise HTTPException(status_code=409, detail=str(e))

    if not res.get("success"):
        raise HTTPException(status_code=400, detail=res.get("error", "Model load failed."))
    return res


@router.post("/unload")
async def unload_model(req: LoadModelRequest):
    """
    Safely unload a NEXUS-managed model when no generation is active or quarantined.
    Rejects with HTTP 409 Conflict if SharedGenerationCoordinator reports an active/quarantined operation.
    """
    active = await factory.get_active_provider()
    try:
        async with factory.coordinator.lease(active.provider_id, req.model_name, operation="unload"):
            if req.confirm_external_unload and hasattr(factory.ollama_provider, "unload_model_confirmed"):
                success = await factory.ollama_provider.unload_model_confirmed(req.model_name)
            else:
                success = await provider.unload_model(req.model_name)
            return {"status": "unloaded" if success else "failed", "model": req.model_name}
    except RuntimeError as e:
        raise HTTPException(status_code=409, detail=str(e))


MAX_VISION_HTTP_BODY_BYTES = 25 * 1024 * 1024
MAX_VISION_FIELD_BYTES = 64 * 1024
MAX_VISION_CACHE_ENTRIES = 24
MAX_VISION_CACHE_BYTES = 2 * 1024 * 1024


async def _parse_vision_multipart_in_memory(request: Request) -> Dict[str, Any]:
    """
    Stream HTTP multipart upload strictly into bounded in-memory buffers during ASGI `receive`.
    Avoids Starlette `MultiPartParser` / `SpooledTemporaryFile` so zero image bytes hit disk.
    """
    content_type = request.headers.get("content-type", "")
    ctype_val, options = mp.parse_options_header(content_type.encode("latin-1"))
    if ctype_val != b"multipart/form-data" or b"boundary" not in options:
        raise HTTPException(status_code=415, detail="Expected multipart/form-data upload with boundary.")

    content_len_hdr = request.headers.get("content-length")
    if content_len_hdr:
        try:
            if int(content_len_hdr) > MAX_VISION_HTTP_BODY_BYTES:
                raise HTTPException(
                    status_code=413,
                    detail=f"Vision upload exceeds {MAX_VISION_HTTP_BODY_BYTES // (1024 * 1024)} MB HTTP body limit.",
                )
        except ValueError:
            raise HTTPException(status_code=400, detail="Invalid Content-Length header.")

    boundary = options[b"boundary"]
    fields: Dict[str, str] = {}
    image_bytes: Optional[bytearray] = None

    part_count = 0
    cur_header_name = bytearray()
    cur_header_val = bytearray()
    cur_part_name: Optional[str] = None
    cur_is_file = False
    cur_buf = bytearray()

    def _flush_header() -> None:
        nonlocal cur_part_name, cur_is_file
        if not cur_header_name:
            return
        hname = bytes(cur_header_name).decode("latin-1").strip().lower()
        hval = bytes(cur_header_val).decode("latin-1")
        if hname == "content-disposition":
            _, disp_opts = mp.parse_options_header(hval.encode("latin-1"))
            name_b = disp_opts.get(b"name")
            cur_part_name = name_b.decode("utf-8", errors="replace") if name_b else None
            cur_is_file = (cur_part_name == "image") or (b"filename" in disp_opts)
        cur_header_name.clear()
        cur_header_val.clear()

    def on_part_begin() -> None:
        nonlocal part_count, cur_part_name, cur_is_file
        part_count += 1
        if part_count > 8:
            raise HTTPException(status_code=400, detail="Too many multipart fields in vision upload.")
        cur_part_name = None
        cur_is_file = False
        cur_header_name.clear()
        cur_header_val.clear()
        cur_buf.clear()

    def on_header_field(data: bytes, start: int, end: int) -> None:
        if len(cur_header_name) + (end - start) > 2048:
            raise HTTPException(status_code=400, detail="Multipart header name too large.")
        cur_header_name.extend(data[start:end])

    def on_header_value(data: bytes, start: int, end: int) -> None:
        if len(cur_header_val) + (end - start) > 4096:
            raise HTTPException(status_code=400, detail="Multipart header value too large.")
        cur_header_val.extend(data[start:end])

    def on_header_end() -> None:
        _flush_header()

    def on_part_data(data: bytes, start: int, end: int) -> None:
        limit = MAX_IMAGE_INPUT_BYTES if (cur_part_name == "image" or cur_is_file) else MAX_VISION_FIELD_BYTES
        if len(cur_buf) + (end - start) > limit:
            raise HTTPException(
                status_code=413,
                detail=f"Multipart field '{cur_part_name or 'part'}' exceeds memory limit.",
            )
        cur_buf.extend(data[start:end])

    def on_part_end() -> None:
        nonlocal image_bytes
        if cur_part_name == "image" or (cur_is_file and image_bytes is None):
            image_bytes = bytearray(cur_buf)
        elif cur_part_name:
            fields[cur_part_name] = bytes(cur_buf).decode("utf-8", errors="replace").strip()
        cur_buf.clear()

    parser = mp.MultipartParser(
        boundary,
        callbacks={
            "on_part_begin": on_part_begin,
            "on_header_field": on_header_field,
            "on_header_value": on_header_value,
            "on_header_end": on_header_end,
            "on_part_data": on_part_data,
            "on_part_end": on_part_end,
        },
        max_size=MAX_VISION_HTTP_BODY_BYTES,
    )

    total_received = 0
    async for chunk in request.stream():
        if not chunk:
            continue
        total_received += len(chunk)
        if total_received > MAX_VISION_HTTP_BODY_BYTES:
            raise HTTPException(
                status_code=413,
                detail=f"Vision upload body exceeded {MAX_VISION_HTTP_BODY_BYTES // (1024 * 1024)} MB streaming limit.",
            )
        parser.write(chunk)
    parser.finalize()

    if not image_bytes:
        raise HTTPException(status_code=400, detail="Missing 'image' payload in vision upload.")

    return {
        "fields": fields,
        "image_bytes": bytes(image_bytes),
    }


class VisionTaskManager:
    """
    Backend-owned lifecycle and idempotency controller for screen vision inference.
    HTTP client disconnect never cancels upstream Ollama execution or drops resource holds.
    """

    def __init__(self) -> None:
        self._entries: "OrderedDict[str, Dict[str, Any]]" = OrderedDict()
        self._shutting_down: bool = False

    @staticmethod
    def _session_digest() -> str:
        return hashlib.sha256(get_expected_session_token().encode("utf-8")).hexdigest()[:24]

    @staticmethod
    def _cache_key(session_digest: str, request_id: str) -> str:
        return f"{session_digest}:{request_id}"

    @staticmethod
    def _entry_byte_size(entry: Dict[str, Any]) -> int:
        res = entry.get("result")
        reply_sz = len(str(res.get("reply", "")).encode("utf-8")) if isinstance(res, dict) else 0
        chunks = entry.get("chunks")
        chunks_sz = sum(len(str(c).encode("utf-8")) for c in chunks) if isinstance(chunks, list) else 0
        return reply_sz + chunks_sz + len(str(entry.get("error") or "").encode("utf-8")) + 256

    def _evict_bounded_lru(self) -> None:
        total_bytes = sum(self._entry_byte_size(e) for e in self._entries.values())
        while len(self._entries) > MAX_VISION_CACHE_ENTRIES or total_bytes > MAX_VISION_CACHE_BYTES:
            victim_key = None
            for k, entry in self._entries.items():
                if entry.get("status") not in ("in_flight", "uncertain"):
                    victim_key = k
                    break
            if victim_key is None:
                break
            removed = self._entries.pop(victim_key)
            total_bytes -= self._entry_byte_size(removed)

    def _active_or_uncertain_conflict(self, excluding_key: Optional[str] = None) -> Optional[Dict[str, Any]]:
        for k, entry in self._entries.items():
            if k == excluding_key:
                continue
            if entry.get("status") in ("in_flight", "uncertain"):
                return entry
        return None

    @staticmethod
    def _broadcast(entry: Dict[str, Any], payload: Optional[Dict[str, Any]]) -> None:
        subs = list(entry.get("subscribers") or ())
        for q in subs:
            try:
                q.put_nowait(payload)
            except Exception:
                pass

    @staticmethod
    def _sanitize_history(history_json: Optional[str]) -> List[Dict[str, str]]:
        if not history_json or not history_json.strip():
            return []
        try:
            parsed = json.loads(history_json)
        except json.JSONDecodeError:
            return []
        if not isinstance(parsed, list):
            return []
        cleaned: List[Dict[str, str]] = []
        for item in parsed[-12:]:
            if not isinstance(item, dict):
                continue
            role = item.get("role")
            content = item.get("content")
            if role in ("user", "assistant") and isinstance(content, str) and content.strip():
                cleaned.append({"role": role, "content": content.strip()[:4000]})
        return cleaned

    async def _prepare_and_launch_job(
        self,
        *,
        request_id: str,
        prompt: str,
        capture_mode: str,
        raw_image_bytes: bytes,
        model_name: Optional[str],
        is_explicit_confirmation: bool,
        prefer_stream: bool,
        history_json: Optional[str] = None,
    ) -> Tuple[Dict[str, Any], bool]:
        """
        Validate request/image/model/idempotency and launch backend-owned asyncio.Task.
        Returns `(entry, is_completed_replay)`.
        """
        if self._shutting_down:
            raise HTTPException(status_code=503, detail="NEXUS backend is shutting down; vision requests disabled.")

        if factory.coordinator.is_quarantined:
            raise HTTPException(
                status_code=409,
                detail=factory.coordinator.quarantine_reason
                or "Previous Ollama operation termination is unresolved; AI requests are quarantined.",
            )

        clean_req_id = (request_id or "").strip()
        if not clean_req_id or len(clean_req_id) > 96:
            raise HTTPException(status_code=400, detail="Valid request_id is required.")

        clean_prompt = (prompt or "").strip()
        if not clean_prompt:
            raise HTTPException(status_code=400, detail="Please enter a question about the screen capture.")

        try:
            decoded = await asyncio.to_thread(decode_and_normalize_image_isolated, raw_image_bytes)
        except ImageValidationError as exc:
            raise HTTPException(status_code=exc.status_code, detail=str(exc))

        norm_png: bytes = decoded["normalized_bytes"]

        active_prov = await factory.get_active_provider()
        cat = await provider.get_catalog_status()
        models_list = cat.get("models", [])
        ollama_prov = factory.ollama_provider
        managed_tag = getattr(ollama_prov, "_nexus_managed_model", None) or getattr(
            factory.embedded_provider, "loaded_model", None
        )
        reclaimable_gb = 0.0
        if managed_tag and managed_tag != (model_name or "").strip():
            managed_entry = next((m for m in models_list if m.get("name") == managed_tag), None)
            if managed_entry and managed_entry.get("size_gb"):
                reclaimable_gb = float(managed_entry["size_gb"])
            elif managed_tag in MODEL_REGISTRY:
                reclaimable_gb = float(MODEL_REGISTRY[managed_tag].size_gb)
            else:
                reclaimable_gb = 1.0

        try:
            route = recommend_vision_model(
                catalog_models=models_list,
                requested_model=model_name,
                resource_mgr=resource_mgr,
                reclaimable_ram_gb=reclaimable_gb,
            )
        except ValueError as exc:
            raise HTTPException(status_code=400, detail=str(exc))

        target_model = route["selected_model"]
        if route.get("requires_confirmation") and not is_explicit_confirmation:
            raise HTTPException(
                status_code=403,
                detail=f"Vision model '{target_model}' requires explicit confirmation before loading.",
            )

        if not route.get("admitted"):
            raise HTTPException(status_code=429, detail=route.get("admission_note") or "Insufficient free memory.")

        sess = self._session_digest()
        ckey = self._cache_key(sess, clean_req_id)

        history_turns = self._sanitize_history(history_json)
        history_canon = json.dumps(history_turns, ensure_ascii=False, separators=(",", ":"))
        content_hash = hashlib.sha256(
            norm_png
            + b"\x00"
            + clean_prompt.encode("utf-8")
            + b"\x00"
            + target_model.encode("utf-8")
            + b"\x00"
            + capture_mode.encode("utf-8")
            + b"\x00"
            + history_canon.encode("utf-8")
        ).hexdigest()

        existing = self._entries.get(ckey)
        if existing is not None:
            if existing.get("content_hash") != content_hash:
                raise HTTPException(
                    status_code=409,
                    detail="Idempotency conflict: request_id was already bound to different prompt, image, or model.",
                )
            st = existing.get("status")
            if st == "completed" and existing.get("result") is not None:
                return existing, True
            if st == "in_flight" and existing.get("task") is not None:
                return existing, False
            if st == "uncertain":
                raise HTTPException(
                    status_code=409,
                    detail=existing.get("error") or "Upstream vision inference state is uncertain; inspect status.",
                )
            if st == "cancelled":
                raise HTTPException(
                    status_code=409,
                    detail="Previous vision request was cancelled; submit with a new attempt.",
                )

        other = self._active_or_uncertain_conflict(excluding_key=ckey)
        if other is not None:
            raise HTTPException(
                status_code=409,
                detail=(
                    f"Cannot start new vision request while request '{other.get('request_id')}' "
                    f"is '{other.get('status')}'."
                ),
            )
        if factory.coordinator.is_locked:
            raise HTTPException(
                status_code=409,
                detail=f"Cannot start vision inference while '{factory.coordinator.active_model}' is busy or quarantined.",
            )

        target_prov = await provider._resolve_provider_for_model(target_model)
        if not (hasattr(target_prov, "stream_vision_response") or hasattr(target_prov, "generate_vision_response")):
            if factory.mode in ("auto", "embedded") and not factory.coordinator.is_locked:
                if not await factory.ollama_provider.is_available():
                    # Best-effort single local Ollama auto-start with hidden window (never combines
                    # CREATE_NO_WINDOW with DETACHED_PROCESS, and always inherits OLLAMA_MODELS).
                    import os
                    import shutil
                    import subprocess
                    import sys
                    now_ts = time.monotonic()
                    last_ts = getattr(factory, "_last_ollama_autostart_ts", 0.0)
                    if (now_ts - last_ts) >= 30.0:
                        setattr(factory, "_last_ollama_autostart_ts", now_ts)
                        ollama_bin = shutil.which("ollama")
                        if ollama_bin:
                            try:
                                popen_kwargs: Dict[str, Any] = {
                                    "stdout": subprocess.DEVNULL,
                                    "stderr": subprocess.DEVNULL,
                                    "stdin": subprocess.DEVNULL,
                                    "env": os.environ.copy(),
                                }
                                if sys.platform == "win32":
                                    popen_kwargs["creationflags"] = getattr(subprocess, "CREATE_NO_WINDOW", 0x08000000)
                                    si = subprocess.STARTUPINFO()
                                    si.dwFlags |= subprocess.STARTF_USESHOWWINDOW
                                    si.wShowWindow = 0
                                    popen_kwargs["startupinfo"] = si
                                subprocess.Popen([ollama_bin, "serve"], **popen_kwargs)
                                for _ in range(7):
                                    await asyncio.sleep(0.5)
                                    if await factory.ollama_provider.is_available():
                                        break
                            except Exception:
                                pass
                if await factory.ollama_provider.is_available():
                    target_prov = factory.ollama_provider
        if not (hasattr(target_prov, "stream_vision_response") or hasattr(target_prov, "generate_vision_response")):
            raise HTTPException(
                status_code=400,
                detail=(
                    f"Screen vision requires Ollama (local vision engine), "
                    f"but active provider '{target_prov.provider_id}' is text-only. "
                    "Start Ollama or switch the AI engine to Ollama in Settings."
                ),
            )
        resolved_vision_prov = target_prov

        abort_event = asyncio.Event()
        entry: Dict[str, Any] = {
            "request_id": clean_req_id,
            "session_digest": sess,
            "content_hash": content_hash,
            "status": "in_flight",
            "model": target_model,
            "display_name": route.get("display_name") or target_model,
            "capture_mode": capture_mode,
            "normalized_dimensions": f"{decoded['width']}x{decoded['height']}",
            "upstream_sent": False,
            "abort_event": abort_event,
            "chunks": [],
            "subscribers": set(),
            "terminal_event": None,
            "result": None,
            "error": None,
            "task": None,
            "created_at": time.time(),
            "updated_at": time.time(),
        }
        self._entries[ckey] = entry
        self._entries.move_to_end(ckey)

        async def _run_job() -> Dict[str, Any]:
            def _mark_sent() -> None:
                entry["upstream_sent"] = True
                entry["updated_at"] = time.time()

            def _emit_error(status_code: int, message: str) -> None:
                err_evt = {
                    "event": "error",
                    "request_id": clean_req_id,
                    "status": entry["status"],
                    "status_code": status_code,
                    "error": message,
                    "uncertain": entry["status"] == "uncertain",
                    "retryable": entry["status"] == "retryable_failed",
                }
                entry["terminal_event"] = err_evt
                self._broadcast(entry, err_evt)
                self._broadcast(entry, None)

            try:
                target_prov = resolved_vision_prov
                await provider._enforce_single_residence_before(target_prov)
                if target_prov is factory.ollama_provider and factory.embedded_provider.loaded_model is not None:
                    await factory.embedded_provider.shutdown()
                msgs = [*history_turns, {"role": "user", "content": clean_prompt}]

                res: Optional[Dict[str, Any]] = None
                if prefer_stream and hasattr(target_prov, "stream_vision_response"):
                    async with aclosing(
                        target_prov.stream_vision_response(
                            msgs,
                            norm_png,
                            model_name=target_model,
                            request_id=clean_req_id,
                            abort_event=abort_event,
                            resource_mgr=resource_mgr,
                            write_recovery_fn=write_recovery_record_strict,
                            clear_recovery_fn=clear_recovery_record_strict,
                            mark_sent_fn=_mark_sent,
                            is_explicit_confirmation=is_explicit_confirmation,
                        )
                    ) as gen:
                        async for evt in gen:
                            if not isinstance(evt, dict):
                                continue
                            if evt.get("event") == "token":
                                tok = str(evt.get("token") or "")
                                if tok:
                                    entry["chunks"].append(tok)
                                    entry["updated_at"] = time.time()
                                    self._broadcast(entry, {
                                        "event": "token",
                                        "request_id": clean_req_id,
                                        "token": tok,
                                        "model": target_model,
                                        "display_name": entry["display_name"],
                                        "done": False,
                                    })
                            elif evt.get("event") == "done" or evt.get("done") is True:
                                res = evt
                elif hasattr(target_prov, "generate_vision_response"):
                    res = await target_prov.generate_vision_response(
                        msgs,
                        norm_png,
                        model_name=target_model,
                        request_id=clean_req_id,
                        abort_event=abort_event,
                        resource_mgr=resource_mgr,
                        write_recovery_fn=write_recovery_record_strict,
                        clear_recovery_fn=clear_recovery_record_strict,
                        mark_sent_fn=_mark_sent,
                        is_explicit_confirmation=is_explicit_confirmation,
                    )
                    if isinstance(res, dict) and str(res.get("reply") or ""):
                        entry["chunks"].append(str(res["reply"]))
                else:
                    raise HTTPException(
                        status_code=400,
                        detail=(
                            f"Screen vision requires Ollama (local vision engine), "
                            f"but active provider '{target_prov.provider_id}' is text-only. "
                            "Start Ollama or switch the AI engine to Ollama in Settings."
                        ),
                    )

                if not isinstance(res, dict) or not str(res.get("reply") or "").strip():
                    raise ValueError(
                        "The local vision model returned an empty response. Try rephrasing your question or retrying."
                    )

                final_payload = {
                    **{k: v for k, v in res.items() if k not in ("event", "token", "done")},
                    "request_id": clean_req_id,
                    "status": "completed",
                    "capture_mode": capture_mode,
                    "normalized_dimensions": f"{decoded['width']}x{decoded['height']}",
                    "language_support": route.get("language_support"),
                    "decoder_peak_memory_bytes": decoded.get("peak_memory_bytes"),
                }
                entry["status"] = "completed"
                entry["result"] = final_payload
                entry["updated_at"] = time.time()
                done_evt = {
                    "event": "done",
                    "request_id": clean_req_id,
                    "status": "completed",
                    "done": True,
                    "model": final_payload.get("model", target_model),
                    "display_name": final_payload.get("display_name", entry["display_name"]),
                    "normalized_dimensions": final_payload["normalized_dimensions"],
                    "result": final_payload,
                }
                entry["terminal_event"] = done_evt
                self._broadcast(entry, done_evt)
                self._broadcast(entry, None)
                self._evict_bounded_lru()

                record_timeline_event(
                    event_type="vision_ask",
                    action="screen_vision_query",
                    target=f"{target_model} ({capture_mode})",
                    result=f"Answered query over {decoded['width']}x{decoded['height']} capture",
                    undoable=False,
                )
                return final_payload

            except (PreSendCancelledError, UpstreamCancellationConfirmedError) as exc:
                entry["status"] = "cancelled"
                entry["error"] = str(exc)
                entry["updated_at"] = time.time()
                code = 499 if isinstance(exc, PreSendCancelledError) else 409
                _emit_error(code, str(exc))
                self._evict_bounded_lru()
                raise HTTPException(status_code=code, detail=str(exc))

            except asyncio.CancelledError:
                if not entry["upstream_sent"]:
                    try:
                        clear_recovery_record_strict()
                    except Exception:
                        pass
                    entry["status"] = "cancelled"
                    entry["error"] = "Vision task cancelled cleanly before upstream transmission."
                    _emit_error(499, entry["error"])
                else:
                    reason = "Upstream Ollama operation interrupted during generation; outcome unresolved."
                    await factory.coordinator.mark_unresolved(clean_req_id, reason)
                    entry["status"] = "uncertain"
                    entry["error"] = reason
                    _emit_error(409, reason)
                entry["updated_at"] = time.time()
                raise

            except (ConnectionError, FileNotFoundError, ValueError, ConfirmationRequiredError) as exc:
                if isinstance(exc, (ConnectionError, EmptyVisionReplyError)) or not entry["upstream_sent"]:
                    try:
                        clear_recovery_record_strict()
                    except Exception:
                        pass
                    entry["status"] = "retryable_failed"
                else:
                    await factory.coordinator.mark_unresolved(clean_req_id, str(exc))
                    entry["status"] = "uncertain"
                entry["error"] = str(exc)
                entry["updated_at"] = time.time()
                code = 403 if isinstance(exc, ConfirmationRequiredError) else (
                    404 if isinstance(exc, FileNotFoundError) else (
                        503 if isinstance(exc, ConnectionError) else 400
                    )
                )
                _emit_error(code, str(exc))
                raise HTTPException(status_code=code, detail=str(exc))

            except TimeoutError as exc:
                await factory.coordinator.mark_unresolved(clean_req_id, str(exc))
                entry["status"] = "uncertain"
                entry["error"] = str(exc)
                entry["updated_at"] = time.time()
                _emit_error(504, str(exc))
                raise HTTPException(status_code=504, detail=str(exc))

            except HTTPException as exc:
                entry["status"] = "retryable_failed"
                entry["error"] = str(exc.detail)
                entry["updated_at"] = time.time()
                _emit_error(exc.status_code, str(exc.detail))
                raise

            except RuntimeError as exc:
                if entry["upstream_sent"]:
                    await factory.coordinator.mark_unresolved(clean_req_id, str(exc))
                    entry["status"] = "uncertain"
                else:
                    try:
                        clear_recovery_record_strict()
                    except Exception:
                        pass
                    entry["status"] = "retryable_failed"
                entry["error"] = str(exc)
                entry["updated_at"] = time.time()
                _emit_error(409, str(exc))
                raise HTTPException(status_code=409, detail=str(exc))

            except Exception as exc:
                if entry["upstream_sent"]:
                    await factory.coordinator.mark_unresolved(clean_req_id, str(exc))
                    entry["status"] = "uncertain"
                else:
                    entry["status"] = "retryable_failed"
                entry["error"] = str(exc)
                entry["updated_at"] = time.time()
                _emit_error(500, f"Vision inference error: {exc}")
                raise HTTPException(status_code=500, detail=f"Vision inference error: {exc}")

        task = asyncio.create_task(_run_job(), name=f"nexus-vision-{clean_req_id[:12]}")
        if prefer_stream:
            def _consume_stream_exc(t: asyncio.Task) -> None:
                if not t.cancelled():
                    try:
                        _ = t.exception()
                    except BaseException:
                        pass
            task.add_done_callback(_consume_stream_exc)
        entry["task"] = task
        return entry, False

    async def ask(
        self,
        *,
        request_id: str,
        prompt: str,
        capture_mode: str,
        raw_image_bytes: bytes,
        model_name: Optional[str],
        is_explicit_confirmation: bool,
        history_json: Optional[str] = None,
    ) -> Dict[str, Any]:
        entry, is_replay = await self._prepare_and_launch_job(
            request_id=request_id,
            prompt=prompt,
            capture_mode=capture_mode,
            raw_image_bytes=raw_image_bytes,
            model_name=model_name,
            is_explicit_confirmation=is_explicit_confirmation,
            prefer_stream=False,
            history_json=history_json,
        )
        if is_replay:
            return {
                **entry["result"],
                "request_id": entry["request_id"],
                "status": "completed",
                "idempotent_replay": True,
            }
        try:
            # HTTP disconnect only cancels this `shield(...)` wait; backend `task` stays alive!
            return await asyncio.shield(entry["task"])
        except asyncio.CancelledError:
            raise

    async def ask_stream_events(
        self,
        *,
        request_id: str,
        prompt: str,
        capture_mode: str,
        raw_image_bytes: bytes,
        model_name: Optional[str],
        is_explicit_confirmation: bool,
        history_json: Optional[str] = None,
    ) -> AsyncGenerator[str, None]:
        """
        SSE event generator backed by the independent backend task.
        Client disconnect only unsubscribes from the queue; upstream Ollama task keeps running!
        """
        entry, is_replay = await self._prepare_and_launch_job(
            request_id=request_id,
            prompt=prompt,
            capture_mode=capture_mode,
            raw_image_bytes=raw_image_bytes,
            model_name=model_name,
            is_explicit_confirmation=is_explicit_confirmation,
            prefer_stream=True,
            history_json=history_json,
        )
        clean_req_id = entry["request_id"]
        yield f"data: {json.dumps({'event': 'start', 'request_id': clean_req_id, 'model': entry.get('model'), 'display_name': entry.get('display_name'), 'status': entry.get('status')})}\n\n"

        if is_replay and entry.get("result") is not None:
            replay_evt = {
                "event": "done",
                "request_id": clean_req_id,
                "status": "completed",
                "done": True,
                "idempotent_replay": True,
                "model": entry["result"].get("model"),
                "display_name": entry["result"].get("display_name"),
                "normalized_dimensions": entry["result"].get("normalized_dimensions"),
                "result": entry["result"],
            }
            yield f"data: {json.dumps(replay_evt)}\n\n"
            return

        queue: asyncio.Queue = asyncio.Queue()
        entry["subscribers"].add(queue)
        try:
            # Replay buffered chunks already emitted before attaching
            for tok in list(entry.get("chunks") or ()):
                yield f"data: {json.dumps({'event': 'token', 'request_id': clean_req_id, 'token': tok, 'model': entry.get('model'), 'display_name': entry.get('display_name'), 'done': False})}\n\n"

            if entry.get("terminal_event") is not None:
                yield f"data: {json.dumps(entry['terminal_event'])}\n\n"
                return

            while True:
                evt = await queue.get()
                if evt is None:
                    break
                yield f"data: {json.dumps(evt)}\n\n"
        finally:
            entry["subscribers"].discard(queue)

    def get_status(self, request_id: str) -> Dict[str, Any]:
        """Strictly read-only status inspection. Never clears holds or bypasses quarantine."""
        sess = self._session_digest()
        entry = self._entries.get(self._cache_key(sess, request_id))
        q = factory.coordinator.get_quarantine_status()
        if not entry:
            return {
                "request_id": request_id,
                "status": "unknown",
                "quarantine": q,
            }
        resp: Dict[str, Any] = {
            "request_id": request_id,
            "status": entry.get("status"),
            "model": entry.get("model"),
            "display_name": entry.get("display_name"),
            "upstream_sent": bool(entry.get("upstream_sent")),
            "partial_reply": "".join(entry.get("chunks") or ()),
            "error": entry.get("error"),
            "quarantine": q,
        }
        if entry.get("status") == "completed" and entry.get("result") is not None:
            resp["result"] = entry["result"]
        return resp

    async def cancel_request(self, request_id: str) -> Dict[str, Any]:
        """
        Request cancellation cleanly.
        Pre-send cancellations release reservation immediately; post-send cancellations report honest
        pending/uncertain state until upstream termination is verified.
        """
        sess = self._session_digest()
        entry = self._entries.get(self._cache_key(sess, request_id))
        if not entry:
            raise HTTPException(status_code=404, detail=f"No active vision request '{request_id}' in session.")

        entry["abort_event"].set()
        task: Optional[asyncio.Task] = entry.get("task")
        if not entry.get("upstream_sent") and task is not None:
            try:
                await asyncio.wait_for(asyncio.shield(task), timeout=1.5)
            except Exception:
                pass
            return {
                "request_id": request_id,
                "status": entry.get("status"),
                "cancelled_confirmed": entry.get("status") == "cancelled",
            }

        if entry.get("status") == "in_flight":
            await factory.coordinator.mark_unresolved(
                request_id,
                "Cancellation requested while Ollama was already processing; termination not yet verified.",
            )
            entry["status"] = "uncertain"
            entry["error"] = "Cancellation requested after upstream transmission; outcome unresolved."
            entry["updated_at"] = time.time()

        return {
            "request_id": request_id,
            "status": entry.get("status"),
            "cancelled_confirmed": entry.get("status") == "cancelled",
            "message": "Upstream Ollama cancellation cannot be proven from socket close alone; quarantine retained until resolved.",
        }

    async def shutdown(self) -> Dict[str, Any]:
        """Graceful shutdown: block new work, await briefly, preserve SQLite recovery markers for unfinished tasks."""
        self._shutting_down = True
        in_flight_tasks = []
        for entry in self._entries.values():
            entry["abort_event"].set()
            task = entry.get("task")
            if task is not None and not task.done():
                in_flight_tasks.append((entry, task))

        if not in_flight_tasks:
            return {"unresolved_count": 0}

        _, pending = await asyncio.wait(
            [t for _, t in in_flight_tasks],
            timeout=2.5,
        )
        unresolved = 0
        for entry, t in in_flight_tasks:
            if t in pending or not t.done():
                unresolved += 1
                entry["status"] = "uncertain"
                entry["error"] = "Backend shut down while upstream Ollama request may still be running."
                await factory.coordinator.mark_unresolved(
                    str(entry.get("request_id") or "shutdown_unresolved"),
                    entry["error"],
                )
        return {"unresolved_count": unresolved}


vision_task_manager = VisionTaskManager()


async def shutdown_vision_task_manager() -> Dict[str, Any]:
    return await vision_task_manager.shutdown()


@router.post("/vision/ask")
async def vision_ask(request: Request):
    """
    Analyze an explicitly captured screenshot with a local verified vision model.
    Pure in-memory streaming multipart parsing; zero permanent disk storage; non-executable output.
    """
    parsed = await _parse_vision_multipart_in_memory(request)
    fields = parsed["fields"]
    raw_img = parsed["image_bytes"]
    return await vision_task_manager.ask(
        request_id=fields.get("request_id", ""),
        prompt=fields.get("prompt", ""),
        capture_mode=fields.get("capture_mode", "screen"),
        raw_image_bytes=raw_img,
        model_name=fields.get("model_name") or None,
        is_explicit_confirmation=fields.get("is_explicit_confirmation", "").lower() in ("1", "true", "yes"),
        history_json=fields.get("history") or None,
    )


@router.post("/vision/stream")
async def vision_stream(request: Request):
    """
    Stream local vision inference over SSE backed by the backend-owned VisionTaskManager.
    SSE client disconnects do NOT cancel upstream Ollama execution or clear quarantine/holds.
    """
    parsed = await _parse_vision_multipart_in_memory(request)
    fields = parsed["fields"]
    raw_img = parsed["image_bytes"]

    sse_gen = vision_task_manager.ask_stream_events(
        request_id=fields.get("request_id", ""),
        prompt=fields.get("prompt", ""),
        capture_mode=fields.get("capture_mode", "screen"),
        raw_image_bytes=raw_img,
        model_name=fields.get("model_name") or None,
        is_explicit_confirmation=fields.get("is_explicit_confirmation", "").lower() in ("1", "true", "yes"),
        history_json=fields.get("history") or None,
    )
    # Prime first chunk BEFORE returning StreamingResponse so 400/403/409/413/429 validation errors
    # still surface as clean HTTP status codes rather than breaking mid-stream!
    try:
        first_event = await anext(sse_gen)
    except StopAsyncIteration:
        first_event = None
    except Exception:
        await sse_gen.aclose()
        raise

    async def _chained_sse() -> AsyncGenerator[str, None]:
        try:
            if first_event is not None:
                yield first_event
            async for chunk in sse_gen:
                yield chunk
        finally:
            await sse_gen.aclose()

    return StreamingResponse(
        _chained_sse(),
        media_type="text/event-stream",
        headers={
            "Cache-Control": "no-cache",
            "X-Accel-Buffering": "no",
        },
    )


@router.get("/vision/status/{request_id}")
async def vision_status(request_id: str):
    """Read-only status check for in-flight, completed, cancelled, retryable_failed, or uncertain requests."""
    return vision_task_manager.get_status(request_id)


@router.post("/vision/cancel/{request_id}")
async def vision_cancel(request_id: str):
    """Request cancellation for a vision task without fabricating upstream termination."""
    return await vision_cancel_handler(request_id)


async def vision_cancel_handler(request_id: str) -> Dict[str, Any]:
    return await vision_task_manager.cancel_request(request_id)


@router.post("/unload-idle")
async def unload_idle_models(req: IdleUnloadRequest):
    """
    Safely unload any NEXUS-managed resident model after idle timeout (e.g. in Mini Mode).
    Never interrupts active generation and never touches external unowned models.
    """
    if factory.coordinator.is_locked:
        return {"unloaded": False, "skipped_reason": "generation_active"}

    unloaded_model: Optional[str] = None
    ollama = factory.ollama_provider
    embedded = factory.embedded_provider

    if getattr(ollama, "_nexus_managed_model", None):
        target = str(ollama._nexus_managed_model)
        if await ollama.unload_model(target):
            unloaded_model = target
    elif embedded.loaded_model is not None:
        target = str(embedded.loaded_model)
        await embedded.shutdown()
        unloaded_model = target

    if not unloaded_model:
        return {"unloaded": False, "skipped_reason": "no_nexus_managed_model"}

    record_timeline_event(
        event_type="model_lifecycle",
        action="idle_unload",
        target=unloaded_model,
        result=f"Unloaded after {max(0, int(req.idle_seconds))}s idle ({req.reason[:40]})",
        undoable=False,
    )
    return {
        "unloaded": True,
        "model": unloaded_model,
        "reason": req.reason,
        "idle_seconds": max(0, int(req.idle_seconds)),
    }
