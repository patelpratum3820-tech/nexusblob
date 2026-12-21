"""
Batch 5 Tests: Source Cards, Retrieved-Text Grounding & Strict No-Match Fallback.
"""
import asyncio
import os
import sys
import unittest
from unittest.mock import AsyncMock, MagicMock, patch

sys.path.insert(0, os.path.abspath(os.path.join(os.path.dirname(__file__), "..")))

from app.main import app
from app.services.free_apis import NO_MATCH_REPLY as FREE_NO_MATCH, execute_free_tool_query
from app.services.research import NO_MATCH_REPLY
from tests.isolation import IsolatedNexusDB, create_test_client


class _FakeHttpResponse:
    def __init__(self, status_code: int = 200, text: str = "", json_data=None, headers=None):
        self.status_code = status_code
        self.content = text.encode("utf-8")
        self._json = json_data
        self.headers = headers or {"content-type": "text/html; charset=utf-8"}

    def json(self):
        return self._json if self._json is not None else {}


class TestSourceCardsBatch5(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls._db_isolation = IsolatedNexusDB().enter()
        cls.client = create_test_client(app)

    @classmethod
    def tearDownClass(cls):
        cls._db_isolation.exit()

    def test_01_matched_fetch_populates_source_card_excerpt(self):
        html = (
            "<html><head><title>FastAPI Security Docs</title></head>"
            "<body><p>Welcome to documentation.</p>"
            "<p>Bearer token authentication uses OAuth2PasswordBearer with strict header validation.</p>"
            "</body></html>"
        )
        mock_client = MagicMock()
        mock_client.get = AsyncMock(return_value=_FakeHttpResponse(status_code=200, text=html))
        mock_client.__aenter__ = AsyncMock(return_value=mock_client)
        mock_client.__aexit__ = AsyncMock(return_value=False)

        with patch("app.services.research.httpx.AsyncClient", return_value=mock_client), \
             patch("app.services.research.socket.getaddrinfo", return_value=[(2, 1, 6, "", ("93.184.216.34", 443))]):
            staged = self.client.post(
                "/api/research/request",
                json={
                    "topic": "OAuth2PasswordBearer bearer token",
                    "target_url": "https://example.org/fastapi-auth",
                    "mode": "tech_research",
                },
            ).json()

            done = self.client.post(
                f"/api/research/{staged['id']}/approve",
                json={"approved": True, "use_ai_summary": False},
            ).json()

        self.assertEqual(done["permission_status"], "completed")
        self.assertIn("OAuth2PasswordBearer", done["summary"])
        self.assertEqual(len(done["sources"]), 1)
        src = done["sources"][0]
        self.assertEqual(src["domain"], "example.org")
        self.assertEqual(src["title"], "FastAPI Security Docs")
        self.assertIn("OAuth2PasswordBearer", src["excerpt"])
        self.assertGreaterEqual(src["matched_passages"], 1)

    def test_02_unmatched_or_empty_page_returns_not_sure_without_invoking_llm(self):
        unrelated_html = (
            "<html><head><title>Cookie Banner</title></head>"
            "<body><p>Accept cookies and subscribe to our newsletter.</p></body></html>"
        )
        mock_client = MagicMock()
        mock_client.get = AsyncMock(return_value=_FakeHttpResponse(status_code=200, text=unrelated_html))
        mock_client.__aenter__ = AsyncMock(return_value=mock_client)
        mock_client.__aexit__ = AsyncMock(return_value=False)

        fake_provider = MagicMock()
        fake_provider.generate_response = AsyncMock(return_value={"reply": "Should not be called"})
        fake_factory = MagicMock()
        fake_factory.get_active_provider = AsyncMock(return_value=fake_provider)

        with patch("app.services.research.httpx.AsyncClient", return_value=mock_client), \
             patch("app.services.research.socket.getaddrinfo", return_value=[(2, 1, 6, "", ("93.184.216.34", 443))]), \
             patch("app.services.research.AIProviderFactory.get_instance", return_value=fake_factory):
            staged = self.client.post(
                "/api/research/request",
                json={
                    "topic": "quantum cryptography lattice keys",
                    "target_url": "https://example.org/unrelated",
                    "mode": "tech_research",
                },
            ).json()
            done = self.client.post(
                f"/api/research/{staged['id']}/approve",
                json={"approved": True, "use_ai_summary": True},
            ).json()

        self.assertEqual(done["summary"], NO_MATCH_REPLY)
        self.assertEqual(done["sources"][0]["matched_passages"], 0)
        fake_provider.generate_response.assert_not_called()

    def test_03_free_tools_return_source_cards_on_hit_and_not_sure_on_miss(self):
        hit_resp = _FakeHttpResponse(
            status_code=200,
            json_data={
                "title": "SQLite",
                "extract": "SQLite is an in-process SQL database engine.",
                "content_urls": {"desktop": {"page": "https://en.wikipedia.org/wiki/SQLite"}},
            },
        )
        miss_resp = _FakeHttpResponse(status_code=404, json_data={})

        mock_client = MagicMock()
        mock_client.__aenter__ = AsyncMock(return_value=mock_client)
        mock_client.__aexit__ = AsyncMock(return_value=False)

        with patch("app.services.free_apis.httpx.AsyncClient", return_value=mock_client):
            mock_client.get = AsyncMock(return_value=hit_resp)
            res_hit = asyncio.run(execute_free_tool_query("wikipedia", "SQLite"))
            self.assertIn("in-process SQL", res_hit["summary"])
            self.assertEqual(len(res_hit["sources"]), 1)
            self.assertEqual(res_hit["sources"][0]["domain"], "en.wikipedia.org")
            self.assertIn("SQL", res_hit["sources"][0]["excerpt"])

            mock_client.get = AsyncMock(return_value=miss_resp)
            res_miss = asyncio.run(execute_free_tool_query("wikipedia", "nonexistent_topic_xyz"))
            self.assertEqual(res_miss["summary"], FREE_NO_MATCH)
            self.assertEqual(res_miss["sources"], [])


if __name__ == "__main__":
    unittest.main()
