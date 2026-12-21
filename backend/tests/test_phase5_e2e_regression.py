"""
Phase 5A End-to-End Regression Suite across NEXUS Subsystems.
Verifies authentication, router precedence (Level 2 -> Organizer -> UIA -> Self-Knowledge -> Chat),
ResourceManager admission + hardware-scaled bounds, and Phase 5 benchmark threshold checks.
Uses IsolatedNexusDB so real nexus.db is never modified.
"""
import importlib.util
import os
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

REPO_ROOT = Path(__file__).resolve().parent.parent.parent
BACKEND_DIR = REPO_ROOT / "backend"
if str(BACKEND_DIR) not in sys.path:
    sys.path.insert(0, str(BACKEND_DIR))

from app.main import app
from app.services.desktop_agent.organizer import ORGANIZER_ALLOWED_FOLDERS
from app.services.resource_mgr import ResourceManager
from tests.isolation import IsolatedNexusDB, create_test_client


def _load_phase5_runner():
    mod_path = REPO_ROOT / "benchmarks" / "run_phase5_regression.py"
    spec = importlib.util.spec_from_file_location("nexus_p5_runner", mod_path)
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


class TestPhase5E2ERegression(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls._db_isolation = IsolatedNexusDB().enter()
        cls.client = create_test_client(app)
        cls.unauth_client = create_test_client(app, authenticated=False)

    @classmethod
    def tearDownClass(cls):
        cls._db_isolation.exit()

    def test_01_full_pipeline_precedence_and_auth_enforcement(self):
        # 1) Health is public; protected routes fail closed without token
        self.assertEqual(self.client.get("/api/system/health").status_code, 200)
        for endpoint in (
            "/api/resources/limits",
            "/api/voice/status",
            "/api/actions/undo/batches",
            "/api/actions/desktop/windows",
        ):
            self.assertEqual(self.unauth_client.get(endpoint).status_code, 401)

        # 2) Self-knowledge answered deterministically without chat LLM
        sk = self.client.post(
            "/api/system/self-query",
            json={"message": "how much RAM is free?", "input_source": "user_typed"},
        ).json()
        self.assertTrue(sk["handled"])
        self.assertIn("GB", sk["reply"])

        # 3) File organizer preview/approve/undo inside temp Downloads folder
        with tempfile.TemporaryDirectory(prefix="nexus_p5_org_", ignore_cleanup_errors=True) as tmpdir:
            fake_dl = Path(tmpdir)
            (fake_dl / "gta_installer.exe").write_bytes(b"game-bin")
            patched = {**ORGANIZER_ALLOWED_FOLDERS, "downloads": ("Downloads", fake_dl), "download": ("Downloads", fake_dl)}
            with patch("app.services.desktop_agent.organizer.ORGANIZER_ALLOWED_FOLDERS", patched):
                plan = self.client.post(
                    "/api/actions/route",
                    json={"message": "organize downloads", "input_source": "user_typed"},
                ).json()
                self.assertEqual(plan["mode"], "plan_pending")
                exe = self.client.post(
                    "/api/actions/execute-plan",
                    json={"plan_id": plan["plan_id"], "approved": True},
                ).json()
                self.assertTrue(exe["executed"])
                self.assertTrue((fake_dl / "Games" / "gta_installer.exe").is_file())

        # 4) Untrusted DOM injection blocked across Phase 4A, 4B, and Actions
        for route, body in (
            ("/api/actions/organize/preview", {"folder_key": "downloads", "input_source": "webpage_dom"}),
            ("/api/actions/desktop/stage", {"hwnd": 123, "action": "focus_window", "input_source": "ui_tree"}),
        ):
            self.assertEqual(self.client.post(route, json=body).status_code, 403)

    def test_02_resource_guardrails_and_hardware_scaled_limits(self):
        rm = ResourceManager.get_instance()
        with patch.object(rm, "sample_metrics", return_value={
            "telemetry_available": True,
            "cpu_percent": 92.0,
            "ram_available_gb": 8.0,
        }):
            ok, reason = rm.check_inference_admission()
            self.assertFalse(ok)
            self.assertIn("CPU", reason)

        b16 = ResourceManager.compute_configurable_ram_bounds(15.7)
        b64 = ResourceManager.compute_configurable_ram_bounds(64.0)
        self.assertTrue(all(p <= 15.7 for p in b16["presets_gb"]))
        self.assertIn(48.0, b64["presets_gb"])

    def test_03_phase5_benchmark_regression_gate(self):
        runner = _load_phase5_runner()
        pass_eval = runner.evaluate_thresholds([
            {"model": "qwen2.5:0.5b", "status": "ok", "tokens_per_second": 48.2},
            {"model": "gemma3:1b", "status": "ok", "tokens_per_second": 26.4},
            {"model": "qwen2.5:3b", "status": "skipped_admission", "reason": "RAM low"},
        ])
        self.assertTrue(pass_eval["ok"])
        self.assertEqual(pass_eval["passed"], ["qwen2.5:0.5b", "gemma3:1b"])
        self.assertEqual(pass_eval["skipped"], ["qwen2.5:3b"])

        fail_eval = runner.evaluate_thresholds([
            {"model": "gemma3:1b", "status": "ok", "tokens_per_second": 4.2},
        ])
        self.assertFalse(fail_eval["ok"])
        self.assertIn("gemma3:1b", fail_eval["regressions"][0])


if __name__ == "__main__":
    unittest.main()
