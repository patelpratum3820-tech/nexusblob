"""
Batch 4 Tests: Hardware-Aware First-Run Setup & Shipped Model Catalog.
Covers auth guards, shipped catalog JSON + license disclosure, real hardware inspection,
8/16/64 GB fit recommendations, disk checks, confirmed mocked Ollama local pull,
timeline audit logging, and post-pull benchmark chaining.
"""
import os
import sys
import unittest
from unittest.mock import AsyncMock, MagicMock, patch

sys.path.insert(0, os.path.abspath(os.path.join(os.path.dirname(__file__), "..")))

from app.main import app
from app.services.ai.setup import (
    classify_model_fit,
    get_shipped_catalog_map,
    load_shipped_catalog,
)
from app.services.timeline import list_timeline_events
from tests.isolation import IsolatedNexusDB, create_test_client


class TestHardwareSetupBatch4(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls._db_isolation = IsolatedNexusDB().enter()
        cls.client = create_test_client(app)
        cls.unauth_client = create_test_client(app, authenticated=False)

    @classmethod
    def tearDownClass(cls):
        cls._db_isolation.exit()

    def test_01_auth_guards_on_setup_endpoints(self):
        self.assertEqual(self.unauth_client.get("/api/ai/setup/status").status_code, 401)
        self.assertEqual(self.unauth_client.post("/api/ai/setup/dismiss", json={"dismissed": True}).status_code, 401)
        self.assertEqual(
            self.unauth_client.post(
                "/api/ai/setup/pull",
                json={"model_tag": "gemma3:1b", "confirm_license": True, "input_source": "user_typed"},
            ).status_code,
            401,
        )

    def test_02_shipped_catalog_json_structure_and_licenses(self):
        catalog = load_shipped_catalog()
        self.assertEqual(catalog.get("source"), "shipped_local_catalog_no_remote_library_api")
        models = catalog.get("models", [])
        self.assertGreaterEqual(len(models), 6)
        for m in models:
            self.assertTrue(m.get("tag"))
            self.assertGreater(float(m.get("size_gb", 0)), 0.0)
            self.assertGreaterEqual(float(m.get("min_ram_gb", 0)), 2.0)
            self.assertTrue(m.get("license"), f"Missing license for {m.get('tag')}")
            self.assertTrue(m.get("license_summary"), f"Missing license_summary for {m.get('tag')}")

    def test_03_hardware_fit_classification_scales_across_8gb_16gb_64gb(self):
        cat_map = get_shipped_catalog_map()
        gemma = cat_map["gemma3:1b"]
        phi4 = cat_map["phi4-mini:latest"]
        coder7b = cat_map["qwen2.5-coder:7b"]

        host_8 = {"ram_total_gb": 8.0, "ram_available_gb": 5.0, "disk_free_gb": 80.0, "gpu_type": "integrated"}
        host_16 = {"ram_total_gb": 16.0, "ram_available_gb": 9.5, "disk_free_gb": 80.0, "gpu_type": "integrated"}
        host_16_tight = {"ram_total_gb": 16.0, "ram_available_gb": 3.5, "disk_free_gb": 80.0, "gpu_type": "integrated"}
        host_64 = {"ram_total_gb": 64.0, "ram_available_gb": 48.0, "disk_free_gb": 200.0, "gpu_type": "dedicated", "vram_dedicated_gb": 16.0}
        host_unknown_ram = {"ram_total_gb": 8.0, "disk_free_gb": 80.0}
        host_low_disk = {"ram_total_gb": 64.0, "ram_available_gb": 48.0, "disk_free_gb": 2.0}

        self.assertEqual(classify_model_fit(gemma, host_8)["fit_status"], "compatible")
        self.assertEqual(classify_model_fit(phi4, host_8)["fit_status"], "not_recommended")
        self.assertEqual(classify_model_fit(coder7b, host_8)["fit_status"], "not_recommended")
        self.assertEqual(classify_model_fit(gemma, host_unknown_ram)["fit_status"], "limited")

        self.assertEqual(classify_model_fit(gemma, host_16)["fit_status"], "compatible")
        self.assertEqual(classify_model_fit(phi4, host_16)["fit_status"], "compatible")
        self.assertEqual(classify_model_fit(phi4, host_16_tight)["fit_status"], "limited")
        self.assertEqual(classify_model_fit(coder7b, host_16)["fit_status"], "not_recommended")

        self.assertEqual(classify_model_fit(coder7b, host_64)["fit_status"], "compatible")
        self.assertTrue(classify_model_fit(coder7b, host_64)["fits_hardware"])

        self.assertEqual(classify_model_fit(coder7b, host_low_disk)["fit_status"], "not_recommended")
        self.assertFalse(classify_model_fit(coder7b, host_low_disk)["fits_hardware"])

    def test_04_detect_hardware_reads_live_specs_not_hardcoded(self):
        fake_host = {
            "os_version": "Windows 11",
            "cpu_arch": "AMD64",
            "cpu_name": "AMD Ryzen 9 7950X 16-Core Processor",
            "cpu_threads": 32,
            "gpu_name": "NVIDIA GeForce RTX 4080",
            "has_dedicated_gpu": True,
            "ram_total_gb": 64.0,
            "ram_available_gb": 48.5,
            "disk_free_gb": 512.0,
        }
        with patch("app.services.ai.setup.detect_live_host_hardware", return_value=fake_host):
            res = self.client.get("/api/ai/hardware")
            self.assertEqual(res.status_code, 200)
            body = res.json()
            self.assertEqual(body["cpu_threads"], 32)
            self.assertEqual(body["gpu_name"], "NVIDIA GeForce RTX 4080")
            self.assertTrue(body["has_nvidia_gpu"])
            self.assertEqual(body["safe_max_model_param_b"], "7B")

    def test_05_setup_pull_rejects_unconfirmed_unlisted_or_low_disk(self):
        # 1. Spoofing input_source='user_typed' without backend HMAC token is rejected (403)
        r1 = self.client.post(
            "/api/ai/setup/pull",
            json={"model_tag": "gemma3:1b", "confirm_license": True, "input_source": "user_typed"},
        )
        self.assertEqual(r1.status_code, 403)

        # 2. License confirmation false rejected (400)
        r2 = self.client.post(
            "/api/ai/setup/pull",
            json={"model_tag": "gemma3:1b", "confirm_license": False},
        )
        self.assertEqual(r2.status_code, 400)

        # 3. Unknown tag outside shipped catalog rejected (400)
        r3 = self.client.post(
            "/api/ai/setup/pull",
            json={"model_tag": "random/untrusted-model:latest", "confirm_license": True},
        )
        self.assertEqual(r3.status_code, 400)

        # 4. Low disk space rejected before pulling even with a valid one-time confirmation token
        with patch(
            "app.services.ai.setup.detect_live_host_hardware",
            return_value={"ram_total_gb": 16.0, "disk_free_gb": 1.0, "disk_drive": "E:\\"},
        ):
            intent = self.client.post(
                "/api/ai/setup/confirm-intent",
                json={"action": "pull", "model_tag": "gemma3:1b"},
            )
            self.assertEqual(intent.status_code, 200)
            tok = intent.json()["confirmation_token"]
            r4 = self.client.post(
                "/api/ai/setup/pull",
                json={"model_tag": "gemma3:1b", "confirm_license": True, "confirmation_token": tok},
            )
            self.assertEqual(r4.status_code, 400)

    def test_06_setup_pull_mocked_local_ollama_logs_and_benchmarks(self):
        mock_http_resp = MagicMock()
        mock_http_resp.status_code = 200
        mock_http_resp.content = b'{"status":"success"}'
        mock_http_resp.json.return_value = {"status": "success"}

        mock_client = AsyncMock()
        mock_client.__aenter__.return_value = mock_client
        mock_client.post.return_value = mock_http_resp

        fake_bmark = {
            "results": [{"model": "gemma3:1b", "status": "ok", "tokens_per_second": 28.4}],
        }

        with (
            patch(
                "app.services.ai.setup.detect_live_host_hardware",
                return_value={"ram_total_gb": 16.0, "ram_available_gb": 9.5, "disk_free_gb": 60.0, "disk_drive": "E:\\"},
            ),
            patch("app.services.ai.ollama.OllamaAIProvider.is_available", new=AsyncMock(return_value=True)),
            patch("app.services.ai.ollama.OllamaAIProvider.get_version", new=AsyncMock(return_value="0.6.5")),
            patch("app.services.ai.ollama.OllamaAIProvider.list_models", new=AsyncMock(return_value=[])),
            patch("app.services.ai.ollama.httpx.AsyncClient", return_value=mock_client),
            patch("app.services.ai.setup.run_local_model_benchmarks", new=AsyncMock(return_value=fake_bmark)) as bmark_mock,
        ):
            intent = self.client.post(
                "/api/ai/setup/confirm-intent",
                json={"action": "pull", "model_tag": "gemma3:1b"},
            )
            self.assertEqual(intent.status_code, 200)
            tok = intent.json()["confirmation_token"]

            res = self.client.post(
                "/api/ai/setup/pull",
                json={
                    "model_tag": "gemma3:1b",
                    "confirm_license": True,
                    "confirmation_token": tok,
                    "run_benchmark": True,
                },
            )
            self.assertEqual(res.status_code, 200)
            data = res.json()
            self.assertTrue(data["pulled"])
            self.assertEqual(data["model"], "gemma3:1b")
            self.assertEqual(data["license"], "Gemma Terms of Use")
            self.assertEqual(data["benchmark"]["results"][0]["tokens_per_second"], 28.4)

            # Verify loopback-only Ollama pull call
            mock_client.post.assert_called_once_with(
                "http://127.0.0.1:11434/api/pull",
                json={"model": "gemma3:1b", "stream": False},
            )
            bmark_mock.assert_awaited_once()

            # Verify Activity Timeline logged pull event
            tl = list_timeline_events(limit=10)
            self.assertTrue(
                any(ev.get("action") == "pull_model" and "gemma3:1b" in ev.get("target", "") for ev in tl),
                "Expected pull_model entry in activity_timeline",
            )


if __name__ == "__main__":
    unittest.main()
