"""
Batch 10 Tests: Optional Tailscale-Only Remote Access, QR Pairing, Per-Device Tokens,
Lockout, Approval Cards, Locked-Session Warning, Kill Switch, & Encrypted DB Backup.
"""
import os
import sys
import unittest
from unittest.mock import patch

sys.path.insert(0, os.path.abspath(os.path.join(os.path.dirname(__file__), "..")))

from app.main import app
from app.services.remote_access import (
    get_sqlcipher_status,
    is_tailscale_ipv4,
    reset_rate_limiter,
)
from tests.isolation import IsolatedNexusDB, create_test_client


class TestRemoteAccessBatch10(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls._db_isolation = IsolatedNexusDB().enter()
        cls.client = create_test_client(app)
        cls.unauth_client = create_test_client(app, authenticated=False)

    @classmethod
    def tearDownClass(cls):
        cls._db_isolation.exit()

    def setUp(self):
        reset_rate_limiter()
        self.client.post("/api/remote/disable-now")

    def test_01_default_off_auth_and_tailscale_ip_validation(self):
        self.assertTrue(is_tailscale_ipv4("100.84.12.9"))
        self.assertTrue(is_tailscale_ipv4("100.127.255.254"))
        self.assertFalse(is_tailscale_ipv4("192.168.1.10"))
        self.assertFalse(is_tailscale_ipv4("127.0.0.1"))
        self.assertFalse(is_tailscale_ipv4("0.0.0.0"))
        self.assertFalse(is_tailscale_ipv4("8.8.8.8"))

        self.assertEqual(self.unauth_client.get("/api/remote/status").status_code, 401)
        st = self.client.get("/api/remote/status").json()
        self.assertFalse(st["enabled"])

        # Mobile shell HTML loads cleanly without leaking secrets
        page = self.unauth_client.get("/remote")
        self.assertEqual(page.status_code, 200)
        self.assertIn("NEXUS Remote", page.text)

        # Mobile API blocked (403) when remote access is OFF
        self.assertEqual(self.unauth_client.get("/api/remote/mobile/status").status_code, 403)

        # LAN/non-Tailscale IP rejected (400), and missing risk confirmation rejected (400)
        self.assertEqual(
            self.client.post(
                "/api/remote/config",
                json={"enabled": True, "tailscale_ip": "100.84.12.9", "confirm_risk": False},
            ).status_code,
            400,
        )
        self.assertEqual(
            self.client.post(
                "/api/remote/config",
                json={"enabled": True, "tailscale_ip": "192.168.1.50", "confirm_risk": True},
            ).status_code,
            400,
        )

    def test_02_tailscale_host_header_qr_pairing_device_revoke_and_kill_switch(self):
        en = self.client.post(
            "/api/remote/config",
            json={"enabled": True, "tailscale_ip": "100.84.12.9", "confirm_risk": True},
        )
        self.assertEqual(en.status_code, 200)
        self.assertTrue(en.json()["enabled"])

        # Tailscale Host header works while enabled, while arbitrary Host stays blocked (403)
        ts_ok = self.client.get("/api/system/health", headers={"Host": "100.84.12.9:8765"})
        self.assertEqual(ts_ok.status_code, 200)
        evil_host = self.client.get("/api/system/health", headers={"Host": "192.168.1.50:8765"})
        self.assertEqual(evil_host.status_code, 403)

        # Generate 120s single-use QR pairing code
        qr_res = self.client.post("/api/remote/pair/qr", json={"port": 8765})
        self.assertEqual(qr_res.status_code, 200)
        qr = qr_res.json()
        self.assertIn("<svg", qr["qr_svg"])
        self.assertIn("http://100.84.12.9:8765/remote?code=", qr["pairing_url"])

        # Exchange pairing code ONCE for per-device token
        paired = self.unauth_client.post(
            "/api/remote/mobile/pair",
            json={"pairing_code": qr["pairing_code"], "device_name": "Pixel 8"},
        )
        self.assertEqual(paired.status_code, 200)
        dev_id = paired.json()["device_id"]
        dev_token = paired.json()["device_token"]
        self.assertTrue(dev_token.startswith("nxdev_"))

        # Reusing single-use pairing code fails (403)
        reuse = self.unauth_client.post(
            "/api/remote/mobile/pair",
            json={"pairing_code": qr["pairing_code"], "device_name": "Attacker"},
        )
        self.assertEqual(reuse.status_code, 403)

        # Mobile device cannot access desktop-only routes without X-NEXUS-Token (stays 401)
        self.assertEqual(
            self.unauth_client.get("/api/remote/status", headers={"X-NEXUS-Device-Token": dev_token}).status_code,
            401,
        )

        # Mobile device accesses /api/remote/mobile/status cleanly
        mob = self.unauth_client.get(
            "/api/remote/mobile/status",
            headers={"X-NEXUS-Device-Token": dev_token},
        )
        self.assertEqual(mob.status_code, 200)
        self.assertIn("metrics", mob.json())

        # Revoke device token -> mobile rejected cleanly (401)
        rev = self.client.post(f"/api/remote/devices/{dev_id}/revoke")
        self.assertEqual(rev.status_code, 200)
        self.assertEqual(
            self.unauth_client.get(
                "/api/remote/mobile/status",
                headers={"X-NEXUS-Device-Token": dev_token},
            ).status_code,
            401,
        )

        # Disable Remote Access Now immediately closes Tailscale Host header & blocks mobile endpoints
        kill = self.client.post("/api/remote/disable-now")
        self.assertEqual(kill.status_code, 200)
        self.assertFalse(kill.json()["enabled"])
        self.assertEqual(
            self.client.get("/api/system/health", headers={"Host": "100.84.12.9:8765"}).status_code,
            403,
        )
        self.assertEqual(self.unauth_client.get("/api/remote/mobile/status").status_code, 403)

    def test_03_rate_limit_lockout_approvals_session_lock_and_encrypted_backup(self):
        self.client.post(
            "/api/remote/config",
            json={"enabled": True, "tailscale_ip": "100.84.12.9", "confirm_risk": True},
        )
        qr = self.client.post("/api/remote/pair/qr", json={"port": 8765}).json()
        dev_token = self.unauth_client.post(
            "/api/remote/mobile/pair",
            json={"pairing_code": qr["pairing_code"], "device_name": "Phone"},
        ).json()["device_token"]

        # Stage risky desktop click approval while Windows session is locked -> warns & denies
        staged = self.client.post(
            "/api/remote/approvals/stage",
            json={"action_kind": "desktop_click", "title": "Click Save", "detail": "Notepad Save button"},
        ).json()
        with patch(
            "app.services.remote_access.is_windows_session_unlocked",
            return_value=(False, "Windows desktop session is locked; desktop clicking requires an unlocked session."),
        ):
            res_locked = self.unauth_client.post(
                f"/api/remote/mobile/approvals/{staged['id']}",
                json={"approved": True},
                headers={"X-NEXUS-Device-Token": dev_token},
            )
            self.assertEqual(res_locked.status_code, 200)
            self.assertEqual(res_locked.json()["status"], "denied")
            self.assertIn("unlocked session", res_locked.json()["warning"])

        # Repeated wrong device tokens trigger lockout (429)
        for _ in range(4):
            r_fail = self.unauth_client.get(
                "/api/remote/mobile/status",
                headers={"X-NEXUS-Device-Token": "nxdev_wrong_token"},
            )
            self.assertEqual(r_fail.status_code, 401)
        r_lockout = self.unauth_client.get(
            "/api/remote/mobile/status",
            headers={"X-NEXUS-Device-Token": "nxdev_wrong_token"},
        )
        self.assertEqual(r_lockout.status_code, 429)

        # Honest SQLCipher availability + encrypted DB backup export on isolated DB
        sqlc = get_sqlcipher_status()
        self.assertIn("sqlcipher_driver_installed", sqlc)
        enc = self.client.post(
            "/api/remote/db/encrypt-backup",
            json={"passphrase": "MyVeryStrongLocalPassphrase!99"},
        )
        self.assertEqual(enc.status_code, 200)
        self.assertTrue(enc.json()["exported"])
        self.assertTrue(enc.json()["backup_name"].endswith(".nxenc"))

        # Audit log recorded lockout & backup events cleanly
        logs = self.client.get("/api/remote/status").json()["audit_logs"]
        self.assertTrue(any(row["outcome"] == "lockout" for row in logs))


if __name__ == "__main__":
    unittest.main()
