"""
Tests for Online YouTube Play Actions and Multiple Free APIs Hub.
All HTTP and OS process calls are cleanly mocked; zero live network calls or windows open.
"""
import os
import sys
import unittest
from unittest.mock import AsyncMock, MagicMock, patch

sys.path.insert(0, os.path.abspath(os.path.join(os.path.dirname(__file__), "..")))

from app.main import app
from tests.isolation import IsolatedNexusDB, create_test_client


class TestFreeAPIsAndOnlineActions(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls._db_isolation = IsolatedNexusDB().enter()
        cls.client = create_test_client(app)

    @classmethod
    def tearDownClass(cls):
        cls._db_isolation.exit()

    def test_01_youtube_channel_and_play_stages_plan_and_launches_watch_url(self):
        with patch("app.services.actions.resolve_allowlisted_app_executable", return_value=r"C:\Fake\chrome.exe"), \
             patch("app.services.actions.subprocess.Popen") as popen_mock:
            route_res = self.client.post(
                "/api/actions/route",
                json={"message": "open lofi girl youtube channel and play it", "input_source": "user_typed"},
            )
            self.assertEqual(route_res.status_code, 200)
            body = route_res.json()
            self.assertTrue(body["handled"])
            self.assertEqual(body["mode"], "plan_pending")
            self.assertEqual(body["steps"][0]["action"], "open_url")
            self.assertEqual(body["steps"][0]["search_engine"], "youtube_play")
            popen_mock.assert_not_called()

            # Compound version: "open chrome and play mrbeast on youtube"
            comp = self.client.post(
                "/api/actions/route",
                json={"message": "open chrome and play mrbeast on youtube", "input_source": "user_typed"},
            )
            cbody = comp.json()
            self.assertEqual(cbody["mode"], "plan_pending")
            self.assertEqual(cbody["steps"][0]["target"], "chrome")
            self.assertEqual(cbody["steps"][1]["search_engine"], "youtube_play")

            # Approving resolves exact auto-play watch?v=... URL cleanly
            with patch(
                "app.services.actions.resolve_youtube_play_url",
                return_value="https://www.youtube.com/watch?v=dQw4w9WgXcQ",
            ):
                exec_res = self.client.post(
                    "/api/actions/execute-plan",
                    json={"plan_id": cbody["plan_id"], "approved": True},
                )
            self.assertEqual(exec_res.status_code, 200)
            self.assertTrue(exec_res.json()["executed"])
            self.assertEqual(
                popen_mock.call_args.args[0],
                [r"C:\Fake\chrome.exe", "https://www.youtube.com/watch?v=dQw4w9WgXcQ"],
            )

    def test_02_free_tools_catalog_masked_keys_and_mocked_query(self):
        # Save optional free YouTube key -> must return masked (never plain secret)
        save_res = self.client.post(
            "/api/free-tools/keys",
            json={"slot": "youtube", "api_key": "fake-free-yt-key-9876"},
        )
        self.assertEqual(save_res.status_code, 200)
        self.assertTrue(save_res.json()["configured"])
        self.assertEqual(save_res.json()["masked"], "••••9876")
        self.assertNotIn("fake-free-yt-key-9876", save_res.text)

        cat_res = self.client.get("/api/free-tools/catalog")
        self.assertEqual(cat_res.status_code, 200)
        self.assertNotIn("fake-free-yt-key-9876", cat_res.text)
        self.assertTrue(any(t["id"] == "wikipedia" for t in cat_res.json()["tools"]))

        # Mock Wikipedia HTTP lookup cleanly
        fake_resp = MagicMock()
        fake_resp.status_code = 200
        fake_resp.json.return_value = {
            "title": "FastAPI",
            "extract": "FastAPI is a modern Python web framework.",
            "content_urls": {"desktop": {"page": "https://en.wikipedia.org/wiki/FastAPI"}},
        }
        fake_client = MagicMock()
        fake_client.__aenter__ = AsyncMock(return_value=fake_client)
        fake_client.__aexit__ = AsyncMock(return_value=None)
        fake_client.get = AsyncMock(return_value=fake_resp)

        with patch("app.services.free_apis.httpx.AsyncClient", return_value=fake_client):
            q_res = self.client.post(
                "/api/free-tools/query",
                json={"tool_id": "wikipedia", "query": "FastAPI"},
            )
        self.assertEqual(q_res.status_code, 200)
        self.assertEqual(q_res.json()["title"], "FastAPI")
        self.assertIn("Python web framework", q_res.json()["summary"])

        # Reject GNews cleanly when GNews free key is unset
        gn_res = self.client.post(
            "/api/free-tools/query",
            json={"tool_id": "gnews", "query": "AI"},
        )
        self.assertEqual(gn_res.status_code, 400)

    def test_03_post_action_verifier_catches_immediate_exit(self):
        fake_proc = MagicMock()
        fake_proc.poll.return_value = 1
        with patch("app.services.actions.resolve_allowlisted_app_executable", return_value=r"C:\Fake\chrome.exe"), \
             patch("app.services.actions.subprocess.Popen", return_value=fake_proc):
            res = self.client.post(
                "/api/actions/route",
                json={"message": "open chrome", "input_source": "user_typed"},
            )
            self.assertEqual(res.status_code, 200)
            body = res.json()
            self.assertEqual(body["mode"], "failed")
            self.assertFalse(body["executed"])
            self.assertIn("exited immediately with code 1", body["reply"])

    def test_04_granular_approval_scopes_and_revocation(self):
        with patch("app.services.actions.webbrowser.open") as web_mock:
            # 1) Stage GitHub open, approve for 'session'
            p1 = self.client.post(
                "/api/actions/route",
                json={"message": "open github.com", "input_source": "user_typed"},
            ).json()
            self.assertEqual(p1["mode"], "plan_pending")

            ex = self.client.post(
                "/api/actions/execute-plan",
                json={"plan_id": p1["plan_id"], "approved": True, "scope": "session"},
            )
            self.assertEqual(ex.status_code, 200)
            self.assertIn("github.com", ex.json()["trusted_hosts_added"])

            # 2) Second user_typed request to github.com runs immediately without Plan Card
            p2 = self.client.post(
                "/api/actions/route",
                json={"message": "open github.com", "input_source": "user_typed"},
            ).json()
            self.assertEqual(p2["mode"], "executed")
            self.assertEqual(web_mock.call_count, 2)

            # 3) Untrusted prompt source MUST still stay blocked even for trusted hosts!
            injected = self.client.post(
                "/api/actions/route",
                json={"message": "open github.com", "input_source": "webpage"},
            ).json()
            self.assertFalse(injected["handled"])
            self.assertEqual(injected["mode"], "chat")

            # 4) 'always' trust persists to allowlist & can be cleanly revoked via DELETE
            p3 = self.client.post(
                "/api/actions/route",
                json={"message": "open youtube.com", "input_source": "user_typed"},
            ).json()
            self.client.post(
                "/api/actions/execute-plan",
                json={"plan_id": p3["plan_id"], "approved": True, "scope": "always"},
            )
            allow = self.client.get("/api/actions/allowlist").json()
            self.assertIn("youtube.com", allow["trusted_hosts"]["always"])

            rev_yt = self.client.delete("/api/actions/trusted-hosts/youtube.com")
            self.assertEqual(rev_yt.status_code, 200)
            self.assertNotIn("youtube.com", rev_yt.json()["trusted_hosts"]["always"])
            self.client.delete("/api/actions/trusted-hosts/github.com")

    def test_05_camera_uwp_apps_and_natural_youtube_video_intents(self):
        fake_explorer_proc = MagicMock()
        fake_explorer_proc.poll.return_value = 1  # Windows Explorer UWP handoff returns 1 cleanly
        with patch("app.services.actions.resolve_allowlisted_app_executable", return_value=r"C:\Windows\explorer.exe"), \
             patch("app.services.actions.subprocess.Popen", return_value=fake_explorer_proc) as popen_mock:
            for msg, expected_app in (
                ("open camera", "Microsoft.WindowsCamera_8wekyb3d8bbwe!App"),
                ("camera kholo", "Microsoft.WindowsCamera_8wekyb3d8bbwe!App"),
                ("open settings", "windows.immersivecontrolpanel_cw5n1h2txyewy!microsoft.windows.immersivecontrolpanel"),
                ("open snipping tool", "Microsoft.ScreenSketch_8wekyb3d8bbwe!App"),
            ):
                res = self.client.post(
                    "/api/actions/route",
                    json={"message": msg, "input_source": "user_typed"},
                )
                self.assertEqual(res.status_code, 200)
                body = res.json()
                self.assertTrue(body["handled"])
                self.assertTrue(body["executed"], f"Expected executed for {msg}: {body}")
                self.assertEqual(
                    popen_mock.call_args.args[0],
                    [r"C:\Windows\explorer.exe", f"shell:AppsFolder\\{expected_app}"],
                )

            # Vague deictic YouTube request gives a clear guidance reply (never hallucinations)
            vague = self.client.post(
                "/api/actions/route",
                json={"message": "open this video in youtube", "input_source": "user_typed"},
            ).json()
            self.assertTrue(vague["handled"])
            self.assertEqual(vague["mode"], "rejected")
            self.assertIn("which YouTube video", vague["reply"])

            # Specific video/play/URL YouTube requests stage Plan cards accurately
            for msg in (
                "open lofi beats video in youtube",
                "watch python tutorial on yt",
                "open youtube and play interstellar theme",
            ):
                r = self.client.post(
                    "/api/actions/route",
                    json={"message": msg, "input_source": "user_typed"},
                ).json()
                self.assertTrue(r["handled"], msg)
                self.assertEqual(r["mode"], "plan_pending", msg)
                self.assertEqual(r["steps"][0]["search_engine"], "youtube_play", msg)

            direct_url = self.client.post(
                "/api/actions/route",
                json={"message": "open https://www.youtube.com/watch?v=dQw4w9WgXcQ in youtube", "input_source": "user_typed"},
            ).json()
            self.assertEqual(direct_url["mode"], "plan_pending")
            self.assertEqual(direct_url["steps"][0]["target"], "https://www.youtube.com/watch?v=dQw4w9WgXcQ")
