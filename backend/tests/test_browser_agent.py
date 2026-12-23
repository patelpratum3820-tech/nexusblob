"""
Unit tests for the loopback CDP Browser Automation Bridge.
"""
import os
import sys
import unittest

sys.path.insert(0, os.path.abspath(os.path.join(os.path.dirname(__file__), "..")))

from tests.isolation import IsolatedNexusDB, create_test_client
from app.main import app
from app.services.browser_agent import find_browser_executable, validate_https_url


class TestBrowserAgent(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls._db_isolation = IsolatedNexusDB().enter()
        cls.client = create_test_client(app)

    @classmethod
    def tearDownClass(cls):
        cls._db_isolation.exit()

    def test_validate_https_url_blocks_insecure_schemes(self):
        self.assertEqual(
            validate_https_url("https://open.spotify.com/search/starboy"),
            "https://open.spotify.com/search/starboy",
        )
        for bad in (
            "http://example.com",
            "file:///C:/Windows/System32",
            "javascript:alert(1)",
            "data:text/html,hi",
            "",
        ):
            with self.assertRaises(ValueError):
                validate_https_url(bad)

    def test_browser_status_endpoint_requires_token_and_returns_metadata(self):
        unauth = self.client.get("/api/browser/status", headers={"X-NEXUS-Token": ""})
        self.assertEqual(unauth.status_code, 401)

        ok = self.client.get("/api/browser/status")
        self.assertEqual(ok.status_code, 200)
        data = ok.json()
        self.assertIn("running", data)
        self.assertIn("browser_exe", data)
        self.assertIsNotNone(find_browser_executable())

    def test_navigate_endpoint_rejects_non_https(self):
        res = self.client.post("/api/browser/navigate", json={"url": "http://example.com"})
        self.assertEqual(res.status_code, 400)


if __name__ == "__main__":
    unittest.main()
