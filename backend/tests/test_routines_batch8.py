"""
Batch 8 Tests: Timeline-Mined One-Click Routines (/api/actions/routines/*).
Covers auth/input guards, activity_timeline-only pattern detection across days/time buckets,
allowlist validation, explicit approval before run, mocked step execution (zero real apps launched),
and activity timeline logging.
"""
import os
import sys
import unittest
from unittest.mock import patch

sys.path.insert(0, os.path.abspath(os.path.join(os.path.dirname(__file__), "..")))

from app.db.database import get_db_cursor
from app.main import app
from app.services.routines import time_bucket_for_timestamp
from app.services.timeline import list_timeline_events
from tests.isolation import IsolatedNexusDB, create_test_client


class TestRoutinesBatch8(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls._db_isolation = IsolatedNexusDB().enter()
        cls.client = create_test_client(app)
        cls.unauth_client = create_test_client(app, authenticated=False)

    @classmethod
    def tearDownClass(cls):
        cls._db_isolation.exit()

    def test_01_auth_and_input_guards(self):
        self.assertEqual(self.unauth_client.get("/api/actions/routines").status_code, 401)
        self.assertEqual(
            self.unauth_client.post(
                "/api/actions/routines/approve",
                json={"name": "Test", "steps": [{"action": "open_app", "target": "chrome"}]},
            ).status_code,
            401,
        )
        self.assertEqual(
            self.unauth_client.post(
                "/api/actions/routines/rtn_missing/run",
                json={"approved": True, "input_source": "user_typed"},
            ).status_code,
            401,
        )

        # Untrusted input_source rejected
        bad_src = self.client.post(
            "/api/actions/routines/approve",
            json={
                "name": "Bad Src",
                "steps": [{"action": "open_app", "target": "chrome"}],
                "input_source": "web_page",
            },
        )
        self.assertEqual(bad_src.status_code, 400)

        # Disallowed or Level 3 step rejected cleanly
        bad_step = self.client.post(
            "/api/actions/routines/approve",
            json={
                "name": "Evil Routine",
                "steps": [{"action": "run_shell", "target": "cmd.exe /c dir"}],
                "input_source": "user_typed",
            },
        )
        self.assertEqual(bad_step.status_code, 400)

    def test_02_time_buckets_and_timeline_only_pattern_suggestions(self):
        self.assertEqual(time_bucket_for_timestamp("2026-12-10 08:30:00"), ("2026-12-10", "morning"))
        self.assertEqual(time_bucket_for_timestamp("2026-12-10 19:15:00"), ("2026-12-10", "evening"))

        # Seed two distinct evenings in activity_timeline with Chrome + VS Code + YouTube
        with get_db_cursor() as cursor:
            rows = [
                ("action_open_app", "open_app", "chrome", "success", "2026-12-10 19:05:00"),
                ("action_open_app", "open_app", "vscode", "success", "2026-12-10 19:06:00"),
                ("action_open_app", "open_app", "chrome", "success", "2026-12-11 19:10:00"),
                ("action_open_app", "open_app", "vscode", "success", "2026-12-11 19:11:00"),
                # Single-day entry in morning should NOT trigger a suggestion
                ("action_open_app", "open_app", "notepad", "success", "2026-12-11 09:00:00"),
            ]
            for ev_type, act, tgt, res_str, ts in rows:
                cursor.execute(
                    """
                    INSERT INTO activity_timeline
                    (event_type, action, target, result, undoable, undo_status, created_at)
                    VALUES (?, ?, ?, ?, 0, 'none', ?)
                    """,
                    (ev_type, act, tgt, res_str, ts),
                )

        res = self.client.get("/api/actions/routines")
        self.assertEqual(res.status_code, 200)
        suggestions = res.json()["suggestions"]
        self.assertGreaterEqual(len(suggestions), 1)
        top = suggestions[0]
        self.assertEqual(top["time_bucket"], "evening")
        self.assertEqual(top["days_observed"], 2)
        self.assertEqual(top["source"], "activity_timeline")
        targets = {s["target"] for s in top["steps"]}
        self.assertEqual(targets, {"chrome", "vscode"})

    def test_03_approve_and_one_click_run_mocked_and_logged(self):
        # Approve routine explicitly
        approved_res = self.client.post(
            "/api/actions/routines/approve",
            json={
                "name": "Evening Dev Routine",
                "time_bucket": "evening",
                "pattern_key": "evening::open_app:chrome|open_app:vscode",
                "steps": [
                    {"action": "open_app", "target": "chrome"},
                    {"action": "open_app", "target": "vscode"},
                ],
                "input_source": "user_typed",
            },
        )
        self.assertEqual(approved_res.status_code, 200)
        rtn = approved_res.json()
        rtn_id = rtn["id"]
        self.assertEqual(rtn["status"], "approved")

        # Approved pattern no longer appears as unapproved suggestion
        list_after = self.client.get("/api/actions/routines").json()
        self.assertFalse(any(s["pattern_key"] == rtn["pattern_key"] for s in list_after["suggestions"]))
        self.assertTrue(any(r["id"] == rtn_id for r in list_after["routines"]))

        # Unapproved run rejected (403)
        denied = self.client.post(
            f"/api/actions/routines/{rtn_id}/run",
            json={"approved": False, "input_source": "user_typed"},
        )
        self.assertEqual(denied.status_code, 403)

        # Mock Level 2 step launcher so no real Chrome/VS Code spawns during test
        with patch(
            "app.services.routines._execute_validated_steps",
            return_value=(True, ["Chrome", "VS Code"], [{"action": "open_app", "target": "chrome", "result": "success"}]),
        ) as exec_mock:
            ran = self.client.post(
                f"/api/actions/routines/{rtn_id}/run",
                json={"approved": True, "input_source": "user_typed"},
            )
            self.assertEqual(ran.status_code, 200)
            body = ran.json()
            self.assertTrue(body["executed"])
            self.assertIn("Evening Dev Routine", body["reply"])
            exec_mock.assert_called_once()

            # Verify routine_run logged to activity_timeline
            tl = list_timeline_events(limit=10)
            self.assertTrue(
                any(ev.get("action") == "routine_run" and ev.get("target") == "Evening Dev Routine" for ev in tl)
            )


if __name__ == "__main__":
    unittest.main()
