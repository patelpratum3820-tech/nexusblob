"""
Batch 6 Tests: Mini Mode Idle Unload, Read-Only Code Symbol Locator, & Clipboard Error Explainer.
"""
import os
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import AsyncMock, patch

sys.path.insert(0, os.path.abspath(os.path.join(os.path.dirname(__file__), "..")))

from app.api.ai_provider import factory
from app.main import app
from app.services.timeline import list_timeline_events
from tests.isolation import IsolatedNexusDB, create_test_client


class TestMiniModeAndCodingBatch6(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls._db_isolation = IsolatedNexusDB().enter()
        cls.client = create_test_client(app)
        cls.unauth_client = create_test_client(app, authenticated=False)

    @classmethod
    def tearDownClass(cls):
        cls._db_isolation.exit()

    def test_01_auth_and_input_source_guards(self):
        self.assertEqual(self.unauth_client.post("/api/workspace/symbols", json={"root_path": "."}).status_code, 401)
        self.assertEqual(
            self.unauth_client.post("/api/workspace/explain-clipboard", json={"text": "ValueError: x"}).status_code,
            401,
        )
        self.assertEqual(self.unauth_client.post("/api/ai/unload-idle", json={}).status_code, 401)

        bad_src = self.client.post(
            "/api/workspace/explain-clipboard",
            json={"text": "TypeError: invalid arg", "input_source": "web_page"},
        )
        self.assertEqual(bad_src.status_code, 400)

    def test_02_read_only_symbol_locator_and_blocked_system_dirs(self):
        blocked = self.client.post("/api/workspace/symbols", json={"root_path": r"C:\Windows", "query": "test"})
        self.assertEqual(blocked.status_code, 403)

        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp) / "proj"
            root.mkdir()
            (root / "server.py").write_text(
                "class AuthManager:\n    pass\n\ndef verify_session_token(tok):\n    return True\n",
                encoding="utf-8",
            )
            (root / "ui.ts").write_text(
                "export interface UserBadge { name: string }\nexport function renderHeader() { return null; }\n",
                encoding="utf-8",
            )

            res = self.client.post(
                "/api/workspace/symbols",
                json={"root_path": str(root), "query": "verify_session_token"},
            )
            self.assertEqual(res.status_code, 200)
            data = res.json()
            self.assertTrue(data["read_only"])
            names = [(s["symbol"], s["kind"], s["path"], s["line"]) for s in data["symbols"]]
            self.assertIn(("verify_session_token", "function", "server.py", 4), names)

            intel = self.client.post(
                "/api/workspace/intelligence",
                json={"root_path": str(root), "query": ""},
            )
            self.assertEqual(intel.status_code, 200)
            intel_syms = {s["symbol"] for s in intel.json().get("symbols", [])}
            self.assertIn("AuthManager", intel_syms)
            self.assertIn("renderHeader", intel_syms)

    def test_03_clipboard_error_explainer_matches_file_and_scrubs_secrets(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp) / "repo"
            root.mkdir()
            target = root / "worker.py"
            target.write_text(
                "def process(cfg):\n    return cfg['missing_key']\n",
                encoding="utf-8",
            )

            traceback_text = (
                'Traceback (most recent call last):\n'
                f'  File "{target}", line 2, in process\n'
                'password=super_secret_password_1234\n'
                "KeyError: 'missing_key'\n"
            )
            res = self.client.post(
                "/api/workspace/explain-clipboard",
                json={
                    "text": traceback_text,
                    "root_path": str(root),
                    "use_ai": False,
                    "input_source": "user_typed",
                },
            )
            self.assertEqual(res.status_code, 200)
            diag = res.json()
            self.assertEqual(diag["error_type"], "KeyError")
            self.assertIn("missing_key", diag["headline"])
            self.assertNotIn("super_secret_password_1234", diag["scrubbed_text"])
            self.assertEqual(len(diag["locations"]), 1)
            self.assertEqual(diag["locations"][0]["path"], "worker.py")
            self.assertEqual(diag["locations"][0]["line"], 2)
            self.assertIn("cfg['missing_key']", diag["locations"][0]["snippet"])

    def test_04_idle_unload_respects_lock_and_logs_unload(self):
        # 1. Locked generation skips unload safely
        with patch.object(type(factory.coordinator), "is_locked", new=True):
            r_locked = self.client.post("/api/ai/unload-idle", json={"idle_seconds": 120, "reason": "mini_mode_idle"})
            self.assertEqual(r_locked.status_code, 200)
            self.assertFalse(r_locked.json()["unloaded"])
            self.assertEqual(r_locked.json()["skipped_reason"], "generation_active")

        # 2. When Ollama has NEXUS-managed model and idle, unloads cleanly and logs
        ollama = factory.ollama_provider
        prev_managed = ollama._nexus_managed_model
        ollama._nexus_managed_model = "gemma3:1b"
        try:
            with patch.object(ollama, "unload_model", new=AsyncMock(return_value=True)) as unload_mock:
                r_idle = self.client.post("/api/ai/unload-idle", json={"idle_seconds": 120, "reason": "mini_mode_idle"})
                self.assertEqual(r_idle.status_code, 200)
                body = r_idle.json()
                self.assertTrue(body["unloaded"])
                self.assertEqual(body["model"], "gemma3:1b")
                unload_mock.assert_awaited_once_with("gemma3:1b")

                tl = list_timeline_events(limit=10)
                self.assertTrue(
                    any(e.get("action") == "idle_unload" and e.get("target") == "gemma3:1b" for e in tl),
                    "Expected idle_unload event in activity_timeline",
                )
        finally:
            ollama._nexus_managed_model = prev_managed


if __name__ == "__main__":
    unittest.main()
