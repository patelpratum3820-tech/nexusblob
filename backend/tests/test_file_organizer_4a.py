"""
Tests for Phase 4A: Safe Transactional File Organizer & Verified 24h Undo (/api/actions/organize/*, /api/actions/undo/*).
Uses IsolatedNexusDB + temporary directories so real user folders and nexus.db are never modified.
"""
import os
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

sys.path.insert(0, os.path.abspath(os.path.join(os.path.dirname(__file__), "..")))

from app.main import app
from app.services.desktop_agent.organizer import (
    ORGANIZER_ALLOWED_FOLDERS,
    execute_organize_plan,
    list_undo_batches,
    preview_organize,
    undo_organize_batch,
)
from tests.isolation import IsolatedNexusDB, create_test_client


class TestFileOrganizerPhase4A(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls._db_isolation = IsolatedNexusDB().enter()
        cls.client = create_test_client(app)
        cls.unauth_client = create_test_client(app, authenticated=False)

    @classmethod
    def tearDownClass(cls):
        cls._db_isolation.exit()

    def test_01_auth_and_input_source_guards(self):
        self.assertEqual(
            self.unauth_client.post(
                "/api/actions/organize/preview",
                json={"folder_key": "downloads", "input_source": "user_typed"},
            ).status_code,
            401,
        )
        self.assertEqual(self.unauth_client.get("/api/actions/undo/batches").status_code, 401)
        self.assertEqual(self.unauth_client.post("/api/actions/undo/batch_missing").status_code, 401)

        bad_src = self.client.post(
            "/api/actions/organize/preview",
            json={"folder_key": "downloads", "input_source": "webpage_dom"},
        )
        self.assertEqual(bad_src.status_code, 403)

    def test_02_disallowed_folder_and_path_traversal_rejected(self):
        for bad in (r"C:\Windows", "../System32", "program_files", "root"):
            res = self.client.post(
                "/api/actions/organize/preview",
                json={"folder_key": bad, "input_source": "user_typed"},
            )
            self.assertEqual(res.status_code, 400)

    def test_03_preview_no_mutation_execute_conflict_safety_and_skip_partial_nested(self):
        with tempfile.TemporaryDirectory(prefix="nexus_org_", ignore_cleanup_errors=True) as tmpdir:
            root = Path(tmpdir)
            (root / "valorant_installer.exe").write_bytes(b"game-setup")
            (root / "report.pdf").write_bytes(b"new-pdf")
            (root / "photo.png").write_bytes(b"png-bytes")
            (root / "movie.crdownload").write_bytes(b"partial-download")
            (root / "Documents").mkdir()
            (root / "Documents" / "report.pdf").write_bytes(b"existing-report")
            (root / "NestedGameDir").mkdir()
            (root / "NestedGameDir" / "save.dat").write_bytes(b"keep-inside-subdir")

            prev = preview_organize(folder_key="downloads", root_override=root)
            self.assertTrue(prev["has_changes"])
            self.assertEqual(prev["total_files"], 3)

            # Preview MUST NOT mutate disk
            self.assertTrue((root / "valorant_installer.exe").exists())
            self.assertTrue((root / "report.pdf").exists())
            self.assertTrue((root / "photo.png").exists())

            exec_res = execute_organize_plan(prev["plan_id"], approved=True)
            self.assertTrue(exec_res["executed"])
            self.assertEqual(exec_res["moved_count"], 3)

            # Check non-overwriting destination & untouched partial/nested files
            self.assertTrue((root / "Games" / "valorant_installer.exe").is_file())
            self.assertTrue((root / "Images" / "photo.png").is_file())
            self.assertEqual((root / "Documents" / "report.pdf").read_bytes(), b"existing-report")
            self.assertEqual((root / "Documents" / "report (2).pdf").read_bytes(), b"new-pdf")
            self.assertTrue((root / "movie.crdownload").is_file())
            self.assertTrue((root / "NestedGameDir" / "save.dat").is_file())

    def test_04_verified_undo_restores_and_protects_modified_files(self):
        with tempfile.TemporaryDirectory(prefix="nexus_undo_", ignore_cleanup_errors=True) as tmpdir:
            root = Path(tmpdir)
            (root / "notes.txt").write_bytes(b"original-notes")
            (root / "clip.mp4").write_bytes(b"video-data")

            prev = preview_organize(folder_key="downloads", root_override=root)
            exec_res = execute_organize_plan(prev["plan_id"], approved=True)
            batch_id = exec_res["batch_id"]
            self.assertIsNotNone(batch_id)

            # Modify clip.mp4 externally after move -> Undo must refuse to blindly overwrite modified file
            moved_clip = root / "Videos" / "clip.mp4"
            moved_clip.write_bytes(b"modified-video-bytes-longer")

            batches = list_undo_batches(limit=5)
            self.assertTrue(any(b["batch_id"] == batch_id and b["can_undo"] for b in batches))

            undo_res = undo_organize_batch(batch_id=batch_id, root_override=root)
            self.assertTrue(undo_res["undone"])
            self.assertEqual(undo_res["restored_count"], 1)
            self.assertTrue((root / "notes.txt").is_file())
            self.assertFalse((root / "Documents").exists())  # empty folder pruned cleanly
            self.assertEqual(len(undo_res["skipped"]), 1)
            self.assertIn("modified externally", undo_res["skipped"][0]["reason"])
            self.assertTrue(moved_clip.is_file())

    def test_05_chat_router_games_sorting_preview_approve_and_question_passthru(self):
        with tempfile.TemporaryDirectory(prefix="nexus_chat_org_", ignore_cleanup_errors=True) as tmpdir:
            fake_downloads = Path(tmpdir)
            (fake_downloads / "minecraft_setup.exe").write_bytes(b"mc")
            (fake_downloads / "invoice.pdf").write_bytes(b"pdf")

            patched_folders = {
                **ORGANIZER_ALLOWED_FOLDERS,
                "downloads": ("Downloads", fake_downloads),
                "download": ("Downloads", fake_downloads),
            }
            with patch("app.services.desktop_agent.organizer.ORGANIZER_ALLOWED_FOLDERS", patched_folders):
                # Normal question goes to chat
                chat_res = self.client.post(
                    "/api/actions/route",
                    json={"message": "explain how to organize game files?", "input_source": "user_typed"},
                ).json()
                self.assertFalse(chat_res["handled"])

                # "put all game files in downloads into one folder" -> Preview Plan Card
                plan_res = self.client.post(
                    "/api/actions/route",
                    json={"message": "put all game files in downloads into games folder", "input_source": "user_typed"},
                ).json()
                self.assertTrue(plan_res["handled"])
                self.assertEqual(plan_res["mode"], "plan_pending")
                self.assertIn("1 -> Games", plan_res["reply"])
                # Still untouched until user clicks Approve
                self.assertTrue((fake_downloads / "minecraft_setup.exe").exists())

                # User clicks Approve on Plan Card
                exec_res = self.client.post(
                    "/api/actions/execute-plan",
                    json={"plan_id": plan_res["plan_id"], "approved": True},
                ).json()
                self.assertTrue(exec_res["executed"])
                self.assertTrue((fake_downloads / "Games" / "minecraft_setup.exe").is_file())
                # Unmatched non-game invoice stays untouched!
                self.assertTrue((fake_downloads / "invoice.pdf").is_file())


if __name__ == "__main__":
    unittest.main()
