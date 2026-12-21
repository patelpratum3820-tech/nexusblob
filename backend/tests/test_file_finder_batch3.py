"""
Batch 3 Tests: Safe File Finder, Opt-In FTS5 Content Index, and Safe Organizer.
Uses IsolatedNexusDB + temp directories under tests/ (outside Windows/AppData) so
the user's real personal folders and nexus.db are never modified.
"""
from datetime import datetime, timezone
import os
from pathlib import Path
import shutil
import sys
import tempfile
import unittest
from unittest.mock import patch

sys.path.insert(0, os.path.abspath(os.path.join(os.path.dirname(__file__), "..")))

from app.main import app
from app.services.desktop_agent.finder import (
    index_enabled_folder,
    search_enabled_files,
    toggle_preset_folder,
    validate_safe_user_folder,
)
from app.services.desktop_agent.organizer import (
    execute_organize_plan,
    preview_organize,
    undo_organize_batch,
    validate_suggested_folder_name,
)
from app.services.timeline import list_timeline_events
from tests.isolation import IsolatedNexusDB, create_test_client


class TestFileFinderBatch3(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls._db_isolation = IsolatedNexusDB().enter()
        cls.client = create_test_client(app)
        cls.unauth_client = create_test_client(app, authenticated=False)
        cls._tests_root = Path(__file__).resolve().parent

    @classmethod
    def tearDownClass(cls):
        cls._db_isolation.exit()

    def test_01_auth_guards_on_files_endpoints(self):
        self.assertEqual(self.unauth_client.get("/api/files/folders").status_code, 401)
        self.assertEqual(
            self.unauth_client.post("/api/files/folders/toggle", json={"folder_key": "downloads", "enabled": True}).status_code,
            401,
        )
        self.assertEqual(
            self.unauth_client.post("/api/files/folders/add", json={"folder_path": str(self._tests_root)}).status_code,
            401,
        )
        self.assertEqual(self.unauth_client.post("/api/files/search", json={"query": "report"}).status_code, 401)

    def test_02_blocked_system_paths_and_traversal_rejected(self):
        blocked_candidates = [
            r"C:\Windows",
            r"C:\Windows\System32",
            r"C:\Program Files",
            r"C:\Program Files (x86)",
            r"C:\ProgramData",
            r"C:\\",
            str(Path.home() / "AppData"),
            str(Path.home() / "AppData" / "Local"),
            str(self._tests_root / ".." / "app"),
        ]
        for cand in blocked_candidates:
            res = self.client.post("/api/files/folders/add", json={"folder_path": cand})
            self.assertEqual(res.status_code, 400, f"Expected 400 for unsafe folder {cand}, got {res.status_code}")

    def test_03_symlinks_and_junctions_rejected(self):
        with tempfile.TemporaryDirectory(prefix="_tmp_b3_link_", dir=self._tests_root) as tmpdir:
            real_dir = Path(tmpdir) / "real_folder"
            real_dir.mkdir()
            link_dir = Path(tmpdir) / "symlink_folder"
            try:
                os.symlink(real_dir, link_dir, target_is_directory=True)
            except OSError:
                with patch("app.services.desktop_agent.finder.is_reparse_or_symlink", return_value=True):
                    with self.assertRaises(ValueError):
                        validate_safe_user_folder(str(real_dir))
                return

            with self.assertRaises(ValueError):
                validate_safe_user_folder(str(link_dir))

    def test_04_enable_search_filters_and_skip_hidden_temp(self):
        with tempfile.TemporaryDirectory(prefix="_tmp_b3_search_", dir=self._tests_root) as tmpdir:
            root = Path(tmpdir)
            work_dir = root / "WorkFiles"
            sub_dir = work_dir / "invoices"
            sub_dir.mkdir(parents=True)

            big_pdf = sub_dir / "budget_2026_report.pdf"
            big_pdf.write_bytes(b"%PDF-1.4\n" + (b"X" * 4096))

            small_txt = work_dir / "shopping_notes.txt"
            small_txt.write_text("Buy groceries and milk", encoding="utf-8")

            img_file = work_dir / "holiday_photo.png"
            img_file.write_bytes(b"\x89PNG\r\n\x1a\n" + (b"I" * 2048))

            # Hidden dot-file and partial download must be skipped
            (work_dir / ".hidden_report.pdf").write_bytes(b"hidden")
            (work_dir / "budget_2026_report.crdownload").write_bytes(b"partial")

            # Add custom folder cleanly via API
            add_res = self.client.post(
                "/api/files/folders/add",
                json={"folder_path": str(work_dir), "display_name": "Temp Work"},
            )
            self.assertEqual(add_res.status_code, 200)
            folder_id = add_res.json()["id"]

            try:
                # 1. Name query scoped to added folder
                r1 = self.client.post(
                    "/api/files/search",
                    json={"query": "budget", "folder_id": folder_id},
                )
                self.assertEqual(r1.status_code, 200)
                names1 = [item["filename"] for item in r1.json()["results"]]
                self.assertEqual(names1, ["budget_2026_report.pdf"])

                # 2. Type filter ("images")
                r2 = self.client.post(
                    "/api/files/search",
                    json={"file_type": "images", "folder_id": folder_id},
                )
                self.assertEqual(r2.status_code, 200)
                names2 = [item["filename"] for item in r2.json()["results"]]
                self.assertEqual(names2, ["holiday_photo.png"])

                # 3. Minimum size filter (>= 3 KB skips small_txt and img_file)
                r3 = self.client.post(
                    "/api/files/search",
                    json={"min_size_kb": 3.0, "folder_id": folder_id},
                )
                self.assertEqual(r3.status_code, 200)
                names3 = [item["filename"] for item in r3.json()["results"]]
                self.assertEqual(names3, ["budget_2026_report.pdf"])

                # 4. Date filter (future date excludes existing files)
                r4 = self.client.post(
                    "/api/files/search",
                    json={"modified_after": "2099-01-01", "folder_id": folder_id},
                )
                self.assertEqual(r4.status_code, 200)
                self.assertEqual(r4.json()["results"], [])
            finally:
                self.client.delete(f"/api/files/folders/{folder_id}")

    def test_05_opt_in_fts5_content_index_and_secret_skip(self):
        with tempfile.TemporaryDirectory(prefix="_tmp_b3_fts_", dir=self._tests_root) as tmpdir:
            folder = Path(tmpdir) / "NotesVault"
            folder.mkdir()

            safe_note = folder / "architecture.md"
            safe_note.write_text("NEXUS hybrid search uses SQLite FTS5 trigram indexes locally.", encoding="utf-8")

            secret_note = folder / "credentials_dump.txt"
            secret_note.write_text("password = super_secret_local_token_999\nphrase=alphaomega", encoding="utf-8")

            add_res = self.client.post(
                "/api/files/folders/add",
                json={"folder_path": str(folder), "display_name": "Notes Vault", "content_index_enabled": False},
            )
            self.assertEqual(add_res.status_code, 200)
            folder_id = add_res.json()["id"]

            try:
                # Indexing while opt-in is False fails
                blocked_idx = self.client.post(f"/api/files/index/{folder_id}")
                self.assertEqual(blocked_idx.status_code, 400)

                # Enable opt-in content index
                ci_res = self.client.post(
                    f"/api/files/folders/{folder_id}/content-index",
                    json={"content_index_enabled": True},
                )
                self.assertEqual(ci_res.status_code, 200)
                self.assertTrue(ci_res.json()["content_index_enabled"])

                # Index now
                idx_res = self.client.post(f"/api/files/index/{folder_id}")
                self.assertEqual(idx_res.status_code, 200)
                payload = idx_res.json()
                self.assertEqual(payload["indexed_files"], 1)
                self.assertEqual(payload["skipped_secrets"], 1)

                # Search FTS5 content for word inside architecture.md (not in filename)
                s_res = self.client.post(
                    "/api/files/search",
                    json={"query": "trigram", "folder_id": folder_id, "use_content_index": True},
                )
                self.assertEqual(s_res.status_code, 200)
                data = s_res.json()
                self.assertTrue(data["content_fts_used"])
                self.assertEqual([r["filename"] for r in data["results"]], ["architecture.md"])
            finally:
                self.client.delete(f"/api/files/folders/{folder_id}")

    def test_06_model_suggested_folder_name_validation(self):
        self.assertEqual(validate_suggested_folder_name("  Work Documents "), "Work Documents")
        self.assertEqual(validate_suggested_folder_name("2026_Invoices-Q4"), "2026_Invoices-Q4")
        with self.assertRaises(ValueError):
            validate_suggested_folder_name("../escape")
        with self.assertRaises(ValueError):
            validate_suggested_folder_name("sub/folder")
        with self.assertRaises(ValueError):
            validate_suggested_folder_name("nul")
        with self.assertRaises(ValueError):
            validate_suggested_folder_name("bad<name>")

    def test_07_organize_by_date_conflict_rename_in_use_skip_and_timeline_undo(self):
        with tempfile.TemporaryDirectory(prefix="_tmp_b3_org_", dir=self._tests_root) as tmpdir:
            sandbox = Path(tmpdir)
            f1 = sandbox / "photo.jpg"
            f1.write_bytes(b"IMG_NEW")
            f2 = sandbox / "notes.txt"
            f2.write_text("hello", encoding="utf-8")
            in_use_file = sandbox / "locked.docx"
            in_use_file.write_bytes(b"LOCKED")

            ym = datetime.fromtimestamp(f1.stat().st_mtime, tz=timezone.utc).strftime("%Y-%m")
            existing_month_dir = sandbox / ym
            existing_month_dir.mkdir()
            # Pre-create collision so organizer must rename cleanly without overwriting
            (existing_month_dir / "photo.jpg").write_bytes(b"IMG_EXISTING")

            # Register enabled custom folder so organizer resolves folder_id cleanly
            add_res = self.client.post(
                "/api/files/folders/add",
                json={"folder_path": str(sandbox), "display_name": "Org Sandbox"},
            )
            self.assertEqual(add_res.status_code, 200)
            folder_id = add_res.json()["id"]

            def fake_in_use(p: Path) -> bool:
                return Path(p).name == "locked.docx"

            try:
                with patch("app.services.desktop_agent.organizer.is_file_in_use", side_effect=fake_in_use):
                    prev_resp = self.client.post(
                        "/api/actions/organize/preview",
                        json={"folder_key": folder_id, "group_by": "date", "input_source": "user_typed"},
                    )
                    self.assertEqual(prev_resp.status_code, 200)
                    prev = prev_resp.json()
                    self.assertTrue(prev["has_changes"])
                    moves_by_name = {m["filename"]: m for m in prev["moves"]}
                    self.assertIn("photo.jpg", moves_by_name)
                    self.assertIn("notes.txt", moves_by_name)
                    self.assertNotIn("locked.docx", moves_by_name)
                    self.assertTrue(moves_by_name["photo.jpg"]["dest_path"].endswith("photo (2).jpg"))

                    exec_res = execute_organize_plan(prev["plan_id"], approved=True)
                    self.assertEqual(exec_res["moved_count"], 2)
                    batch_id = exec_res["batch_id"]

                    # Verify existing photo untouched & locked file unmoved
                    self.assertEqual((existing_month_dir / "photo.jpg").read_bytes(), b"IMG_EXISTING")
                    self.assertEqual((existing_month_dir / "photo (2).jpg").read_bytes(), b"IMG_NEW")
                    self.assertTrue(in_use_file.exists())

                    # Verify Batch 1 timeline shows Undoable file_organize entry
                    tl = list_timeline_events(limit=20)
                    matching = [e for e in tl if e.get("undo_ref") == batch_id]
                    self.assertEqual(len(matching), 1)
                    self.assertEqual(matching[0]["undo_label"], "Undoable")

                    # Undo restores exact original paths without touching existing photo
                    undo_res = undo_organize_batch(batch_id)
                    self.assertEqual(undo_res["restored_count"], 2)
                    self.assertEqual(f1.read_bytes(), b"IMG_NEW")
                    self.assertEqual(f2.read_text(encoding="utf-8"), "hello")
                    self.assertEqual((existing_month_dir / "photo.jpg").read_bytes(), b"IMG_EXISTING")
            finally:
                self.client.delete(f"/api/files/folders/{folder_id}")


if __name__ == "__main__":
    unittest.main()
