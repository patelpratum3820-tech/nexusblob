"""
Batch 6A Backend Tests: Streaming Vision SSE, Disconnect Ownership,
Recovery/Quarantine Preservation, and Idempotency.
"""
import asyncio
import io
import json
import os
import sys
import unittest
from unittest.mock import AsyncMock, patch

from PIL import Image

sys.path.insert(0, os.path.abspath(os.path.join(os.path.dirname(__file__), "..")))

import app.api.ai_provider as api_ai_provider
from app.db.database import clear_recovery_record_strict, read_recovery_record_strict
from app.main import app
from app.services.ai.factory import AIProviderFactory
from app.services.ai.ollama import EmptyVisionReplyError
from tests.isolation import IsolatedNexusDB, create_test_client


def _make_png_bytes(width: int = 32, height: int = 24, color=(40, 90, 180)) -> bytes:
    buf = io.BytesIO()
    img = Image.new("RGB", (width, height), color)
    img.save(buf, format="PNG")
    return buf.getvalue()


class TestBatch6AStreamingVision(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls._db_isolation = IsolatedNexusDB().enter()
        cls.client = create_test_client(app)
        cls.factory = AIProviderFactory.get_instance()

    @classmethod
    def tearDownClass(cls):
        cls._db_isolation.exit()

    def setUp(self):
        asyncio.run(self._reset_state())

    async def _reset_state(self):
        self.factory.set_mode("auto")
        coord = self.factory.coordinator
        async with coord._state_mutex:
            coord._is_active = False
            coord._owner_task = None
            coord._active_lease_id = None
            coord._lease_depth = 0
            coord._active_provider_id = None
            coord._active_model = None
            coord._active_operation = None
            coord._unresolved_hold = False
            coord._unresolved_request_id = None
            coord._unresolved_reason = None
            coord._recovery_record = None
            coord._recovery_completed = True
        self.factory.ollama_provider._ownership_initialized = False
        self.factory.ollama_provider._nexus_managed_model = None
        self.factory.mock_provider._loaded_model = None
        api_ai_provider.vision_task_manager._entries.clear()
        api_ai_provider.vision_task_manager._shutting_down = False
        clear_recovery_record_strict()

    @staticmethod
    def _mock_installed_moondream(ollama_prov):
        return [
            {
                "name": "moondream:latest",
                "display_name": "Moondream 2",
                "size_gb": 1.7,
                "supports_vision": True,
                "is_installed": True,
                "min_ram_gb": 4.0,
                "show_capabilities": ["vision"],
            }
        ]

    def test_vision_stream_requires_token_and_surfaces_validation_errors_as_http(self):
        # Missing X-NEXUS-Token rejected cleanly
        raw_client = self.client.client if hasattr(self.client, "client") else None
        if raw_client is not None:
            r_unauth = raw_client.post("/api/ai/vision/stream", data={"request_id": "unauth-1", "prompt": "hi"})
            self.assertIn(r_unauth.status_code, (401, 403))

        # Empty prompt returns 400 HTTP error (not a broken 200 SSE stream)
        png = _make_png_bytes()
        with patch.object(api_ai_provider.provider, "get_catalog_status", new=AsyncMock(return_value={
            "models": self._mock_installed_moondream(self.factory.ollama_provider),
            "ollama_available": True,
        })):
            r_bad = self.client.post(
                "/api/ai/vision/stream",
                files={"image": ("cap.png", png, "image/png")},
                data={"request_id": "empty-prompt-1", "prompt": "   ", "capture_mode": "display"},
            )
        self.assertEqual(r_bad.status_code, 400)

    def test_vision_stream_emits_tokens_done_and_releases_coordinator(self):
        png = _make_png_bytes()
        ollama = self.factory.ollama_provider

        async def _fake_stream_vision(
            messages,
            image_bytes,
            *,
            model_name,
            request_id,
            abort_event=None,
            resource_mgr=None,
            write_recovery_fn=None,
            clear_recovery_fn=None,
            mark_sent_fn=None,
            **_kwargs,
        ):
            async with self.factory.coordinator.lease("ollama", model_name, operation="vision", allow_nested=True):
                if write_recovery_fn:
                    write_recovery_fn({"request_id": request_id, "model": model_name, "state": "in_flight"})
                if mark_sent_fn:
                    mark_sent_fn()
                for tok in ("The ", "calculator ", "window ", "is open."):
                    yield {"event": "token", "token": tok, "done": False, "model": model_name, "display_name": "Moondream 2"}
                if clear_recovery_fn:
                    clear_recovery_fn()
                yield {
                    "event": "done",
                    "token": "",
                    "done": True,
                    "provider": "ollama",
                    "model": model_name,
                    "display_name": "Moondream 2",
                    "reply": "The calculator window is open.",
                    "is_mock_response": False,
                    "request_id": request_id,
                }

        with (
            patch.object(api_ai_provider.provider, "get_catalog_status", new=AsyncMock(return_value={
                "models": self._mock_installed_moondream(ollama),
                "ollama_available": True,
            })),
            patch.object(api_ai_provider.provider, "_resolve_provider_for_model", new=AsyncMock(return_value=ollama)),
            patch.object(api_ai_provider.provider, "_enforce_single_residence_before", new=AsyncMock(return_value=None)),
            patch.object(ollama, "stream_vision_response", side_effect=_fake_stream_vision),
        ):
            resp = self.client.post(
                "/api/ai/vision/stream",
                files={"image": ("cap.png", png, "image/png")},
                data={
                    "request_id": "vis-stream-ok-1",
                    "prompt": "What window is open?",
                    "capture_mode": "window",
                    "model_name": "moondream:latest",
                },
            )
            self.assertEqual(resp.status_code, 200)
            events = [
                json.loads(line[6:])
                for line in resp.text.splitlines()
                if line.startswith("data: ")
            ]
            types = [e.get("event") for e in events]
            self.assertEqual(types[0], "start")
            self.assertEqual("".join(e["token"] for e in events if e.get("event") == "token"), "The calculator window is open.")
            self.assertEqual(events[-1]["event"], "done")
            self.assertEqual(events[-1]["result"]["reply"], "The calculator window is open.")

            # Same request_id + same payload replays cleanly without touching Ollama again
            resp_replay = self.client.post(
                "/api/ai/vision/stream",
                files={"image": ("cap.png", png, "image/png")},
                data={
                    "request_id": "vis-stream-ok-1",
                    "prompt": "What window is open?",
                    "capture_mode": "window",
                    "model_name": "moondream:latest",
                },
            )
            self.assertEqual(resp_replay.status_code, 200)
            replay_evts = [json.loads(l[6:]) for l in resp_replay.text.splitlines() if l.startswith("data: ")]
            self.assertTrue(replay_evts[-1].get("idempotent_replay"))

            # Reusing same request_id with changed prompt must 409 Conflict
            resp_conflict = self.client.post(
                "/api/ai/vision/stream",
                files={"image": ("cap.png", png, "image/png")},
                data={
                    "request_id": "vis-stream-ok-1",
                    "prompt": "Different prompt",
                    "capture_mode": "window",
                    "model_name": "moondream:latest",
                },
            )
            self.assertEqual(resp_conflict.status_code, 409)

        self.assertFalse(self.factory.coordinator.is_locked)
        self.assertFalse(self.factory.coordinator.is_quarantined)
        self.assertIsNone(read_recovery_record_strict())

    def test_sse_client_disconnect_does_not_cancel_backend_vision_task(self):
        png = _make_png_bytes()
        ollama = self.factory.ollama_provider
        gate_allow_finish = asyncio.Event()

        async def _slow_stream_vision(
            messages,
            image_bytes,
            *,
            model_name,
            request_id,
            mark_sent_fn=None,
            **_kwargs,
        ):
            async with self.factory.coordinator.lease("ollama", model_name, operation="vision", allow_nested=True):
                if mark_sent_fn:
                    mark_sent_fn()
                yield {"event": "token", "token": "Part1 ", "done": False, "model": model_name, "display_name": "Moondream 2"}
                await gate_allow_finish.wait()
                yield {
                    "event": "done",
                    "token": "",
                    "done": True,
                    "provider": "ollama",
                    "model": model_name,
                    "display_name": "Moondream 2",
                    "reply": "Part1 Part2",
                    "request_id": request_id,
                }

        async def _run_disconnect_flow():
            with (
                patch.object(api_ai_provider.provider, "get_catalog_status", new=AsyncMock(return_value={
                    "models": self._mock_installed_moondream(ollama),
                    "ollama_available": True,
                })),
                patch.object(api_ai_provider.provider, "_resolve_provider_for_model", new=AsyncMock(return_value=ollama)),
                patch.object(api_ai_provider.provider, "_enforce_single_residence_before", new=AsyncMock(return_value=None)),
                patch.object(ollama, "stream_vision_response", side_effect=_slow_stream_vision),
            ):
                sse_gen = api_ai_provider.vision_task_manager.ask_stream_events(
                    request_id="vis-disconnect-keepalive-1",
                    prompt="Describe step by step",
                    capture_mode="display",
                    raw_image_bytes=png,
                    model_name="moondream:latest",
                    is_explicit_confirmation=True,
                )
                first = json.loads((await anext(sse_gen))[6:])
                tok1 = json.loads((await anext(sse_gen))[6:])
                self.assertEqual(first["event"], "start")
                self.assertEqual(tok1["token"], "Part1 ")

                # Simulate client closing SSE stream early
                await sse_gen.aclose()
                st_mid = api_ai_provider.vision_task_manager.get_status("vis-disconnect-keepalive-1")
                self.assertEqual(st_mid["status"], "in_flight")
                self.assertEqual(st_mid["partial_reply"], "Part1 ")

                # Release upstream gate and let backend-owned task finish independently
                gate_allow_finish.set()
                await asyncio.sleep(0.05)
                st_done = api_ai_provider.vision_task_manager.get_status("vis-disconnect-keepalive-1")
                self.assertEqual(st_done["status"], "completed")
                self.assertEqual(st_done["result"]["reply"], "Part1 Part2")
                self.assertFalse(self.factory.coordinator.is_locked)

        asyncio.run(_run_disconnect_flow())

    def test_stream_interruption_without_done_preserves_quarantine_and_blocks_new_work(self):
        png = _make_png_bytes()
        ollama = self.factory.ollama_provider

        async def _broken_stream_vision(
            messages,
            image_bytes,
            *,
            model_name,
            request_id,
            write_recovery_fn=None,
            mark_sent_fn=None,
            **_kwargs,
        ):
            async with self.factory.coordinator.lease("ollama", model_name, operation="vision", allow_nested=True):
                if write_recovery_fn:
                    write_recovery_fn({"request_id": request_id, "model": model_name, "state": "in_flight", "pid": 999999})
                if mark_sent_fn:
                    mark_sent_fn()
                yield {"event": "token", "token": "Partial", "done": False, "model": model_name, "display_name": "Moondream 2"}
                # Simulate upstream transport drop mid-stream (must NOT call clear_recovery_fn)
                raise RuntimeError("Upstream Ollama stream interrupted; outcome uncertain.")

        with (
            patch.object(api_ai_provider.provider, "get_catalog_status", new=AsyncMock(return_value={
                "models": self._mock_installed_moondream(ollama),
                "ollama_available": True,
            })),
            patch.object(api_ai_provider.provider, "_resolve_provider_for_model", new=AsyncMock(return_value=ollama)),
            patch.object(api_ai_provider.provider, "_enforce_single_residence_before", new=AsyncMock(return_value=None)),
            patch.object(ollama, "stream_vision_response", side_effect=_broken_stream_vision),
        ):
            resp = self.client.post(
                "/api/ai/vision/stream",
                files={"image": ("cap.png", png, "image/png")},
                data={
                    "request_id": "vis-stream-drop-1",
                    "prompt": "Read text",
                    "capture_mode": "display",
                    "model_name": "moondream:latest",
                },
            )
            self.assertEqual(resp.status_code, 200)
            events = [json.loads(l[6:]) for l in resp.text.splitlines() if l.startswith("data: ")]
            self.assertEqual(events[-1]["event"], "error")
            self.assertEqual(events[-1]["status"], "uncertain")
            self.assertTrue(events[-1]["uncertain"])

            # Recovery record & coordinator quarantine must remain active
            self.assertTrue(self.factory.coordinator.is_quarantined)
            self.assertIsNotNone(read_recovery_record_strict())

            # Status endpoint reports partial_reply + uncertain cleanly without clearing quarantine
            st = self.client.get("/api/ai/vision/status/vis-stream-drop-1").json()
            self.assertEqual(st["status"], "uncertain")
            self.assertEqual(st["partial_reply"], "Partial")
            self.assertTrue(self.factory.coordinator.is_quarantined)

            # New stream attempt must be rejected with 409 Conflict
            resp2 = self.client.post(
                "/api/ai/vision/stream",
                files={"image": ("cap.png", png, "image/png")},
                data={
                    "request_id": "vis-stream-bypass-attempt",
                    "prompt": "Try anyway",
                    "capture_mode": "display",
                    "model_name": "moondream:latest",
                },
            )
            self.assertEqual(resp2.status_code, 409)

    def test_empty_reply_after_done_is_retryable_failed_and_not_quarantined(self):
        png = _make_png_bytes()
        ollama = self.factory.ollama_provider
        attempt = {"count": 0}

        async def _flaky_empty_then_ok(
            messages,
            image_bytes,
            *,
            model_name,
            request_id,
            clear_recovery_fn=None,
            mark_sent_fn=None,
            **_kwargs,
        ):
            async with self.factory.coordinator.lease("ollama", model_name, operation="vision", allow_nested=True):
                if mark_sent_fn:
                    mark_sent_fn()
                attempt["count"] += 1
                if attempt["count"] == 1:
                    if clear_recovery_fn:
                        clear_recovery_fn()
                    raise EmptyVisionReplyError("The local vision model returned an empty response.")
                yield {"event": "token", "token": "Recovered ok", "done": False, "model": model_name, "display_name": "Moondream 2"}
                if clear_recovery_fn:
                    clear_recovery_fn()
                yield {
                    "event": "done",
                    "token": "",
                    "done": True,
                    "provider": "ollama",
                    "model": model_name,
                    "display_name": "Moondream 2",
                    "reply": "Recovered ok",
                    "request_id": request_id,
                }

        with (
            patch.object(api_ai_provider.provider, "get_catalog_status", new=AsyncMock(return_value={
                "models": self._mock_installed_moondream(ollama),
                "ollama_available": True,
            })),
            patch.object(api_ai_provider.provider, "_resolve_provider_for_model", new=AsyncMock(return_value=ollama)),
            patch.object(api_ai_provider.provider, "_enforce_single_residence_before", new=AsyncMock(return_value=None)),
            patch.object(ollama, "stream_vision_response", side_effect=_flaky_empty_then_ok),
        ):
            r1 = self.client.post(
                "/api/ai/vision/stream",
                files={"image": ("cap.png", png, "image/png")},
                data={"request_id": "vis-empty-retry-1", "prompt": "Look", "capture_mode": "display", "model_name": "moondream:latest"},
            )
            ev1 = [json.loads(l[6:]) for l in r1.text.splitlines() if l.startswith("data: ")]
            self.assertEqual(ev1[-1]["event"], "error")
            self.assertEqual(ev1[-1]["status"], "retryable_failed")
            self.assertTrue(ev1[-1]["retryable"])
            self.assertFalse(ev1[-1]["uncertain"])
            self.assertFalse(self.factory.coordinator.is_quarantined)

            # Retry with the EXACT SAME request_id must now succeed cleanly
            r2 = self.client.post(
                "/api/ai/vision/stream",
                files={"image": ("cap.png", png, "image/png")},
                data={"request_id": "vis-empty-retry-1", "prompt": "Look", "capture_mode": "display", "model_name": "moondream:latest"},
            )
            ev2 = [json.loads(l[6:]) for l in r2.text.splitlines() if l.startswith("data: ")]
            self.assertEqual(ev2[-1]["event"], "done")
            self.assertEqual(ev2[-1]["result"]["reply"], "Recovered ok")

    def test_repeated_identical_image_multiturn_attaches_image_to_first_turn_only(self):
        png = _make_png_bytes(48, 36)
        ollama = self.factory.ollama_provider
        captured_payloads = []

        async def _capture_payload_stream(
            messages,
            image_bytes,
            *,
            model_name,
            request_id,
            mark_sent_fn=None,
            **_kwargs,
        ):
            spec, prepared_msgs, payload = await ollama._prepare_vision_execution(
                messages,
                image_bytes,
                model_name,
                temperature=0.2,
                max_tokens=128,
                stream=True,
                is_explicit_confirmation=True,
            )
            captured_payloads.append(payload)
            if mark_sent_fn:
                mark_sent_fn()
            yield {"event": "token", "token": "Right side is blue.", "done": False, "model": spec.tag, "display_name": spec.display_name}
            yield {
                "event": "done",
                "token": "",
                "done": True,
                "provider": "ollama",
                "model": spec.tag,
                "display_name": spec.display_name,
                "reply": "Right side is blue.",
                "request_id": request_id,
            }

        with (
            patch.object(api_ai_provider.provider, "get_catalog_status", new=AsyncMock(return_value={
                "models": self._mock_installed_moondream(ollama),
                "ollama_available": True,
            })),
            patch.object(api_ai_provider.provider, "_resolve_provider_for_model", new=AsyncMock(return_value=ollama)),
            patch.object(api_ai_provider.provider, "_enforce_single_residence_before", new=AsyncMock(return_value=None)),
            patch.object(ollama, "is_available", new=AsyncMock(return_value=True)),
            patch.object(ollama, "list_models", new=AsyncMock(return_value=self._mock_installed_moondream(ollama))),
            patch.object(ollama, "stream_vision_response", side_effect=_capture_payload_stream),
        ):
            history = json.dumps([
                {"role": "user", "content": "What shapes are shown?"},
                {"role": "assistant", "content": "Two colored rectangles: red and blue."},
            ])
            resp = self.client.post(
                "/api/ai/vision/stream",
                files={"image": ("same.png", png, "image/png")},
                data={
                    "request_id": "vis-multiturn-img-placement-1",
                    "prompt": "Which rectangle is on the right side?",
                    "capture_mode": "region",
                    "model_name": "moondream:latest",
                    "history": history,
                },
            )
            self.assertEqual(resp.status_code, 200)
            self.assertEqual(len(captured_payloads), 1)
            msgs = captured_payloads[0]["messages"]
            # [system, user1 (+image), assistant1, user2 (no duplicate image)]
            self.assertEqual([m["role"] for m in msgs], ["system", "user", "assistant", "user"])
            self.assertIn("images", msgs[1])
            self.assertEqual(len(msgs[1]["images"]), 1)
            self.assertNotIn("images", msgs[3])


if __name__ == "__main__":
    unittest.main()
