"""
Shared Generation Coordinator for NEXUS AI Providers.
Ensures only one generation, model load, lifecycle mutation, or model switch runs
globally across OllamaAIProvider, EmbeddedLlamaProvider, MockAIProvider, and VisionTaskManager.

Separates a short-lived internal `_state_mutex` (held strictly across atomic state transitions)
from long-lived generation reservation ownership (`_is_active`, `_owner_task`, `_active_lease_id`,
`_lease_depth`, `_unresolved_hold`, and persisted restart recovery checks).
"""
from __future__ import annotations

import asyncio
from contextlib import asynccontextmanager
import contextvars
from typing import Any, AsyncIterator, Dict, Optional
import uuid


_ACTIVE_LEASE_CTX: contextvars.ContextVar[Optional[str]] = contextvars.ContextVar(
    "nexus_coordinator_lease_id",
    default=None,
)


class UnresolvedUpstreamError(RuntimeError):
    """Raised when coordinator holds protection for an unresolved or quarantined upstream operation."""


class SharedGenerationCoordinator:
    """
    Process-wide single-slot reservation coordinator shared across all AI providers and tasks.
    Both legacy `acquire()`/`release()` and `async with lease()` use the exact same underlying
    `_state_mutex`-guarded reservation state.
    """

    def __init__(self, recovery_completed: bool = True):
        # Short-lived internal mutex: held ONLY for microseconds during atomic state transitions.
        self._state_mutex = asyncio.Lock()

        # Long-lived reservation & quarantine ownership state
        self._is_active: bool = False
        self._owner_task: Optional[asyncio.Task] = None
        self._active_lease_id: Optional[str] = None
        self._lease_depth: int = 0
        self._active_provider_id: Optional[str] = None
        self._active_model: Optional[str] = None
        self._active_operation: Optional[str] = None

        # Unresolved upstream / startup quarantine hold
        self._unresolved_hold: bool = False
        self._unresolved_request_id: Optional[str] = None
        self._unresolved_reason: Optional[str] = None

        # Fail-closed startup recovery gate
        self._recovery_completed: bool = bool(recovery_completed)
        self._recovery_record: Optional[Dict[str, Any]] = None

    @property
    def lock(self) -> asyncio.Lock:
        return self._state_mutex

    @property
    def is_locked(self) -> bool:
        return bool(self._is_active or self._unresolved_hold or not self._recovery_completed)

    @property
    def active_provider_id(self) -> Optional[str]:
        return self._active_provider_id

    @property
    def active_model(self) -> Optional[str]:
        return self._active_model

    @property
    def active_operation(self) -> Optional[str]:
        return self._active_operation

    @property
    def unresolved_hold(self) -> bool:
        return self._unresolved_hold

    @property
    def is_quarantined(self) -> bool:
        return bool(self._unresolved_hold or not self._recovery_completed)

    @property
    def unresolved_request_id(self) -> Optional[str]:
        return self._unresolved_request_id

    @property
    def unresolved_reason(self) -> Optional[str]:
        return self._unresolved_reason

    @property
    def quarantine_reason(self) -> Optional[str]:
        return self._unresolved_reason

    @property
    def recovery_completed(self) -> bool:
        return self._recovery_completed

    def _current_task(self) -> Optional[asyncio.Task]:
        try:
            return asyncio.current_task()
        except RuntimeError:
            return None

    async def _enter_reservation(
        self,
        provider_id: str,
        target_model: str,
        operation: str = "generation",
        allow_nested: bool = False,
    ) -> tuple[str, Optional[contextvars.Token], bool]:
        """
        Atomically check and claim reservation under `_state_mutex`, then release `_state_mutex`
        immediately before any inference or I/O runs.
        Returns `(lease_id, ctx_token, is_nested)`.
        """
        current_task = self._current_task()
        async with self._state_mutex:
            if not self._recovery_completed:
                raise UnresolvedUpstreamError(
                    "Startup recovery check has not completed; AI operations remain fail-closed."
                )

            if self._unresolved_hold:
                raise UnresolvedUpstreamError(
                    self._unresolved_reason
                    or "Previous upstream AI operation is unresolved or quarantined; blocking new requests until termination is confirmed."
                )

            if self._is_active:
                ctx_lease = _ACTIVE_LEASE_CTX.get()
                if (
                    allow_nested
                    and ctx_lease is not None
                    and ctx_lease == self._active_lease_id
                    and current_task is not None
                    and self._owner_task is not None
                    and current_task is self._owner_task
                ):
                    self._lease_depth += 1
                    return (self._active_lease_id or "", None, True)

                active_model = self._active_model or "active"
                active_provider = self._active_provider_id or "active_provider"

                if active_provider != provider_id:
                    raise RuntimeError(
                        f"Cannot start {operation} on provider '{provider_id}' while provider "
                        f"'{active_provider}' has an active operation on '{active_model}'."
                    )

                if active_model != target_model:
                    raise RuntimeError(
                        f"Cannot switch to '{target_model}' while generation is active on '{active_model}' "
                        f"(provider '{active_provider}'). Please stop or wait for the current generation to complete."
                    )

                raise RuntimeError(
                    f"Another generation request is already active on '{active_model}' "
                    f"(provider '{active_provider}'). Concurrent inference is disabled to protect system stability."
                )

            lease_id = uuid.uuid4().hex
            self._is_active = True
            self._owner_task = current_task
            self._active_lease_id = lease_id
            self._lease_depth = 1
            self._active_provider_id = provider_id
            self._active_model = target_model
            self._active_operation = operation
            tok = _ACTIVE_LEASE_CTX.set(lease_id)
            return (lease_id, tok, False)

    async def _exit_reservation(
        self,
        expected_lease_id: Optional[str] = None,
        ctx_token: Optional[contextvars.Token] = None,
        require_owner: bool = True,
    ) -> None:
        caller_task = self._current_task()
        async with self._state_mutex:
            if not self._is_active:
                if ctx_token is not None:
                    try:
                        _ACTIVE_LEASE_CTX.reset(ctx_token)
                    except Exception:
                        pass
                return

            if require_owner:
                dead_owner_unwind = (
                    expected_lease_id is not None
                    and expected_lease_id == self._active_lease_id
                    and self._owner_task is not None
                    and self._owner_task.done()
                )
                if (
                    not dead_owner_unwind
                    and self._owner_task is not None
                    and caller_task is not None
                    and caller_task is not self._owner_task
                ):
                    raise RuntimeError(
                        "Cannot release coordinator reservation owned by another task."
                    )
                if expected_lease_id is not None and expected_lease_id != self._active_lease_id:
                    raise RuntimeError(
                        "Cannot release coordinator reservation with mismatched lease token."
                    )

            if self._lease_depth > 1:
                self._lease_depth -= 1
                if ctx_token is not None:
                    try:
                        _ACTIVE_LEASE_CTX.reset(ctx_token)
                    except Exception:
                        pass
                return

            self._is_active = False
            self._owner_task = None
            self._active_lease_id = None
            self._lease_depth = 0
            self._active_provider_id = None
            self._active_model = None
            self._active_operation = None
            if ctx_token is not None:
                try:
                    _ACTIVE_LEASE_CTX.reset(ctx_token)
                except Exception:
                    pass

    @asynccontextmanager
    async def lease(
        self,
        provider_id: str,
        target_model: str,
        operation: str = "generation",
        allow_nested: bool = False,
    ) -> AsyncIterator[str]:
        """
        Unified async lease context manager for generation, model switching, and lifecycle mutations.
        Holds `_state_mutex` only during atomic enter/exit transitions (never across inference).
        """
        lease_id, ctx_token, _is_nested = await self._enter_reservation(
            provider_id,
            target_model,
            operation=operation,
            allow_nested=allow_nested,
        )
        try:
            yield lease_id
        finally:
            await self._exit_reservation(
                expected_lease_id=lease_id,
                ctx_token=ctx_token,
                require_owner=True,
            )

    async def acquire(
        self,
        provider_id: str,
        target_model: str,
        operation: str = "generation",
    ) -> None:
        """
        Legacy reservation acquisition API — shares identical atomic reservation ownership
        with `lease()` and never bypasses an active lease (`allow_nested=False`).
        """
        await self._enter_reservation(
            provider_id,
            target_model,
            operation=operation,
            allow_nested=False,
        )

    def release(self) -> None:
        """
        Legacy synchronous reservation release API.
        Enforces task ownership cleanly: refuses releasing a reservation owned by another task.
        """
        if not self._is_active:
            return

        caller_task = self._current_task()
        if (
            self._owner_task is not None
            and caller_task is not None
            and caller_task is not self._owner_task
        ):
            raise RuntimeError(
                "Cannot release coordinator reservation owned by another task."
            )

        if self._lease_depth > 1:
            self._lease_depth -= 1
            return

        self._is_active = False
        self._owner_task = None
        self._active_lease_id = None
        self._lease_depth = 0
        self._active_provider_id = None
        self._active_model = None
        self._active_operation = None

    async def mark_unresolved(self, request_id: str, reason: str) -> None:
        """Keep resource protection blocked even after the coroutine unwinds if upstream is uncertain."""
        async with self._state_mutex:
            self._unresolved_hold = True
            self._unresolved_request_id = request_id
            self._unresolved_reason = reason

    async def clear_unresolved(self, expected_request_id: Optional[str] = None) -> None:
        """Clear unresolved hold strictly after authoritative completion or confirmed cancellation."""
        async with self._state_mutex:
            if expected_request_id and self._unresolved_request_id not in (None, expected_request_id):
                return
            self._unresolved_hold = False
            self._unresolved_request_id = None
            self._unresolved_reason = None
            self._recovery_record = None

    async def recover_on_startup(self, inspector: Optional[Any] = None) -> Dict[str, Any]:
        """
        Execute fail-closed startup recovery before AI or model-lifecycle routes accept work.
        Reads SQLite recovery record strictly (without swallowing errors).
        """
        from app.db.database import clear_recovery_record_strict, read_recovery_record_strict
        from app.services.ai.process_inspector import OllamaProcessInspector

        proc_inspector = inspector or OllamaProcessInspector()
        async with self._state_mutex:
            try:
                record = read_recovery_record_strict()
            except Exception as exc:
                self._recovery_completed = True
                self._unresolved_hold = True
                self._unresolved_request_id = "startup_db_error"
                self._unresolved_reason = (
                    f"Startup recovery DB check failed ({exc}); AI operations quarantined fail-closed."
                )
                return {
                    "recovered": False,
                    "quarantined": True,
                    "reason": self._unresolved_reason,
                }

            if not record:
                self._recovery_completed = True
                self._unresolved_hold = False
                self._unresolved_request_id = None
                self._unresolved_reason = None
                self._recovery_record = None
                return {"recovered": True, "quarantined": False, "reason": "clean_startup"}

            terminated, detail = proc_inspector.verify_upstream_terminated(record)
            if terminated:
                try:
                    clear_recovery_record_strict()
                except Exception as exc:
                    self._recovery_completed = True
                    self._unresolved_hold = True
                    self._unresolved_request_id = str(record.get("request_id") or "startup_quarantine")
                    self._unresolved_reason = (
                        f"Could not clear recovery record in SQLite ({exc}); quarantine retained."
                    )
                    return {
                        "recovered": False,
                        "quarantined": True,
                        "reason": self._unresolved_reason,
                    }

                self._recovery_completed = True
                self._unresolved_hold = False
                self._unresolved_request_id = None
                self._unresolved_reason = None
                self._recovery_record = None
                return {"recovered": True, "quarantined": False, "reason": detail}

            # Cannot authoritatively prove all upstream listener + worker processes stopped -> QUARANTINE
            self._recovery_completed = True
            self._unresolved_hold = True
            self._unresolved_request_id = str(record.get("request_id") or "startup_quarantine")
            self._unresolved_reason = detail
            self._recovery_record = record
            return {
                "recovered": False,
                "quarantined": True,
                "request_id": self._unresolved_request_id,
                "reason": detail,
            }

    async def recheck_quarantine(self, inspector: Optional[Any] = None) -> Dict[str, Any]:
        """
        Read-only authoritative re-verification when quarantined from an unresolved shutdown/crash.
        Never clears runtime uncertain requests unless authoritative termination of recorded processes
        is verified; never manually overridden.
        """
        if not self._unresolved_hold:
            return {"quarantined": False, "reason": "clear"}
        if not self._recovery_record:
            return {
                "quarantined": True,
                "request_id": self._unresolved_request_id,
                "reason": self._unresolved_reason or "Active unresolved upstream inference.",
            }
        return await self.recover_on_startup(inspector=inspector)

    def get_quarantine_status(self) -> Dict[str, Any]:
        return {
            "recovery_completed": self._recovery_completed,
            "quarantined": self._unresolved_hold,
            "request_id": self._unresolved_request_id,
            "reason": self._unresolved_reason,
            "is_active": self._is_active,
            "active_model": self._active_model,
            "active_operation": self._active_operation,
        }
