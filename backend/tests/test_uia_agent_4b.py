"""
Tests for Phase 4B: Restricted Windows UI Automation Agent (/api/actions/desktop/*).
Verifies auth, process allowlist & system-process blocks, HWND+PID+Exe rebind checks,
password & secret redaction (`input_source="ui_tree"`), and single-card approval plans.
"""
import os
import sys
import unittest
from unittest.mock import patch

sys.path.insert(0, os.path.abspath(os.path.join(os.path.dirname(__file__), "..")))

from app.main import app
from app.services.desktop_agent.uia_agent import (
    UIAAccessDeniedError,
    _is_exe_allowlisted,
    _sanitize_ui_text,
    execute_uia_plan,
    stage_uia_action,
    verify_bound_window,
)
from tests.isolation import IsolatedNexusDB, create_test_client


class TestDesktopUIAPhase4B(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls._db_isolation = IsolatedNexusDB().enter()
        cls.client = create_test_client(app)
        cls.unauth_client = create_test_client(app, authenticated=False)

    @classmethod
    def tearDownClass(cls):
        cls._db_isolation.exit()

    def test_01_auth_and_input_source_guards(self):
        self.assertEqual(self.unauth_client.get("/api/actions/desktop/windows").status_code, 401)
        self.assertEqual(
            self.unauth_client.post("/api/actions/desktop/inspect", json={"hwnd": 123}).status_code,
            401,
        )
        self.assertEqual(
            self.unauth_client.post(
                "/api/actions/desktop/stage",
                json={"hwnd": 123, "action": "focus_window", "input_source": "user_typed"},
            ).status_code,
            401,
        )
        self.assertEqual(
            self.unauth_client.post(
                "/api/actions/desktop/execute",
                json={"plan_id": "uia_none", "approved": True},
            ).status_code,
            401,
        )

        # Reject non-user_typed source (e.g. scraped UI text trying to trigger desktop automation)
        bad_src = self.client.post(
            "/api/actions/desktop/stage",
            json={"hwnd": 123, "action": "focus_window", "input_source": "ui_tree"},
        )
        self.assertEqual(bad_src.status_code, 403)

    def test_02_system_processes_and_unknown_exes_blocked(self):
        self.assertFalse(_is_exe_allowlisted(r"C:\Windows\System32\cmd.exe"))
        self.assertFalse(_is_exe_allowlisted(r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe"))
        self.assertFalse(_is_exe_allowlisted(r"C:\Windows\System32\taskmgr.exe"))
        self.assertFalse(_is_exe_allowlisted(r"C:\Temp\unknown_script_host.exe"))
        self.assertTrue(_is_exe_allowlisted(r"C:\Windows\System32\notepad.exe"))

        with patch(
            "app.services.desktop_agent.uia_agent._resolve_live_window_identity",
            return_value={
                "hwnd": 9001,
                "pid": 444,
                "title": "Administrator: PowerShell",
                "executable_path": r"C:\Windows\System32\powershell.exe",
                "exe_name": "powershell.exe",
            },
        ):
            with self.assertRaises(UIAAccessDeniedError):
                verify_bound_window(9001)

    def test_03_pid_and_executable_rebinding_detected_at_execute_time(self):
        initial_win = {
            "hwnd": 5555,
            "pid": 1111,
            "title": "Untitled - Notepad",
            "executable_path": r"C:\Windows\System32\notepad.exe",
            "exe_name": "notepad.exe",
        }
        with patch(
            "app.services.desktop_agent.uia_agent._resolve_live_window_identity",
            return_value=initial_win,
        ):
            staged = stage_uia_action(5555, action="focus_window", input_source="user_typed")
            self.assertEqual(staged["mode"], "plan_pending")

        # Suppose before Approve clicks, HWND 5555 was reused by PID 9999!
        rebound_win = {**initial_win, "pid": 9999}
        with patch(
            "app.services.desktop_agent.uia_agent._resolve_live_window_identity",
            return_value=rebound_win,
        ):
            res = execute_uia_plan(staged["plan_id"], approved=True)
            self.assertFalse(res["executed"])
            self.assertIn("PID mismatch", res["reply"])

    def test_04_password_redaction_and_secret_scrubbing(self):
        self.assertEqual(_sanitize_ui_text("MySecretPass123", is_password=True), "[REDACTED PASSWORD FIELD]")
        self.assertEqual(_sanitize_ui_text("Token ghp_abcdefghijklmnopqrstuvwxyz123456"), "[REDACTED SENSITIVE UI TEXT]")
        self.assertEqual(_sanitize_ui_text("Save Document"), "Save Document")

    def test_05_chat_router_focus_inspect_and_approve_or_deny(self):
        notepad_win = {
            "hwnd": 7777,
            "pid": 2222,
            "title": "notes.txt - Notepad",
            "executable_path": r"C:\Windows\System32\notepad.exe",
            "exe_name": "notepad.exe",
        }
        with patch("app.services.actions.list_allowlisted_windows", return_value=[notepad_win]), \
             patch("app.services.desktop_agent.uia_agent._resolve_live_window_identity", return_value=notepad_win):
            # 1) "list open windows"
            list_res = self.client.post(
                "/api/actions/route",
                json={"message": "list open windows", "input_source": "user_typed"},
            ).json()
            self.assertTrue(list_res["handled"])
            self.assertIn("notepad.exe", list_res["reply"])

            # 2) "focus notepad window" -> single-card Approve plan
            plan_res = self.client.post(
                "/api/actions/route",
                json={"message": "focus notepad window", "input_source": "user_typed"},
            ).json()
            self.assertTrue(plan_res["handled"])
            self.assertEqual(plan_res["mode"], "plan_pending")

            # Deny plan cleanly
            deny_res = self.client.post(
                "/api/actions/execute-plan",
                json={"plan_id": plan_res["plan_id"], "approved": False},
            ).json()
            self.assertFalse(deny_res["executed"])
            self.assertEqual(deny_res["mode"], "denied")


if __name__ == "__main__":
    unittest.main()
