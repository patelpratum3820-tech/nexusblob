"""
Batch 1 Tests: Unified Activity Timeline & Per-Action Undo (/api/actions/timeline*).
Covers auth guards, Undoable vs Can't undo tagging, per-action Undo dispatch
(file_batch, memory_create, allowlist_custom), secret redaction, and retention caps.
"""
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, os.path.abspath(os.path.join(os.path.dirname(__file__), "..")))

from tests.isolation import IsolatedNexusDB, create_test_client
from app.main import app
from app.db.database import get_db_cursor, init_db
from app.services.actions import record_action_log
from app.services.desktop_agent import organizer
from app.services.timeline import MAX_TIMELINE_ROWS, list_timeline_events, record_timeline_event


class TestActivityTimeline(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls._db_isolation = IsolatedNexusDB().enter()
        init_db()
        cls.client = create_test_client(app, authenticated=True)
        cls.unauth_client = create_test_client(app, authenticated=False)

    @classmethod
    def tearDownClass(cls):
        cls._db_isolation.exit()

    def test_01_timeline_endpoints_require_auth(self):
        self.assertEqual(self.unauth_client.get("/api/actions/timeline").status_code, 401)
        self.assertEqual(self.unauth_client.post("/api/actions/timeline/1/undo").status_code, 401)

    def test_02_non_undoable_actions_marked_cant_undo_and_rejected(self):
        record_action_log("open_app", "Chrome", "Opened Chrome.")
        res = self.client.get("/api/actions/timeline?limit=20")
        self.assertEqual(res.status_code, 200)
        items = res.json()
        chrome_row = next((i for i in items if i["action"] == "open_app" and i["target"] == "Chrome"), None)
        self.assertIsNotNone(chrome_row)
        self.assertFalse(chrome_row["undoable"])
        self.assertEqual(chrome_row["undo_label"], "Can't undo")

        undo_res = self.client.post(f"/api/actions/timeline/{chrome_row['id']}/undo")
        self.assertEqual(undo_res.status_code, 400)
        self.assertIn("Can't undo", undo_res.json()["detail"])

    def test_03_memory_and_custom_app_undo_via_timeline(self):
        mem_res = self.client.post(
            "/api/memory/add",
            json={"category": "personal_preference", "key": "timeline_editor", "content": "VS Code"},
        )
        self.assertEqual(mem_res.status_code, 200)
        mem_id = mem_res.json()["id"]

        with tempfile.TemporaryDirectory(prefix="nexus_tl_exe_") as tmpdir:
            fake_exe = Path(tmpdir) / "MyTool.exe"
            fake_exe.write_bytes(b"MZ")
            app_res = self.client.post(
                "/api/actions/allowlist/add",
                json={"display_name": "MyTool", "executable_path": str(fake_exe)},
            )
            self.assertEqual(app_res.status_code, 200)
            app_id = app_res.json()["id"]

            tl = self.client.get("/api/actions/timeline?limit=30").json()
            mem_row = next(i for i in tl if i["undo_kind"] == "memory_create" and i["undo_ref"] == mem_id)
            app_row = next(i for i in tl if i["undo_kind"] == "allowlist_custom" and i["undo_ref"] == app_id)
            self.assertTrue(mem_row["undoable"])
            self.assertEqual(mem_row["undo_label"], "Undoable")
            self.assertTrue(app_row["undoable"])

            # Undo memory creation via timeline
            u_mem = self.client.post(f"/api/actions/timeline/{mem_row['id']}/undo")
            self.assertEqual(u_mem.status_code, 200)
            self.assertTrue(u_mem.json()["undone"])
            active_mems = self.client.get("/api/memory/list").json()
            self.assertFalse(any(m["id"] == mem_id for m in active_mems))

            # Undo custom app allowlist entry via timeline
            u_app = self.client.post(f"/api/actions/timeline/{app_row['id']}/undo")
            self.assertEqual(u_app.status_code, 200)
            self.assertTrue(u_app.json()["undone"])
            custom_apps = self.client.get("/api/actions/allowlist").json()["custom_apps"]
            self.assertFalse(any(a["id"] == app_id for a in custom_apps))

            # Double undo rejected cleanly
            u_again = self.client.post(f"/api/actions/timeline/{app_row['id']}/undo")
            self.assertEqual(u_again.status_code, 400)

    def test_04_file_batch_organize_and_undo_from_timeline(self):
        with tempfile.TemporaryDirectory(prefix="nexus_tl_org_") as tmpdir:
            root = Path(tmpdir)
            pdf_file = root / "invoice.pdf"
            pdf_file.write_text("receipt", encoding="utf-8")

            with patch.dict(organizer.ORGANIZER_ALLOWED_FOLDERS, {"downloads": ("Downloads", root)}):
                prev = organizer.preview_organize("downloads")
                self.assertTrue(prev["has_changes"])
                exec_res = organizer.execute_organize_plan(prev["plan_id"], approved=True)
                self.assertTrue(exec_res["executed"])
                batch_id = exec_res["batch_id"]
                self.assertFalse(pdf_file.exists())

                tl = self.client.get("/api/actions/timeline?limit=20").json()
                org_row = next(i for i in tl if i["undo_kind"] == "file_batch" and i["undo_ref"] == batch_id)
                self.assertTrue(org_row["undoable"])
                self.assertEqual(org_row["undo_label"], "Undoable")

                undo_res = self.client.post(f"/api/actions/timeline/{org_row['id']}/undo")
                self.assertEqual(undo_res.status_code, 200)
                self.assertTrue(undo_res.json()["undone"])
                self.assertTrue(pdf_file.exists())

    def test_05_secret_redaction_and_retention_cap(self):
        fake_secret = "ghp_" + "Z9y8X7w6V5u4T3s2R1q0P9o8N7m6L5k4"
        ev = record_timeline_event(
            event_type="test_secret",
            action="test_secret",
            target=f"token={fake_secret}",
            result="ok",
            undoable=False,
        )
        self.assertIsNotNone(ev)
        self.assertNotIn(fake_secret, ev["target"])
        self.assertIn("[REDACTED:", ev["target"])

        for idx in range(MAX_TIMELINE_ROWS + 15):
            record_timeline_event("cap_test", "cap_test", f"item_{idx}", "ok", undoable=False)

        with get_db_cursor() as cursor:
            count = cursor.execute("SELECT COUNT(*) FROM activity_timeline").fetchone()[0]
        self.assertLessEqual(count, MAX_TIMELINE_ROWS)
        latest = list_timeline_events(limit=5)
        self.assertEqual(latest[0]["target"], f"item_{MAX_TIMELINE_ROWS + 14}")


if __name__ == "__main__":
    unittest.main()
