"""
Batch 3D Tests: Memory Secret Scrubber Safety Net.

Verifies:
1. Common secret patterns (API keys, GitHub/Slack/AWS/Google tokens, JWTs, Bearer headers,
   PEM private keys, URLs with embedded passwords, explicit secret assignments) are rejected
   on both add_memory and update_memory as well as via /api/memory HTTP endpoints.
2. Error responses never echo or leak the rejected secret text.
3. Normal engineering notes, architectural preferences, and non-secret code snippets pass unblocked.
"""
import os
import sys
import unittest

sys.path.insert(0, os.path.abspath(os.path.join(os.path.dirname(__file__), "..")))

from tests.isolation import IsolatedNexusDB, create_test_client
from app.core.scrubber import SecretDetectedError, assert_no_secrets, scan_for_secret
from app.main import app
from app.services.memory import MemoryService


class TestMemorySecretScrubber(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls._db_isolation = IsolatedNexusDB().enter()
        cls.client = create_test_client(app)
        cls.mem_service = MemoryService()

    @classmethod
    def tearDownClass(cls):
        cls._db_isolation.exit()

    def test_01_blocks_common_secret_patterns_without_echoing_value(self):
        """Common credential shapes must be blocked without leaking matched secrets."""
        secrets_samples = [
            "ghp_" + "A1b2C3d4E5f6G7h8I9j0K1l2M3n4O5p6",
            "github_pat_" + "11ABCDEFG0123456789_xyzABCDEFGHIJKLMN",
            "sk-proj-" + "AbCdEfGhIjKlMnOpQrStUvWxYz123456",
            "sk-" + "AbCdEfGhIjKlMnOpQrStUvWxYz123456",
            "AKIA" + "IOSFODNN7EXAMPLE",
            "AIza" + "SyDaGmWKa4JsXZ-HjGw7ISLn_3namVALIDKEY",
            "-".join(["xoxb", "1234567890", "1234567890", "abcdefghijklmnopqrstuvwx"]),
            "Bearer " + "eyJhbGciOiJIUzI1NiJ9.payloadvalue12345.sig123456",
            "eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9." + "eyJzdWIiOiIxMjM0NTY3ODkwIn0.SflKxwRJSMeKKF2QT4fwpMeJf36POk6yJV_adQssw5c",
            "-----BEGIN RSA PRIVATE KEY-----" + "\nMIIEowIBAAKCAQEA...\n" + "-----END RSA PRIVATE KEY-----",
            "postgresql://admin:" + "Sup3rS3cretPass@localhost:5432/nexus",
            "password=" + "MyRealPassw0rd123",
        ]

        for sample in secrets_samples:
            category = scan_for_secret(sample)
            self.assertIsNotNone(category, f"Expected secret pattern match for category sample")
            with self.assertRaises(SecretDetectedError) as ctx:
                self.mem_service.add_memory("technical_doc", "bad_entry", sample)
            self.assertNotIn(sample, str(ctx.exception))

            # Must also fail via REST endpoint with HTTP 400 and no leaked secret in body
            res = self.client.post(
                "/api/memory/add",
                json={"category": "technical_doc", "key": "api_note", "content": sample},
            )
            self.assertEqual(res.status_code, 400)
            self.assertNotIn(sample, res.text)

    def test_02_blocks_secrets_on_key_and_on_update_endpoint(self):
        """Scrubber must guard memory keys as well as PUT /api/memory/{id} updates."""
        bad_token = "ghp_" + "Z9y8X7w6V5u4T3s2R1q0P9o8N7m6L5k4"
        with self.assertRaises(SecretDetectedError):
            self.mem_service.add_memory("technical_doc", bad_token, "harmless description")

        # Create clean entry first
        created = self.client.post(
            "/api/memory/add",
            json={"category": "project_decision", "key": "auth_strategy", "content": "Use OS keyring for OAuth tokens"},
        )
        self.assertEqual(created.status_code, 200)
        mem_id = created.json()["id"]

        # Attempt to overwrite clean entry with a secret via PUT
        upd = self.client.put(
            f"/api/memory/{mem_id}",
            json={"content": "client_secret=super-secret-value-9999"},
        )
        self.assertEqual(upd.status_code, 400)
        self.assertNotIn("super-secret-value-9999", upd.text)

        # Confirm original clean content stayed intact
        items = self.client.get("/api/memory/list?category=project_decision").json()
        matched = [m for m in items if m["id"] == mem_id]
        self.assertEqual(len(matched), 1)
        self.assertEqual(matched[0]["content"], "Use OS keyring for OAuth tokens")

    def test_03_normal_technical_notes_are_never_falsely_blocked(self):
        """Normal developer notes and architecture prose must store cleanly without false positives."""
        safe_notes = [
            ("ui_palette", "Obsidian #0B0C10 with subtle lavender #9D8CFF accent"),
            ("auth_header", "Frontend sends X-NEXUS-Token header on localhost 127.0.0.1:8765"),
            ("local_db_note", "Use postgres://localhost/app cleanly or SQLite WAL on http://127.0.0.1:8765"),
            ("security_rule", "Store Gmail OAuth tokens in Windows keyring, never store password in plain memory"),
            ("model_budget", "Prefer gemma3:1b (2.0 GB reserve) and qwen2.5-coder:1.5b for code tasks"),
            ("python_snippet", "def verify_token(x): return hmac.compare_digest(x, expected)"),
        ]

        for key, content in safe_notes:
            assert_no_secrets(key, content)
            res = self.client.post(
                "/api/memory/add",
                json={"category": "personal_preference", "key": key, "content": content},
            )
            self.assertEqual(res.status_code, 200, f"Falsely blocked harmless note '{key}': {res.text}")
            self.assertEqual(res.json()["status"], "stored")


if __name__ == "__main__":
    unittest.main()
