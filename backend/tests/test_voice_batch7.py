"""
Batch 7 Tests: Voice OFF Default, Licensed Multi-Voice Profiles, No Cloning,
Piper Archived Note, Kokoro/faster-whisper Evaluation, & Combined 16GB Benchmark.
"""
import os
import sys
import unittest
from unittest.mock import AsyncMock, patch

sys.path.insert(0, os.path.abspath(os.path.join(os.path.dirname(__file__), "..")))

from app.main import app
from app.services.voice import VoiceService
from app.services.voice.profiles import VOICE_PROFILE_CATALOG, validate_voice_profile
from tests.isolation import IsolatedNexusDB, create_test_client


class TestVoiceBatch7(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls._db_isolation = IsolatedNexusDB().enter()
        VoiceService._instance = None
        cls.client = create_test_client(app)
        cls.unauth_client = create_test_client(app, authenticated=False)

    @classmethod
    def tearDownClass(cls):
        VoiceService.get_instance().shutdown()
        VoiceService._instance = None
        cls._db_isolation.exit()

    def test_01_voice_is_off_by_default_and_gates_transcribe_and_speak(self):
        VoiceService._instance = None
        status = self.client.get("/api/voice/status")
        self.assertEqual(status.status_code, 200)
        body = status.json()
        self.assertFalse(body["voice_enabled"])
        self.assertFalse(body["settings"]["voice_enabled"])
        self.assertFalse(body["settings"]["tts_enabled"])
        self.assertFalse(body["passive_listening"])
        self.assertFalse(body["voice_cloning_enabled"])

        # Transcribe rejected (403) while Voice is OFF
        t_res = self.client.post(
            "/api/voice/transcribe",
            files={"file": ("clip.wav", b"RIFF0000WAVEfmt ", "audio/wav")},
            data={"input_source": "voice_user"},
        )
        self.assertEqual(t_res.status_code, 403)

        # Speak returns voice_disabled while Voice is OFF
        s_res = self.client.post(
            "/api/voice/speak",
            json={"text": "Should not speak while OFF", "source": "voice", "force": True},
        )
        self.assertEqual(s_res.status_code, 200)
        self.assertFalse(s_res.json()["started"])
        self.assertEqual(s_res.json()["reason"], "voice_disabled")

    def test_02_profiles_check_licenses_and_reject_cloning(self):
        self.assertEqual(self.unauth_client.get("/api/voice/profiles").status_code, 401)
        res = self.client.get("/api/voice/profiles")
        self.assertEqual(res.status_code, 200)
        data = res.json()
        self.assertFalse(data["cloning_allowed"])
        self.assertEqual(data["evaluation"]["piper"]["status"], "archived")
        self.assertEqual(data["evaluation"]["kokoro-onnx"]["license"], "Apache-2.0")

        styles = {p["style"]: p for p in data["profiles"]}
        for expected_style in ("female", "male", "child_style", "anime_style"):
            self.assertIn(expected_style, styles)
            self.assertFalse(styles[expected_style]["cloning_allowed"])
            self.assertTrue(styles[expected_style]["license"])

        # Unknown / cloned character voice rejected (400)
        bad_prof = self.client.post(
            "/api/voice/settings",
            json={"voice_profile": "clone_celebrity_voice"},
        )
        self.assertEqual(bad_prof.status_code, 400)

        # Enabling user voice cloning rejected (400)
        bad_clone = self.client.post(
            "/api/voice/settings",
            json={"voice_cloning_enabled": True},
        )
        self.assertEqual(bad_clone.status_code, 400)

        # Valid open-licensed preset saves cleanly
        ok_prof = self.client.post(
            "/api/voice/settings",
            json={"voice_profile": "anime_kira"},
        )
        self.assertEqual(ok_prof.status_code, 200)
        self.assertEqual(ok_prof.json()["settings"]["voice_profile"], "anime_kira")
        self.assertIn("anime_kira", VOICE_PROFILE_CATALOG)
        self.assertEqual(validate_voice_profile("child_pip")["style"], "child_style")

        # Each profile resolves distinct SAPI5 gender/token, pitch shift, and speech cadence
        female = VoiceService._resolve_sapi5_profile_params(185, "female_nova")
        male = VoiceService._resolve_sapi5_profile_params(185, "male_atlas")
        child = VoiceService._resolve_sapi5_profile_params(185, "child_pip")
        anime = VoiceService._resolve_sapi5_profile_params(185, "anime_kira")

        self.assertEqual(male["sapi_gender"], "Male")
        self.assertEqual(female["sapi_gender"], "Female")
        self.assertNotEqual(male["sapi_voice_tokens"], female["sapi_voice_tokens"])
        self.assertLess(male["pitch_shift"], female["pitch_shift"])
        self.assertGreater(child["pitch_shift"], anime["pitch_shift"])
        self.assertGreater(anime["effective_wpm"], child["effective_wpm"])
        self.assertGreater(child["effective_wpm"], female["effective_wpm"])
        self.assertGreater(female["effective_wpm"], male["effective_wpm"])

    def test_03_combined_voice_pipeline_benchmark_requires_auth_and_runs_cleanly(self):
        self.assertEqual(self.unauth_client.post("/api/voice/benchmark").status_code, 401)

        fake_chat = {
            "reply": "Ready.",
            "usage": {"tokens_per_second": 24.5},
            "is_mock": True,
        }
        with patch("app.api.voice.active_ai_provider.generate_response", new=AsyncMock(return_value=fake_chat)):
            res = self.client.post("/api/voice/benchmark")
            self.assertEqual(res.status_code, 200)
            b = res.json()
            self.assertIn("stt", b)
            self.assertIn("tts", b)
            self.assertIn("chat", b)
            self.assertEqual(b["chat"]["model"], "gemma3:1b")
            self.assertEqual(b["chat"]["status"], "ok")
            self.assertEqual(b["chat"]["tokens_per_second"], 24.5)
            self.assertIn("archived", b["tts"]["piper_note"].lower())


if __name__ == "__main__":
    unittest.main()
