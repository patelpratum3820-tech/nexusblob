"""
Batch 9 Tests: Declarative Versioned Skills Registry (/api/skills/*).
Verifies auth/input guards, versioned manifest schema, rejection of arbitrary code
plugins (script/entrypoint/exec), permission matching, enable/disable/uninstall,
mocked Level 2 skill execution, and activity_timeline logging.
"""
import os
import sys
import unittest
from unittest.mock import patch

sys.path.insert(0, os.path.abspath(os.path.join(os.path.dirname(__file__), "..")))

from app.main import app
from app.services.timeline import list_timeline_events
from tests.isolation import IsolatedNexusDB, create_test_client


def _sample_manifest():
    return {
        "schema_version": 1,
        "name": "calc-shortcut",
        "display_name": "Calculator Pack",
        "version": "1.0.0",
        "description": "Opens Calculator safely via Level 2 allowlist.",
        "author": "local-user",
        "permissions": ["level2_open_app"],
        "actions": [
            {
                "id": "open_calc",
                "label": "Open Calculator",
                "action": "open_app",
                "target": "calculator",
            }
        ],
    }


class TestSkillsBatch9(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls._db_isolation = IsolatedNexusDB().enter()
        cls.client = create_test_client(app)
        cls.unauth_client = create_test_client(app, authenticated=False)

    @classmethod
    def tearDownClass(cls):
        cls._db_isolation.exit()

    def test_01_auth_and_approval_guards(self):
        self.assertEqual(self.unauth_client.get("/api/skills").status_code, 401)
        self.assertEqual(
            self.unauth_client.post("/api/skills/install", json={"manifest": _sample_manifest()}).status_code,
            401,
        )
        self.assertEqual(
            self.client.post(
                "/api/skills/install",
                json={"manifest": _sample_manifest(), "approved": True, "input_source": "web_page"},
            ).status_code,
            400,
        )
        self.assertEqual(
            self.client.post(
                "/api/skills/install",
                json={"manifest": _sample_manifest(), "approved": False, "input_source": "user_typed"},
            ).status_code,
            403,
        )

    def test_02_arbitrary_code_plugins_bad_schema_and_unallowlisted_actions_rejected(self):
        # 1. Arbitrary code / script payload rejected cleanly
        code_manifest = _sample_manifest()
        code_manifest["script"] = "import os; os.system('calc')"
        r_code = self.client.post(
            "/api/skills/install",
            json={"manifest": code_manifest, "approved": True, "input_source": "user_typed"},
        )
        self.assertEqual(r_code.status_code, 400)
        self.assertIn("sandbox", r_code.json()["detail"].lower())

        # 2. Unsupported schema version rejected
        bad_ver = _sample_manifest()
        bad_ver["schema_version"] = 99
        self.assertEqual(
            self.client.post(
                "/api/skills/install",
                json={"manifest": bad_ver, "approved": True, "input_source": "user_typed"},
            ).status_code,
            400,
        )

        # 3. Unallowlisted permission rejected
        bad_perm = _sample_manifest()
        bad_perm["permissions"] = ["arbitrary_shell"]
        self.assertEqual(
            self.client.post(
                "/api/skills/install",
                json={"manifest": bad_perm, "approved": True, "input_source": "user_typed"},
            ).status_code,
            400,
        )

        # 4. Undeclared permission for open_url rejected
        missing_perm = _sample_manifest()
        missing_perm["actions"] = [
            {"id": "web_go", "label": "Docs", "action": "open_url", "target": "https://docs.python.org/3/"}
        ]
        self.assertEqual(
            self.client.post(
                "/api/skills/install",
                json={"manifest": missing_perm, "approved": True, "input_source": "user_typed"},
            ).status_code,
            400,
        )

    def test_03_install_disable_enable_run_and_uninstall_lifecycle(self):
        listed = self.client.get("/api/skills").json()
        self.assertFalse(listed["arbitrary_code_plugins_allowed"])
        self.assertEqual(listed["schema_version"], 1)

        inst = self.client.post(
            "/api/skills/install",
            json={"manifest": _sample_manifest(), "approved": True, "input_source": "user_typed"},
        )
        self.assertEqual(inst.status_code, 200)
        skill = inst.json()
        skill_id = skill["id"]
        self.assertTrue(skill["enabled"])
        self.assertEqual(skill["trust_level"], "declarative_verified")

        # Disable blocks execution (403)
        dis = self.client.post(f"/api/skills/{skill_id}/toggle", json={"enabled": False})
        self.assertEqual(dis.status_code, 200)
        self.assertFalse(dis.json()["enabled"])

        blocked_run = self.client.post(
            f"/api/skills/{skill_id}/run",
            json={"action_id": "open_calc", "approved": True, "input_source": "user_typed"},
        )
        self.assertEqual(blocked_run.status_code, 403)

        # Re-enable and execute via mocked Level 2 executor (zero real process launch)
        en = self.client.post(f"/api/skills/{skill_id}/toggle", json={"enabled": True})
        self.assertEqual(en.status_code, 200)
        self.assertTrue(en.json()["enabled"])

        with patch(
            "app.services.skills._execute_validated_steps",
            return_value=(True, ["Calculator"], [{"action": "open_app", "target": "calculator", "result": "success"}]),
        ) as exec_mock:
            ran = self.client.post(
                f"/api/skills/{skill_id}/run",
                json={"action_id": "open_calc", "approved": True, "input_source": "user_typed"},
            )
            self.assertEqual(ran.status_code, 200)
            self.assertTrue(ran.json()["executed"])
            self.assertIn("Calculator", ran.json()["reply"])
            exec_mock.assert_called_once()

        # Uninstall cleanly
        un = self.client.delete(f"/api/skills/{skill_id}")
        self.assertEqual(un.status_code, 200)
        self.assertTrue(un.json()["uninstalled"])

        tl = list_timeline_events(limit=15)
        actions_seen = {ev.get("action") for ev in tl}
        self.assertTrue({"skill_install", "skill_run", "skill_uninstall"}.issubset(actions_seen))


if __name__ == "__main__":
    unittest.main()
