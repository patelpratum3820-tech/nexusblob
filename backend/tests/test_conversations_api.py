"""
Tests for persistent Conversations CRUD and SQLite FTS5 Search endpoints.
"""
import os
import sys
import unittest

sys.path.insert(0, os.path.abspath(os.path.join(os.path.dirname(__file__), "..")))

from app.main import app
from tests.isolation import IsolatedNexusDB, create_test_client


class TestConversationsAPI(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls._db_isolation = IsolatedNexusDB().enter()
        cls.client = create_test_client(app)

    @classmethod
    def tearDownClass(cls):
        cls._db_isolation.exit()

    def test_01_create_append_auto_title_and_fts5_search(self):
        # Create default conversation
        res = self.client.post("/api/conversations", json={"model_name": "gemma3:1b"})
        self.assertEqual(res.status_code, 200)
        conv = res.json()
        cid = conv["id"]
        self.assertEqual(conv["title"], "New Chat")

        # First user message auto-titles the conversation
        m1 = self.client.post(
            f"/api/conversations/{cid}/messages",
            json={
                "role": "user",
                "content": "Configure SQLite FTS5 indexing for local chat search",
                "model_name": "gemma3:1b",
            },
        )
        self.assertEqual(m1.status_code, 200)
        self.assertIn("SQLite FTS5", m1.json()["conversation_title"])

        # Assistant reply with metrics
        m2 = self.client.post(
            f"/api/conversations/{cid}/messages",
            json={
                "role": "assistant",
                "content": "Use unicode61 tokenization and triggers on messages_fts.",
                "model_name": "gemma3:1b",
                "provider": "embedded",
                "tokens_per_second": 21.4,
                "eval_count": 12,
            },
        )
        self.assertEqual(m2.status_code, 200)

        # Fetch full thread
        loaded = self.client.get(f"/api/conversations/{cid}")
        self.assertEqual(loaded.status_code, 200)
        body = loaded.json()
        self.assertEqual(len(body["messages"]), 2)
        self.assertEqual(body["messages"][1]["provider"], "embedded")

        # Prefix FTS5 search
        search = self.client.get("/api/conversations/search", params={"q": "unicode6"})
        self.assertEqual(search.status_code, 200)
        hits = search.json()
        self.assertEqual(len(hits), 1)
        self.assertEqual(hits[0]["conversation_id"], cid)
        self.assertEqual(hits[0]["match_source"], "fts5")

        # Malformed punctuation search does not raise SQLite syntax errors
        weird = self.client.get("/api/conversations/search", params={"q": 'OR "fts5"-test*'})
        self.assertEqual(weird.status_code, 200)

        # Rename & Delete cascades messages and removes FTS hits
        patch = self.client.patch(f"/api/conversations/{cid}", json={"title": "FTS5 Guide"})
        self.assertEqual(patch.status_code, 200)
        self.assertEqual(patch.json()["title"], "FTS5 Guide")

        delete = self.client.delete(f"/api/conversations/{cid}")
        self.assertEqual(delete.status_code, 200)

        after_del = self.client.get("/api/conversations/search", params={"q": "unicode61"})
        self.assertEqual(after_del.status_code, 200)
        self.assertEqual(after_del.json(), [])

    def test_02_edit_user_message_branches_and_marks_subsequent_outdated(self):
        c = self.client.post("/api/conversations", json={"model_name": "gemma3:1b"}).json()
        cid = c["id"]

        u1 = self.client.post(f"/api/conversations/{cid}/messages", json={"role": "user", "content": "Original Q1"}).json()
        a1 = self.client.post(f"/api/conversations/{cid}/messages", json={"role": "assistant", "content": "Old A1"}).json()
        u2 = self.client.post(f"/api/conversations/{cid}/messages", json={"role": "user", "content": "Original Q2"}).json()
        a2 = self.client.post(f"/api/conversations/{cid}/messages", json={"role": "assistant", "content": "Old A2"}).json()

        # Edit earlier prompt u1 -> must fork a clean revision branch & mark [u1..a2] on main as outdated
        edit_res = self.client.post(
            f"/api/conversations/{cid}/messages/{u1['id']}/edit",
            json={"content": "Revised Q1"},
        )
        self.assertEqual(edit_res.status_code, 200)
        payload = edit_res.json()
        new_branch = payload["new_branch_id"]
        self.assertTrue(new_branch.startswith("br_"))
        self.assertEqual(payload["superseded_count"], 4)

        active_conv = payload["conversation"]
        self.assertEqual(active_conv["active_branch_id"], new_branch)
        self.assertEqual(len(active_conv["branches"]), 2)
        # New branch contains ONLY the edited prompt with zero stale downstream responses
        self.assertEqual(len(active_conv["messages"]), 1)
        self.assertEqual(active_conv["messages"][0]["content"], "Revised Q1")
        self.assertEqual(active_conv["messages"][0]["edited_from_message_id"], u1["id"])
        self.assertEqual(active_conv["messages"][0]["revision_number"], 2)

        # Original 'main' branch preserves history while marking dependent messages outdated
        main_view = self.client.get(f"/api/conversations/{cid}", params={"branch_id": "main"}).json()
        self.assertEqual([m["id"] for m in main_view["messages"]], [u1["id"], a1["id"], u2["id"], a2["id"]])
        self.assertTrue(all(m["status"] == "outdated" for m in main_view["messages"]))
        self.assertTrue(all(m["superseded_by_branch_id"] == new_branch for m in main_view["messages"]))
        self.assertEqual(main_view["outdated_count"], 4)

        # Editing assistant message directly must fail 400
        bad_edit = self.client.post(
            f"/api/conversations/{cid}/messages/{a1['id']}/edit",
            json={"content": "Trying to edit AI"},
        )
        self.assertEqual(bad_edit.status_code, 400)

        # Switching active branch back & forth persists cleanly
        sw = self.client.post(f"/api/conversations/{cid}/branches/main/select")
        self.assertEqual(sw.status_code, 200)
        self.assertEqual(sw.json()["active_branch_id"], "main")
        self.client.post(f"/api/conversations/{cid}/branches/{new_branch}/select")

    def test_03_regenerate_tail_and_mid_thread_and_delete_message_integrity(self):
        c = self.client.post("/api/conversations", json={"model_name": "gemma3:1b"}).json()
        cid = c["id"]

        u1 = self.client.post(f"/api/conversations/{cid}/messages", json={"role": "user", "content": "First Q"}).json()
        a1 = self.client.post(f"/api/conversations/{cid}/messages", json={"role": "assistant", "content": "First A"}).json()
        u2 = self.client.post(f"/api/conversations/{cid}/messages", json={"role": "user", "content": "Second Q"}).json()
        a2 = self.client.post(f"/api/conversations/{cid}/messages", json={"role": "assistant", "content": "Second A tail"}).json()

        # Regenerating tail assistant reply supersedes a2 cleanly in-branch
        regen_tail = self.client.post(f"/api/conversations/{cid}/messages/{a2['id']}/regenerate")
        self.assertEqual(regen_tail.status_code, 200)
        msgs_after_tail = regen_tail.json()["conversation"]["messages"]
        self.assertEqual([m["content"] for m in msgs_after_tail], ["First Q", "First A", "Second Q"])

        # Appending fresh reply & then regenerating earlier a1 forks Revision 2 cleanly ending at u1
        self.client.post(f"/api/conversations/{cid}/messages", json={"role": "assistant", "content": "Second A fresh"})
        regen_mid = self.client.post(f"/api/conversations/{cid}/messages/{a1['id']}/regenerate")
        self.assertEqual(regen_mid.status_code, 200)
        mid_conv = regen_mid.json()["conversation"]
        self.assertTrue(mid_conv["active_branch_id"].startswith("br_"))
        self.assertEqual([m["content"] for m in mid_conv["messages"]], ["First Q"])

        # Soft-deleting a message hides it from thread & active FTS5 search without breaking integrity
        del_target = self.client.post(f"/api/conversations/{cid}/messages", json={"role": "assistant", "content": "UniqueNeedleSoftDeleteToken"}).json()
        self.assertEqual(len(self.client.get("/api/conversations/search", params={"q": "UniqueNeedleSoftDeleteToken"}).json()), 1)
        del_res = self.client.delete(f"/api/conversations/{cid}/messages/{del_target['id']}")
        self.assertEqual(del_res.status_code, 200)
        self.assertEqual(len(del_res.json()["conversation"]["messages"]), 1)
        self.assertEqual(len(self.client.get("/api/conversations/search", params={"q": "UniqueNeedleSoftDeleteToken"}).json()), 0)


if __name__ == "__main__":
    unittest.main()
