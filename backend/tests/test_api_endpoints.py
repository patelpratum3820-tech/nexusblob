"""
End-to-End API Integration Tests for NEXUS FastAPI Backend.
Uses FastAPI TestClient to verify all REST endpoints in isolation.
"""
import unittest
import sys
import os
from unittest.mock import patch

sys.path.insert(0, os.path.abspath(os.path.join(os.path.dirname(__file__), "..")))

from tests.isolation import IsolatedNexusDB, create_test_client
from app.main import app
from app.db.database import init_db
import app.api.ai_provider as api_ai_provider


class TestAPIEndpoints(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls._db_isolation = IsolatedNexusDB().enter()
        init_db()
        cls.client = create_test_client(app)

    @classmethod
    def tearDownClass(cls):
        cls._db_isolation.exit()

    def test_root_and_health(self):
        res = self.client.get("/")
        self.assertEqual(res.status_code, 200)
        self.assertEqual(res.json()["name"], "NEXUS Core")

        health = self.client.get("/api/system/health")
        self.assertEqual(health.status_code, 200)
        self.assertEqual(health.json()["status"], "healthy")

    def test_resources_endpoints(self):
        metrics = self.client.get("/api/resources/metrics")
        self.assertEqual(metrics.status_code, 200)
        data = metrics.json()
        self.assertIn("cpu_percent", data)
        self.assertIn("ram_available_gb", data)
        self.assertIn("status", data)

        limits = self.client.get("/api/resources/limits")
        self.assertEqual(limits.status_code, 200)

        # Update limits
        update = self.client.post("/api/resources/limits", json={"max_cpu_percent": 80.0})
        self.assertEqual(update.status_code, 200)
        self.assertEqual(update.json()["limits"]["max_cpu_percent"], 80.0)

    def test_discovery_flow(self):
        # 1. Start session
        start = self.client.post(
            "/api/discovery/start",
            json={"title": "Store App", "initial_prompt": "I want to build an e-commerce store"}
        )
        self.assertEqual(start.status_code, 200)
        session = start.json()
        session_id = session["session_id"]
        q = session["current_question"]
        self.assertIsNotNone(q)

        # 2. Answer question
        ans = self.client.post(
            "/api/discovery/answer",
            json={
                "session_id": session_id,
                "question_id": q["id"],
                "question_text": q["text"],
                "answer_type": q["type"],
                "answer_value": ["Web (Desktop & Mobile Browser)"],
                "is_confirmed": True
            }
        )
        self.assertEqual(ans.status_code, 200)

        # 3. Check partial spec
        spec = self.client.get(f"/api/discovery/spec/{session_id}")
        self.assertEqual(spec.status_code, 200)
        self.assertEqual(spec.json()["title"], "Store App")

    def test_memory_crud(self):
        # Add memory
        add_res = self.client.post(
            "/api/memory/add",
            json={
                "category": "technical_doc",
                "key": "framework_choice",
                "content": "React 19 with Tailwind CSS",
                "source": "architect"
            }
        )
        self.assertEqual(add_res.status_code, 200)
        mem_id = add_res.json()["id"]

        # List memories
        list_res = self.client.get("/api/memory/list?category=technical_doc")
        self.assertEqual(list_res.status_code, 200)
        items = list_res.json()
        self.assertTrue(any(i["id"] == mem_id for i in items))

        # Delete memory
        del_res = self.client.delete(f"/api/memory/{mem_id}")
        self.assertEqual(del_res.status_code, 200)

    def test_projects_crud_and_approval(self):
        # Create project
        create = self.client.post(
            "/api/projects/create",
            json={"name": "Alpha Project", "description": "Phase 1 test project"}
        )
        self.assertEqual(create.status_code, 200)
        proj_id = create.json()["id"]

        # Approve project
        approve = self.client.post(f"/api/projects/{proj_id}/approve")
        self.assertEqual(approve.status_code, 200)
        self.assertEqual(approve.json()["new_state"], "active")

    def test_project_advisor_plan_compare_and_followup(self):
        res = self.client.post(
            "/api/projects/advise",
            json={
                "idea": "Build a multi-vendor e-commerce store",
                "answers": {"q_team_timeline": "Solo dev · Launch MVP in 2 weeks"},
                "follow_up_question": "Which option is better for zero budget?",
                "use_ai": False,
            },
        )
        self.assertEqual(res.status_code, 200)
        body = res.json()
        self.assertEqual(len(body["options"]), 3)
        self.assertGreaterEqual(len(body["clarifying_questions"]), 3)
        self.assertIn("winner_name", body["recommendation"])
        self.assertIn("why_better", body["recommendation"])
        self.assertGreaterEqual(len(body["step_by_step_plan"]), 3)
        self.assertTrue(body["follow_up_answer"])

    def test_ai_provider_simulation(self):
        # Hardware inspect
        hw = self.client.get("/api/ai/hardware")
        self.assertEqual(hw.status_code, 200)
        self.assertFalse(hw.json()["has_nvidia_gpu"])

        # Models catalog
        models = self.client.get("/api/ai/models")
        self.assertEqual(models.status_code, 200)
        self.assertGreater(len(models.json()), 0)

        # Chat (deterministic admission check so test never flakes on host CPU spikes)
        with patch.object(api_ai_provider.resource_mgr, "check_inference_admission", return_value=(True, None)):
            chat = self.client.post(
                "/api/ai/chat",
                json={"messages": [{"role": "user", "content": "What is NEXUS?"}]}
            )
        self.assertEqual(chat.status_code, 200)
        self.assertIn("NEXUS", chat.json()["reply"])

        sanitized = api_ai_provider._sanitize_chat_history_for_llm([
            {"role": "user", "content": "hi"},
            {"role": "assistant", "content": "[Notice: CPU utilization too high (100.0% > limit 75.0%).]"},
            {"role": "assistant", "content": "[Inference error: HTTP 500]"},
            {"role": "assistant", "content": "[Stopped]"},
            {"role": "user", "content": "hello now"},
        ])
        self.assertEqual(
            sanitized,
            [{"role": "user", "content": "hi"}, {"role": "user", "content": "hello now"}],
        )


if __name__ == "__main__":
    unittest.main()
