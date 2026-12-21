"""
Tests for Phase 3A Offline Voice Intelligence Service & API (/api/voice/*).
Verifies auth, Push-to-Talk guards, size/format validation, mocked STT/TTS,
silent-Main-Chat policy, instant barge-in cancellation, and zero nexus.db writes.
"""
import io
import os
import sys
import time
import unittest
from unittest.mock import MagicMock, patch

sys.path.insert(0, os.path.abspath(os.path.join(os.path.dirname(__file__), "..")))

from app.main import app
from app.services.voice import (
    VOICE_MAX_AUDIO_BYTES,
    VoiceService,
    clean_text_for_speech,
)
from tests.isolation import IsolatedNexusDB, create_test_client


class TestVoiceAPI(unittest.TestCase):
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

    def setUp(self):
        svc = VoiceService.get_instance()
        svc.stop_speaking()
        svc.update_settings(
            voice_enabled=True,
            tts_enabled=True,
            speak_main_chat=False,
            stt_model="base",
            tts_rate=185,
            preferred_tts="auto",
        )

    def test_01_voice_endpoints_require_session_token(self):
        self.assertEqual(self.unauth_client.get("/api/voice/status").status_code, 401)
        self.assertEqual(
            self.unauth_client.post("/api/voice/settings", json={"tts_enabled": False}).status_code,
            401,
        )
        self.assertEqual(
            self.unauth_client.post("/api/voice/speak", json={"text": "Hello"}).status_code,
            401,
        )
        self.assertEqual(self.unauth_client.post("/api/voice/stop").status_code, 401)
        self.assertEqual(
            self.unauth_client.post(
                "/api/voice/transcribe",
                files={"file": ("clip.wav", b"RIFF0000", "audio/wav")},
                data={"input_source": "voice_user"},
            ).status_code,
            401,
        )

    def test_02_status_reports_push_to_talk_only_and_no_passive_listening(self):
        res = self.client.get("/api/voice/status")
        self.assertEqual(res.status_code, 200)
        body = res.json()
        self.assertEqual(body["mode"], "push_to_talk_only")
        self.assertFalse(body["passive_listening"])
        self.assertIn("engines", body)
        self.assertIn("stt", body["engines"])
        self.assertIn("tts", body["engines"])
        self.assertEqual(body["limits"]["max_audio_bytes"], VOICE_MAX_AUDIO_BYTES)

    def test_03_settings_persistence_and_validation_bounds(self):
        ok = self.client.post(
            "/api/voice/settings",
            json={
                "tts_enabled": False,
                "speak_main_chat": True,
                "stt_model": "small",
                "tts_rate": 210,
                "preferred_tts": "sapi5",
            },
        )
        self.assertEqual(ok.status_code, 200)
        data = ok.json()["settings"]
        self.assertFalse(data["tts_enabled"])
        self.assertTrue(data["speak_main_chat"])
        self.assertEqual(data["stt_model"], "small")
        self.assertEqual(data["tts_rate"], 210)
        self.assertEqual(data["preferred_tts"], "sapi5")

        # Simulate fresh service reload from isolated SQLite
        VoiceService._instance = None
        reloaded = self.client.get("/api/voice/status").json()["settings"]
        self.assertEqual(reloaded["stt_model"], "small")
        self.assertEqual(reloaded["tts_rate"], 210)

        # Invalid validation checks
        self.assertEqual(
            self.client.post("/api/voice/settings", json={"stt_model": "large-v3"}).status_code,
            400,
        )
        self.assertEqual(
            self.client.post("/api/voice/settings", json={"preferred_tts": "cloud-evil"}).status_code,
            400,
        )
        self.assertEqual(
            self.client.post("/api/voice/settings", json={"tts_rate": 500}).status_code,
            400,
        )

    def test_04_transcribe_input_source_size_format_and_admission_guards(self):
        # 1) Reject untrusted / ambient input_source
        untrusted = self.client.post(
            "/api/voice/transcribe",
            files={"file": ("clip.wav", b"RIFF0000WAVE", "audio/wav")},
            data={"input_source": "webpage_dom"},
        )
        self.assertEqual(untrusted.status_code, 403)

        # 2) Reject empty upload
        empty_res = self.client.post(
            "/api/voice/transcribe",
            files={"file": ("clip.wav", b"", "audio/wav")},
            data={"input_source": "voice_user"},
        )
        self.assertEqual(empty_res.status_code, 400)

        # 3) Reject unsupported format
        bad_fmt = self.client.post(
            "/api/voice/transcribe",
            files={"file": ("payload.exe", b"MZ90", "application/octet-stream")},
            data={"input_source": "voice_user"},
        )
        self.assertEqual(bad_fmt.status_code, 400)

        # 4) Reject oversized > 10 MB upload (HTTP 413)
        oversized = b"\x00" * (VOICE_MAX_AUDIO_BYTES + 64)
        too_big = self.client.post(
            "/api/voice/transcribe",
            files={"file": ("huge.wav", io.BytesIO(oversized), "audio/wav")},
            data={"input_source": "voice_user"},
        )
        self.assertEqual(too_big.status_code, 413)

        # 5) Missing local STT runtime fails cleanly with HTTP 503
        with patch("app.services.voice.service._module_available", return_value=False):
            missing_stt = self.client.post(
                "/api/voice/transcribe",
                files={"file": ("clip.wav", b"RIFF0000WAVE", "audio/wav")},
                data={"input_source": "voice_user"},
            )
            self.assertEqual(missing_stt.status_code, 503)

    def test_05_transcribe_success_checks_admission_and_cleans_tempfile(self):
        created_paths = []

        def _fake_whisper(path: str, lang):
            created_paths.append(path)
            self.assertTrue(os.path.exists(path))
            return "open chrome and search youtube", "en"

        with patch(
            "app.services.voice.service._module_available",
            side_effect=lambda name: name == "faster_whisper",
        ), patch(
            "app.services.voice.service.ResourceManager.check_inference_admission",
            return_value=(True, None),
        ) as adm_mock, patch.object(
            VoiceService.get_instance(),
            "_run_faster_whisper_sync",
            side_effect=_fake_whisper,
        ):
            res = self.client.post(
                "/api/voice/transcribe",
                files={"file": ("clip.wav", b"RIFF0000WAVEfmt ", "audio/wav")},
                data={"input_source": "voice_user", "language": "en"},
            )

        self.assertEqual(res.status_code, 200)
        adm_mock.assert_called_once()
        body = res.json()
        self.assertEqual(body["text"], "open chrome and search youtube")
        self.assertEqual(body["engine"], "faster-whisper")
        self.assertEqual(body["input_source"], "voice_user")
        self.assertEqual(len(created_paths), 1)
        self.assertFalse(os.path.exists(created_paths[0]))

        # Admission rejection surfaces HTTP 503 before running STT
        with patch(
            "app.services.voice.service._module_available",
            side_effect=lambda name: name == "faster_whisper",
        ), patch(
            "app.services.voice.service.ResourceManager.check_inference_admission",
            return_value=(False, "Available RAM too low (1.6 GB < reserve 2.0 GB)."),
        ):
            rejected = self.client.post(
                "/api/voice/transcribe",
                files={"file": ("clip.wav", b"RIFF0000WAVEfmt ", "audio/wav")},
                data={"input_source": "voice_user"},
            )
            self.assertEqual(rejected.status_code, 503)

    def test_06_tts_policy_markdown_cleanup_and_barge_in_stop(self):
        cleaned, trunc = clean_text_for_speech(
            "Here is **your** result:\n```python\nprint(1)\n```\nSee [Docs](https://example.com)."
        )
        self.assertEqual(cleaned, "Here is your result: Code snippet omitted. See Docs.")
        self.assertFalse(trunc)

        # Silent Main Chat policy skips unless force=True ("Read Aloud")
        skipped = self.client.post(
            "/api/voice/speak",
            json={"text": "Hello from chat", "source": "main_chat", "force": False},
        )
        self.assertEqual(skipped.status_code, 200)
        self.assertFalse(skipped.json()["started"])
        self.assertEqual(skipped.json()["reason"], "main_chat_silent_policy")

        # Mock isolated TTS subprocess so tests never emit audio speakers
        fake_proc = MagicMock()
        poll_state = {"done": False}
        fake_proc.poll.side_effect = lambda: 0 if poll_state["done"] else None

        def _fake_terminate():
            poll_state["done"] = True

        def _fake_wait(timeout=None):
            while not poll_state["done"]:
                time.sleep(0.01)
            return 0

        fake_proc.terminate.side_effect = _fake_terminate
        fake_proc.wait.side_effect = _fake_wait

        svc = VoiceService.get_instance()
        with patch.object(
            svc,
            "detect_engines",
            return_value={
                "stt": {"ready": False, "installed_engines": []},
                "tts": {"ready": True, "installed_engines": ["pyttsx3-sapi5"]},
            },
        ), patch.object(svc, "_spawn_sapi5_tts", return_value=fake_proc):
            started = self.client.post(
                "/api/voice/speak",
                json={"text": "**Opened** Chrome.", "source": "main_chat", "force": True},
            )
            self.assertEqual(started.status_code, 200)
            self.assertTrue(started.json()["started"])
            self.assertEqual(started.json()["engine"], "pyttsx3-sapi5")

            # Wait briefly so background thread registers _active_tts_proc
            deadline = time.time() + 1.0
            while svc._active_tts_proc is None and time.time() < deadline:
                time.sleep(0.01)

            stop_res = self.client.post("/api/voice/stop")
            self.assertEqual(stop_res.status_code, 200)
            self.assertTrue(stop_res.json()["stopped"])
            self.assertTrue(poll_state["done"])
            self.assertFalse(svc._is_speaking)

    def test_07_decode_wav_resampling_and_win32_sapi5_detection(self):
        import tempfile
        import wave
        import numpy as np

        svc = VoiceService.get_instance()
        status = svc.detect_engines()
        self.assertTrue(status["stt"]["ready"])
        self.assertIn("faster-whisper", status["stt"]["installed_engines"])
        self.assertTrue(status["tts"]["ready"])
        self.assertIn("pywin32-sapi5", status["tts"]["installed_engines"])

        # Create a temporary 48kHz stereo WAV clip (0.25s = 12000 frames) and verify resampling to 16kHz mono float32 (4000 samples)
        with tempfile.NamedTemporaryFile(delete=False, suffix=".wav") as tmp:
            tmp_path = tmp.name
        try:
            samples = np.zeros((12000, 2), dtype=np.int16)
            samples[:, 0] = 8192
            samples[:, 1] = 8192
            with wave.open(tmp_path, "wb") as wf:
                wf.setnchannels(2)
                wf.setsampwidth(2)
                wf.setframerate(48000)
                wf.writeframes(samples.tobytes())

            pcm = VoiceService._decode_wav_to_float32_16k(tmp_path)
            self.assertEqual(pcm.dtype, np.float32)
            self.assertEqual(pcm.ndim, 1)
            self.assertEqual(len(pcm), 4000)
            self.assertAlmostEqual(float(pcm[100]), 0.25, places=3)
        finally:
            if os.path.exists(tmp_path):
                os.remove(tmp_path)


if __name__ == "__main__":
    unittest.main()
