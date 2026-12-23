"""
Unit tests for Screen Observation & Offline Windows OCR.
"""
import os
import sys
import unittest

sys.path.insert(0, os.path.abspath(os.path.join(os.path.dirname(__file__), "..")))

from tests.isolation import IsolatedNexusDB, create_test_client
from app.main import app
from app.services.screen_observe import find_best_ocr_match, is_blocked_exe


class TestScreenObserve(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls._db_isolation = IsolatedNexusDB().enter()
        cls.client = create_test_client(app)

    @classmethod
    def tearDownClass(cls):
        cls._db_isolation.exit()

    def test_blocks_protected_system_executables(self):
        self.assertTrue(is_blocked_exe("cmd.exe"))
        self.assertTrue(is_blocked_exe(r"C:\Windows\System32\powershell.exe"))
        self.assertTrue(is_blocked_exe("TaskMgr.exe"))
        self.assertFalse(is_blocked_exe("Spotify.exe"))
        self.assertFalse(is_blocked_exe("chrome.exe"))

    def test_find_best_ocr_match_prefers_exact_and_returns_center(self):
        blocks = [
            {"text": "Play All", "center_x": 100, "center_y": 200},
            {"text": "Play", "center_x": 420, "center_y": 360},
            {"text": "Settings", "center_x": 800, "center_y": 50},
        ]
        exact = find_best_ocr_match(blocks, "play")
        self.assertIsNotNone(exact)
        self.assertEqual(exact["center_x"], 420)
        self.assertEqual(exact["center_y"], 360)

        sub = find_best_ocr_match(blocks, "sett")
        self.assertIsNotNone(sub)
        self.assertEqual(sub["text"], "Settings")

        self.assertIsNone(find_best_ocr_match(blocks, "nonexistent_button_xyz"))

    def test_observe_window_endpoint_requires_token(self):
        unauth = self.client.get("/api/observe/window", headers={"X-NEXUS-Token": ""})
        self.assertEqual(unauth.status_code, 401)

        ok = self.client.get("/api/observe/window")
        self.assertEqual(ok.status_code, 200)
        data = ok.json()
        self.assertIn("hwnd", data)
        self.assertIn("exe_name", data)
        self.assertIn("blocked", data)


if __name__ == "__main__":
    unittest.main()
