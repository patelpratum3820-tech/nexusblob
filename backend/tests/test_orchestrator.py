"""
Unit tests for the Unified NexusBlob Orchestrator.
"""
import asyncio
import os
import sys
import unittest
from unittest.mock import AsyncMock, patch

sys.path.insert(0, os.path.abspath(os.path.join(os.path.dirname(__file__), "..")))

from tests.isolation import IsolatedNexusDB, create_test_client
from app.main import app
from app.services import orchestrator as orch


class TestOrchestrator(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls._db_isolation = IsolatedNexusDB().enter()
        cls.client = create_test_client(app)

    @classmethod
    def tearDownClass(cls):
        cls._db_isolation.exit()

    def test_blocks_untrusted_content_and_raw_shell(self):
        untrusted = asyncio.run(
            orch.orchestrate_user_request("open chrome", input_source="untrusted_browser_dom")
        )
        self.assertTrue(untrusted["handled"])
        self.assertEqual(untrusted["layer"], "gateway_blocked")
        self.assertFalse(untrusted["ok"])

        shell = asyncio.run(
            orch.orchestrate_user_request("rm -rf /tmp/test", input_source="user_typed")
        )
        self.assertEqual(shell["layer"], "gateway_blocked")
        self.assertFalse(shell["ok"])

    def test_routes_desktop_input_intent(self):
        res = asyncio.run(orch.orchestrate_user_request("scroll down 4", input_source="user_typed"))
        self.assertTrue(res["handled"])
        self.assertEqual(res["layer"], "desktop_input")
        self.assertEqual(res["computer_command"], {"MouseScroll": {"delta_y": -480}})
        self.assertEqual(len(res["steps"]), 1)

    def test_routes_browser_goal_to_cdp_layer(self):
        mock_browser = AsyncMock(
            return_value={
                "ok": True,
                "reply": "Opened page.",
                "final_url": "https://example.com/",
                "final_title": "Example Domain",
                "steps": [{"step": 1, "action": "done", "reply": "Opened page."}],
            }
        )
        with patch.object(orch, "run_browser_goal", mock_browser):
            res = asyncio.run(
                orch.orchestrate_user_request(
                    "browse https://example.com and read the heading",
                    input_source="user_typed",
                )
            )
        self.assertTrue(res["handled"])
        self.assertEqual(res["layer"], "browser_cdp")
        self.assertTrue(res["ok"])
        mock_browser.assert_awaited_once()

    def test_routes_fast_router_and_falls_back_to_chat(self):
        with patch.object(
            orch,
            "route_level2_message",
            AsyncMock(
                return_value={
                    "handled": True,
                    "executed": True,
                    "mode": "executed",
                    "action": "open_url",
                    "target": "https://www.youtube.com/watch?v=test",
                    "reply": "Playing on YouTube.",
                }
            ),
        ):
            res = asyncio.run(
                orch.orchestrate_user_request("play starboy on youtube", input_source="user_typed")
            )
        self.assertEqual(res["layer"], "fast_router")
        self.assertTrue(res["ok"])

        with patch.object(orch, "route_level2_message", AsyncMock(return_value={"handled": False})):
            chat = asyncio.run(
                orch.orchestrate_user_request("what is gravity?", input_source="user_typed")
            )
        self.assertFalse(chat["handled"])
        self.assertEqual(chat["layer"], "chat")

    def test_ocr_grounded_click_and_refuses_when_missing(self):
        with patch.object(
            orch,
            "observe_screen",
            return_value={
                "ok": True,
                "match": {"text": "Play", "center_x": 420, "center_y": 360},
            },
        ):
            res = asyncio.run(
                orch.orchestrate_user_request("click on Play", input_source="user_typed")
            )
        self.assertTrue(res["handled"])
        self.assertEqual(res["layer"], "desktop_input")
        self.assertEqual(
            res["computer_command"],
            {"MouseClick": {"x": 420, "y": 360, "button": "Left"}},
        )
        self.assertEqual(len(res["steps"]), 2)
        self.assertEqual(res["steps"][0]["layer"], "screen_observe")

        with patch.object(
            orch,
            "observe_screen",
            return_value={"ok": True, "match": None},
        ):
            missing = asyncio.run(
                orch.orchestrate_user_request("click on GhostButton", input_source="user_typed")
            )
        self.assertTrue(missing["handled"])
        self.assertFalse(missing["ok"])
        self.assertNotIn("computer_command", missing)

    def test_http_endpoint_requires_token(self):
        unauth = self.client.post(
            "/api/orchestrator/run",
            json={"message": "scroll down"},
            headers={"X-NEXUS-Token": ""},
        )
        self.assertEqual(unauth.status_code, 401)

        ok = self.client.post("/api/orchestrator/run", json={"message": "scroll down"})
        self.assertEqual(ok.status_code, 200)
        self.assertEqual(ok.json()["layer"], "desktop_input")


if __name__ == "__main__":
    unittest.main()
