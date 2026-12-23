"""
Secret Scrubber Safety Net Unit Tests.

Verifies:
1. Common secret patterns (API keys, GitHub/Slack/AWS/Google tokens, JWTs, Bearer headers,
   PEM private keys, URLs with embedded passwords, explicit secret assignments) are rejected
   without echoing or leaking the rejected secret text.
2. Normal engineering notes, architectural preferences, and non-secret code snippets pass unblocked.
"""
import os
import sys
import unittest

sys.path.insert(0, os.path.abspath(os.path.join(os.path.dirname(__file__), "..")))

from app.core.scrubber import SecretDetectedError, assert_no_secrets, scan_for_secret


class TestSecretScrubber(unittest.TestCase):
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
            self.assertIsNotNone(category, "Expected secret pattern match for sample")
            with self.assertRaises(SecretDetectedError) as ctx:
                assert_no_secrets("bad_entry", sample)
            self.assertNotIn(sample, str(ctx.exception))

    def test_02_normal_technical_notes_are_never_falsely_blocked(self):
        """Normal developer notes and architecture prose must pass without false positives."""
        safe_notes = [
            ("ui_palette", "Obsidian #0B0C10 with subtle accent"),
            ("auth_header", "Frontend sends X-NEXUS-Token header on localhost 127.0.0.1:8765"),
            ("local_db_note", "Use postgres://localhost/app cleanly or SQLite WAL on http://127.0.0.1:8765"),
            ("security_rule", "Store Gmail OAuth tokens in Windows keyring, never store password in plain memory"),
            ("model_budget", "Prefer gemma3:1b (2.0 GB reserve) and qwen2.5-coder:1.5b for code tasks"),
            ("python_snippet", "def verify_token(x): return hmac.compare_digest(x, expected)"),
        ]

        for key, content in safe_notes:
            assert_no_secrets(key, content)


if __name__ == "__main__":
    unittest.main()
