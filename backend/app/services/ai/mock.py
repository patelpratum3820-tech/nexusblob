"""
Deterministic Mock AI Provider for NEXUS.
Provides simulated model catalog, hardware diagnostics, concurrency lock enforcement,
role-based responses, and streaming compatibility when local Ollama is offline.
All simulated outputs are clearly labeled as mock responses.
"""
import asyncio
from typing import Dict, List, Any, Optional, AsyncGenerator
from app.services.ai.base import BaseAIProvider, AIModelInfo
from app.services.ai.coordinator import SharedGenerationCoordinator
from app.services.ai.registry import (
    DEFAULT_CHAT_MODEL,
    MODEL_REGISTRY,
    validate_chat_model,
    validate_vision_model,
    inject_system_prompt,
    inject_vision_system_prompt,
)


class MockAIProvider(BaseAIProvider):
    def __init__(self, coordinator: Optional[SharedGenerationCoordinator] = None):
        self._loaded_model: Optional[str] = None
        self._selected_model: str = DEFAULT_CHAT_MODEL
        self._coordinator = coordinator or SharedGenerationCoordinator()
        self._generation_lock = self._coordinator.lock

        self._available_models = [
            AIModelInfo("gemma3:1b", size_gb=0.77, context_window=8192, family="gemma", role="default_assistant"),
            AIModelInfo("qwen2.5:0.5b", size_gb=0.39, context_window=16384, family="qwen", role="fast_assistant"),
            AIModelInfo("qwen2.5-coder:1.5b", size_gb=0.94, context_window=16384, family="qwen", role="coding_assistant"),
            AIModelInfo("qwen2.5:3b", size_gb=1.90, context_window=16384, family="qwen", role="general_reasoning"),
            AIModelInfo("phi4-mini:latest", size_gb=2.38, context_window=16384, family="phi", role="restricted_reasoning"),
            AIModelInfo("qwen2.5-coder:7b", size_gb=4.68, context_window=16384, family="qwen", role="restricted_coding"),
            AIModelInfo("nomic-embed-text:latest", size_gb=0.26, context_window=8192, family="nomic", role="memory_embeddings"),
            AIModelInfo("qwen3:1.7b", size_gb=1.30, context_window=8192, family="qwen", role="optional"),
            AIModelInfo("moondream:latest", size_gb=1.74, context_window=4096, family="moondream", role="vision_assistant"),
        ]

    @property
    def provider_id(self) -> str:
        return "mock"

    @property
    def display_name(self) -> str:
        return "NEXUS Simulation Provider (Ollama Offline Fallback)"

    @property
    def loaded_model(self) -> Optional[str]:
        return self._loaded_model

    @property
    def selected_model(self) -> str:
        return self._selected_model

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
        await self._coordinator.acquire(self.provider_id, target_model)

    def _release_generation_lock(self) -> None:
        self._coordinator.release()

    async def is_available(self) -> bool:
        return True

    async def detect_hardware(self) -> Dict[str, Any]:
        """Inspect live host hardware alongside simulation fallback note."""
        from app.services.ai.setup import build_provider_hardware_payload

        return build_provider_hardware_payload(
            notes="Hardware-adaptive local fallback simulation active when Ollama is offline.",
            provider_type="mock",
        )

    async def list_models(self) -> List[Dict[str, Any]]:
        models = []
        for m in self._available_models:
            d = m.to_dict()
            spec = MODEL_REGISTRY.get(m.name)
            d["display_name"] = spec.display_name if spec else m.name
            d["role_label"] = spec.role_label if spec else "Unassigned"
            d["is_loaded"] = (m.name == self._loaded_model)
            d["is_installed"] = True
            d["is_resident"] = (m.name == self._loaded_model)
            d["is_chat_allowed"] = spec.is_chat_allowed if spec else False
            d["requires_confirmation"] = spec.requires_confirmation if spec else False
            d["min_ram_gb"] = spec.min_ram_gb if spec else 2.0
            d["is_experimental"] = spec.is_experimental if spec else False
            d["warning_message"] = spec.warning_message if spec else None
            d["capabilities"] = list(spec.capabilities) if spec else ["general_chat"]
            d["supports_vision"] = bool(spec.supports_vision) if spec else False
            d["vision_verification_status"] = spec.vision_verification_status if spec else "not_applicable"
            d["runtime_num_ctx"] = spec.runtime_num_ctx if spec else 4096
            d["language_support"] = spec.language_support if spec else "Multilingual"
            d["min_ollama_version"] = spec.min_ollama_version if spec else None
            d["is_mock"] = True
            d["provider"] = "mock"
            d["status"] = "ready_in_mock_cache"
            models.append(d)
        return models

    async def get_catalog_status(self) -> Dict[str, Any]:
        """Return full simulated model catalog when Ollama is offline."""
        models = await self.list_models()
        for m in models:
            m["is_selected"] = (m["name"] == self._selected_model)
            m["ownership"] = "nexus_managed" if m["name"] == self._loaded_model else None
        return {
            "ollama_available": False,
            "selected_model": self._selected_model,
            "nexus_managed_model": self._loaded_model,
            "is_generating": self._is_generating,
            "active_generation_model": self._active_generation_model,
            "models": models,
        }

    async def load_model(self, model_name: str, is_explicit_confirmation: bool = False) -> Dict[str, Any]:
        try:
            spec = validate_chat_model(model_name, is_explicit_confirmation=is_explicit_confirmation)
        except ValueError as exc:
            return {
                "success": False,
                "error": str(exc),
                "loaded_model": self._loaded_model
            }

        await self._acquire_generation_lock(spec.tag)
        try:
            if self._loaded_model and self._loaded_model != spec.tag:
                self._loaded_model = None

            self._loaded_model = spec.tag
            self._selected_model = spec.tag
            return {
                "success": True,
                "loaded_model": self._loaded_model,
                "single_residence_guaranteed": True
            }
        finally:
            self._release_generation_lock()

    async def unload_model(self, model_name: str) -> bool:
        if self._loaded_model == model_name:
            self._loaded_model = None
        return True

    async def switch_model(
        self,
        model_name: str,
        is_explicit_confirmation: bool = False
    ) -> Dict[str, Any]:
        spec = validate_chat_model(model_name, is_explicit_confirmation=is_explicit_confirmation)
        await self._acquire_generation_lock(spec.tag)
        try:
            if self._loaded_model and self._loaded_model != spec.tag:
                self._loaded_model = None
            self._loaded_model = spec.tag
            self._selected_model = spec.tag
            return {
                "success": True,
                "selected_model": spec.tag,
                "display_name": spec.display_name,
                "role": spec.role,
                "role_label": spec.role_label,
                "is_resident": True,
                "is_mock": True,
            }
        finally:
            self._release_generation_lock()

    def _build_mock_reply(self, messages: List[Dict[str, str]], model_tag: str, role: str) -> str:
        user_msg = messages[-1].get("content", "") if messages else ""
        lower = user_msg.lower()

        if "ecommerce" in lower or "store" in lower:
            return (
                "[Mock Simulation — Ollama Offline] Welcome to NEXUS Project Discovery. "
                "I've detected that you're aiming to build an e-commerce platform. "
                "Clarifying platforms, catalog size, payment gateways, and authentication is staged in your workspace."
            )

        if role == "coding_assistant":
            return (
                f"[Mock Simulation — {model_tag} Coding Assistant] Ollama is currently offline.\n"
                f"Simulated coding guidance for: '{user_msg}'.\n"
                "When Ollama is active locally, Qwen 2.5 Coder 1.5B will stream live code generation here."
            )

        if role == "restricted_reasoning":
            return (
                f"[Mock Simulation — {model_tag} Restricted Reasoning] Ollama is currently offline.\n"
                f"Simulated structured reasoning preview for: '{user_msg}'."
            )

        if "help" in lower or "what can you do" in lower or "what is nexus" in lower:
            return (
                "[Mock Simulation — Ollama Offline] I am NEXUS, your local-first personal AI operating system workspace. "
                "Current protections enforce >= 2.0 GB free RAM, <= 80% CPU admission, single-model residence, "
                "and strict process ownership isolation."
            )

        return (
            f"[Mock Simulation — {model_tag}] Ollama is offline. Captured input: '{user_msg}'. "
            "Start local Ollama on 127.0.0.1:11434 to run live local inference."
        )

    async def generate_response(
        self,
        messages: List[Dict[str, str]],
        model_name: Optional[str] = None,
        temperature: float = 0.7,
        max_tokens: int = 1024,
        is_explicit_confirmation: bool = False
    ) -> Dict[str, Any]:
        spec = validate_chat_model(model_name, is_explicit_confirmation=is_explicit_confirmation)
        await self._acquire_generation_lock(spec.tag)
        try:
            _ = inject_system_prompt(messages, spec)
            self._loaded_model = spec.tag
            self._selected_model = spec.tag
            user_msg = messages[-1].get("content", "") if messages else ""
            reply = self._build_mock_reply(messages, spec.tag, spec.role)

            return {
                "provider": self.provider_id,
                "model": spec.tag,
                "role": spec.role,
                "reply": reply,
                "is_mock_response": True,
                "usage": {
                    "prompt_tokens": len(user_msg.split()),
                    "completion_tokens": len(reply.split()),
                    "total_tokens": len(user_msg.split()) + len(reply.split())
                }
            }
        finally:
            self._release_generation_lock()

    async def stream_response(
        self,
        messages: List[Dict[str, str]],
        model_name: Optional[str] = None,
        is_explicit_confirmation: bool = False
    ) -> AsyncGenerator[Dict[str, Any], None]:
        spec = validate_chat_model(model_name, is_explicit_confirmation=is_explicit_confirmation)
        await self._acquire_generation_lock(spec.tag)
        try:
            _ = inject_system_prompt(messages, spec)
            self._loaded_model = spec.tag
            self._selected_model = spec.tag
            reply = self._build_mock_reply(messages, spec.tag, spec.role)
            words = reply.split(" ")

            for i, w in enumerate(words):
                token_str = w if i == len(words) - 1 else w + " "
                yield {
                    "token": token_str,
                    "done": False,
                    "model": spec.tag,
                    "role": spec.role,
                    "provider": "mock",
                    "is_mock": True
                }
                await asyncio.sleep(0.015)

            yield {
                "token": "",
                "done": True,
                "model": spec.tag,
                "role": spec.role,
                "provider": "mock",
                "is_mock": True,
                "eval_count": len(words),
                "eval_duration_ms": len(words) * 15.0,
                "tokens_per_second": 45.0
            }
        finally:
            self._release_generation_lock()

    async def generate_vision_response(
        self,
        messages: List[Dict[str, str]],
        image_bytes: bytes,
        model_name: str = "moondream:latest",
        request_id: str = "",
        abort_event: Optional[asyncio.Event] = None,
        **_kwargs: Any,
    ) -> Dict[str, Any]:
        spec = validate_vision_model(model_name, is_explicit_confirmation=True)
        if abort_event and abort_event.is_set():
            raise asyncio.CancelledError("Vision request cancelled prior to execution.")
        async with self._coordinator.lease(self.provider_id, spec.tag, operation="vision", allow_nested=True):
            _ = inject_vision_system_prompt(messages, spec)
            self._loaded_model = spec.tag
            self._selected_model = spec.tag
            user_prompt = messages[-1].get("content", "") if messages else ""
            reply = (
                f"[Mock Simulation — {spec.display_name}] Ollama is offline. "
                f"Screen capture ({len(image_bytes)} bytes normalized PNG) received safely in RAM for prompt: '{user_prompt}'."
            )
            return {
                "provider": self.provider_id,
                "model": spec.tag,
                "display_name": spec.display_name,
                "role": spec.role,
                "reply": reply,
                "is_mock_response": True,
                "request_id": request_id,
                "usage": {
                    "prompt_tokens": len(user_prompt.split()),
                    "completion_tokens": len(reply.split()),
                    "total_tokens": len(user_prompt.split()) + len(reply.split()),
                    "tokens_per_second": 25.0,
                    "duration_seconds": 0.05,
                },
            }

    async def stream_vision_response(
        self,
        messages: List[Dict[str, str]],
        image_bytes: bytes,
        model_name: str = "moondream:latest",
        request_id: str = "",
        abort_event: Optional[asyncio.Event] = None,
        **_kwargs: Any,
    ) -> AsyncGenerator[Dict[str, Any], None]:
        spec = validate_vision_model(model_name, is_explicit_confirmation=True)
        if abort_event and abort_event.is_set():
            raise asyncio.CancelledError("Vision request cancelled prior to execution.")
        async with self._coordinator.lease(self.provider_id, spec.tag, operation="vision", allow_nested=True):
            _ = inject_vision_system_prompt(messages, spec)
            self._loaded_model = spec.tag
            self._selected_model = spec.tag
            user_prompt = messages[-1].get("content", "") if messages else ""
            reply = (
                f"[Mock Simulation — {spec.display_name}] Ollama is offline. "
                f"Screen capture ({len(image_bytes)} bytes normalized PNG) received safely in RAM for prompt: '{user_prompt}'."
            )
            words = reply.split(" ")
            for i, word in enumerate(words):
                if abort_event and abort_event.is_set():
                    raise asyncio.CancelledError("Mock vision stream cancelled.")
                delta = word + (" " if i < len(words) - 1 else "")
                yield {
                    "event": "token",
                    "token": delta,
                    "done": False,
                    "provider": self.provider_id,
                    "model": spec.tag,
                    "display_name": spec.display_name,
                    "role": spec.role,
                    "request_id": request_id,
                }
                await asyncio.sleep(0.01)

            yield {
                "event": "done",
                "token": "",
                "done": True,
                "provider": self.provider_id,
                "model": spec.tag,
                "display_name": spec.display_name,
                "role": spec.role,
                "reply": reply,
                "is_mock_response": True,
                "request_id": request_id,
                "usage": {
                    "prompt_tokens": len(user_prompt.split()),
                    "completion_tokens": len(words),
                    "total_tokens": len(user_prompt.split()) + len(words),
                    "tokens_per_second": 25.0,
                    "duration_seconds": 0.05,
                },
            }
