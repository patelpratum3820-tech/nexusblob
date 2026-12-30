"""
NEXUS Offline Voice Service (Phase 3A).

Design guarantees:
- Zero passive background listening: STT runs only on explicit user Push-to-Talk uploads.
- Zero startup preloading: no STT or TTS weights are loaded during app initialization.
- Instant barge-in cancellation: active speech playback is preemptible via stop_speaking().
- Resource-aware: heavy local STT checks ResourceManager admission before running.
"""
from __future__ import annotations

import importlib.util
import os
import re
import subprocess
import sys
import tempfile
import threading
import time
import wave
from typing import Any, Dict, List, Optional, Tuple

from app.db.database import get_setting, set_setting
from app.services.resource_mgr import ResourceManager
from app.services.voice.profiles import (
    VOICE_ENGINE_EVALUATION,
    VOICE_PROFILE_CATALOG,
    list_voice_profiles,
    validate_voice_profile,
)

VOICE_MAX_AUDIO_BYTES = 10 * 1024 * 1024  # 10 MB explicit Push-to-Talk cap
VOICE_MAX_TEXT_CHARS = 1500
ALLOWED_STT_MODELS = ("tiny", "base", "base.en", "small")
ALLOWED_TTS_ENGINES = ("auto", "piper", "edge_tts", "kokoro", "sapi5")
ALLOWED_AUDIO_EXTENSIONS = {".wav", ".webm", ".ogg", ".mp3", ".m4a", ".flac"}


class VoiceValidationError(ValueError):
    """Raised when voice settings or payloads fail validation."""


class VoiceEngineUnavailableError(RuntimeError):
    """Raised when no compatible local STT or TTS engine is available."""


class VoiceAdmissionError(RuntimeError):
    """Raised when system CPU/RAM headroom prevents starting local voice inference."""


class VoiceDisabledError(PermissionError):
    """Raised when Voice features are called while Voice mode is turned OFF."""


def clean_text_for_speech(text: str, max_chars: int = VOICE_MAX_TEXT_CHARS) -> Tuple[str, bool]:
    """
    Strip code blocks, URLs, and markdown noise so assistant replies sound natural when spoken.
    Returns (cleaned_text, was_truncated).
    """
    if not text:
        return "", False

    cleaned = re.sub(r"```[\s\S]*?```", " Code snippet omitted. ", text)
    cleaned = re.sub(r"`([^`]+)`", r"\1", cleaned)
    cleaned = re.sub(r"\[([^\]]+)\]\((https?://[^)]+)\)", r"\1", cleaned)
    cleaned = re.sub(r"https?://\S+", " link ", cleaned)
    cleaned = re.sub(r"[#*_>~]+", " ", cleaned)
    cleaned = re.sub(r"\s+", " ", cleaned).strip()

    if len(cleaned) > max_chars:
        return cleaned[: max_chars - 3].rstrip() + "...", True
    return cleaned, False


def _module_available(module_name: str) -> bool:
    try:
        return importlib.util.find_spec(module_name) is not None
    except Exception:
        return False


class VoiceService:
    """Thread-safe pluggable local Voice service for Push-to-Talk STT and barge-in TTS."""

    _instance: Optional["VoiceService"] = None
    _instance_lock = threading.Lock()

    def __init__(self):
        self._lock = threading.Lock()
        self._whisper_model: Any = None
        self._whisper_model_name: Optional[str] = None
        self._is_speaking = False
        self._is_transcribing = False
        self._speak_generation = 0
        self._active_tts_proc: Optional[subprocess.Popen] = None
        self._last_stt_ms: Optional[int] = None
        self._last_tts_ms: Optional[int] = None
        self._last_stt_engine: Optional[str] = None
        self._last_tts_engine: Optional[str] = None

        # Persisted settings (Voice is strictly OFF by default per Batch 7 policy)
        self.voice_enabled = False
        self.tts_enabled = False
        self.speak_main_chat = False
        self.stt_model = "base"
        self.tts_rate = 185
        self.preferred_tts = "auto"
        self.voice_profile = "female_nova"
        self.voice_cloning_enabled = False
        self._load_persisted_settings()

    @classmethod
    def get_instance(cls) -> "VoiceService":
        with cls._instance_lock:
            if cls._instance is None:
                cls._instance = cls()
            return cls._instance

    def _load_persisted_settings(self) -> None:
        try:
            voice_on = get_setting("voice_enabled")
            if voice_on is not None:
                self.voice_enabled = voice_on.strip().lower() in ("1", "true", "yes")

            tts_on = get_setting("voice_tts_enabled")
            if tts_on is not None:
                self.tts_enabled = tts_on.strip().lower() in ("1", "true", "yes")

            main_on = get_setting("voice_speak_main_chat")
            if main_on is not None:
                self.speak_main_chat = main_on.strip().lower() in ("1", "true", "yes")

            stt_m = get_setting("voice_stt_model")
            if stt_m and stt_m in ALLOWED_STT_MODELS:
                self.stt_model = stt_m

            rate = get_setting("voice_tts_rate")
            if rate:
                val = int(rate)
                if 110 <= val <= 260:
                    self.tts_rate = val

            pref_tts = get_setting("voice_preferred_tts")
            if pref_tts and pref_tts in ALLOWED_TTS_ENGINES:
                self.preferred_tts = pref_tts

            prof = get_setting("voice_profile")
            if prof and prof in VOICE_PROFILE_CATALOG:
                self.voice_profile = prof
        except Exception:
            pass

    def get_settings(self) -> Dict[str, Any]:
        return {
            "voice_enabled": self.voice_enabled,
            "tts_enabled": self.tts_enabled,
            "speak_main_chat": self.speak_main_chat,
            "stt_model": self.stt_model,
            "tts_rate": self.tts_rate,
            "preferred_tts": self.preferred_tts,
            "voice_profile": self.voice_profile,
            "voice_cloning_enabled": False,
        }

    def update_settings(
        self,
        voice_enabled: Optional[bool] = None,
        tts_enabled: Optional[bool] = None,
        speak_main_chat: Optional[bool] = None,
        stt_model: Optional[str] = None,
        tts_rate: Optional[int] = None,
        preferred_tts: Optional[str] = None,
        voice_profile: Optional[str] = None,
        voice_cloning_enabled: Optional[bool] = None,
    ) -> Dict[str, Any]:
        if voice_cloning_enabled:
            raise VoiceValidationError(
                "User voice cloning and character voice impersonation are disabled by policy."
            )
        if stt_model is not None and stt_model not in ALLOWED_STT_MODELS:
            raise VoiceValidationError(
                f"Unsupported STT model '{stt_model}'. Allowed: {', '.join(ALLOWED_STT_MODELS)}"
            )
        if preferred_tts is not None and preferred_tts not in ALLOWED_TTS_ENGINES:
            raise VoiceValidationError(
                f"Unsupported TTS engine '{preferred_tts}'. Allowed: {', '.join(ALLOWED_TTS_ENGINES)}"
            )
        if tts_rate is not None and not (110 <= int(tts_rate) <= 260):
            raise VoiceValidationError("tts_rate must be between 110 and 260 WPM.")
        if voice_profile is not None:
            try:
                validate_voice_profile(voice_profile)
            except ValueError as exc:
                raise VoiceValidationError(str(exc)) from exc

        with self._lock:
            if voice_enabled is not None:
                self.voice_enabled = bool(voice_enabled)
                set_setting("voice_enabled", "true" if self.voice_enabled else "false")
                if tts_enabled is None:
                    self.tts_enabled = self.voice_enabled
                    set_setting("voice_tts_enabled", "true" if self.tts_enabled else "false")
            if tts_enabled is not None:
                self.tts_enabled = bool(tts_enabled)
                set_setting("voice_tts_enabled", "true" if self.tts_enabled else "false")
            if speak_main_chat is not None:
                self.speak_main_chat = bool(speak_main_chat)
                set_setting("voice_speak_main_chat", "true" if self.speak_main_chat else "false")
            if stt_model is not None:
                if stt_model != self.stt_model:
                    self._whisper_model = None
                    self._whisper_model_name = None
                self.stt_model = stt_model
                set_setting("voice_stt_model", self.stt_model)
            if tts_rate is not None:
                self.tts_rate = int(tts_rate)
                set_setting("voice_tts_rate", str(self.tts_rate))
            if preferred_tts is not None:
                self.preferred_tts = preferred_tts
                set_setting("voice_preferred_tts", self.preferred_tts)
            if voice_profile is not None:
                self.voice_profile = voice_profile.strip().lower()
                set_setting("voice_profile", self.voice_profile)

        return self.get_settings()

    def detect_engines(self) -> Dict[str, Any]:
        has_faster_whisper = _module_available("faster_whisper")
        has_kokoro = _module_available("kokoro_onnx")
        has_piper = _module_available("piper")
        has_win32_sapi = _module_available("win32com.client")
        has_pyttsx3 = _module_available("pyttsx3")
        has_sounddevice = _module_available("sounddevice")

        stt_available: List[str] = []
        if has_faster_whisper:
            stt_available.append("faster-whisper")

        tts_available: List[str] = []
        has_edge_tts = importlib.util.find_spec("edge_tts") is not None
        if has_kokoro:
            tts_available.append("kokoro-onnx")
        if has_piper:
            tts_available.append("piper")
        if has_win32_sapi:
            tts_available.append("pywin32-sapi5")
        if has_pyttsx3:
            tts_available.append("pyttsx3-sapi5")
        if has_edge_tts:
            tts_available.append("edge-tts")

        return {
            "stt": {
                "ready": bool(stt_available),
                "active_engine": stt_available[0] if stt_available else None,
                "installed_engines": stt_available,
                "sounddevice_ready": has_sounddevice,
                "install_hint": (
                    None
                    if stt_available
                    else "Optional offline STT not installed yet. Install 'faster-whisper' or use browser/WebSpeech Push-to-Talk."
                ),
            },
            "tts": {
                "ready": bool(tts_available),
                "active_engine": tts_available[0] if tts_available else None,
                "installed_engines": tts_available,
                "install_hint": (
                    None
                    if has_kokoro
                    else "Piper is archived. Using Windows SAPI5 fallback; install 'kokoro-onnx' (Apache-2.0) for neural voice."
                ),
            },
            "evaluation": VOICE_ENGINE_EVALUATION,
        }

    def get_status(self) -> Dict[str, Any]:
        engines = self.detect_engines()
        return {
            "mode": "push_to_talk_only",
            "passive_listening": False,
            "voice_enabled": self.voice_enabled,
            "voice_cloning_enabled": False,
            "is_speaking": self._is_speaking,
            "is_transcribing": self._is_transcribing,
            "last_stt_ms": self._last_stt_ms,
            "last_tts_ms": self._last_tts_ms,
            "last_stt_engine": self._last_stt_engine,
            "last_tts_engine": self._last_tts_engine,
            "limits": {
                "max_audio_bytes": VOICE_MAX_AUDIO_BYTES,
                "max_text_chars": VOICE_MAX_TEXT_CHARS,
            },
            "engines": engines,
            "profiles": list_voice_profiles(),
            "settings": self.get_settings(),
        }

    def _resolve_whisper_model(self, model_name: str):
        if self._whisper_model is not None and self._whisper_model_name == model_name:
            return self._whisper_model
        from faster_whisper import WhisperModel  # type: ignore

        # Cap CPU threads so local STT never saturates 100% of cores on laptop CPUs.
        stt_threads = max(1, min(4, (os.cpu_count() or 2) // 2))
        model = WhisperModel(model_name, device="cpu", compute_type="int8", cpu_threads=stt_threads)
        self._whisper_model = model
        self._whisper_model_name = model_name
        return model

    @staticmethod
    def _decode_wav_to_float32_16k(audio_path: str):
        """Decode WAV natively via stdlib wave + numpy to bypass PyAV version quirks."""
        import numpy as np  # type: ignore

        with wave.open(audio_path, "rb") as wf:
            nchannels = wf.getnchannels()
            sampwidth = wf.getsampwidth()
            framerate = wf.getframerate()
            raw = wf.readframes(wf.getnframes())

        if sampwidth == 1:
            pcm = (np.frombuffer(raw, dtype=np.uint8).astype(np.float32) - 128.0) / 128.0
        elif sampwidth == 2:
            pcm = np.frombuffer(raw, dtype=np.int16).astype(np.float32) / 32768.0
        elif sampwidth == 4:
            pcm = np.frombuffer(raw, dtype=np.int32).astype(np.float32) / 2147483648.0
        else:
            raise VoiceValidationError(f"Unsupported WAV sample width: {sampwidth} bytes.")

        if nchannels > 1:
            pcm = pcm.reshape(-1, nchannels).mean(axis=1)

        if framerate != 16000 and framerate > 0 and pcm.size > 0:
            duration = pcm.size / float(framerate)
            target_len = max(1, int(round(duration * 16000)))
            x_old = np.linspace(0.0, 1.0, num=pcm.size, endpoint=False)
            x_new = np.linspace(0.0, 1.0, num=target_len, endpoint=False)
            pcm = np.interp(x_new, x_old, pcm).astype(np.float32)

        return pcm.astype(np.float32)

    def _run_faster_whisper_sync(
        self, audio_path: str, language: Optional[str]
    ) -> Tuple[str, str]:
        model = self._resolve_whisper_model(self.stt_model)
        kwargs: Dict[str, Any] = {"vad_filter": True, "language": language or "en"}

        audio_input: Any = audio_path
        if audio_path.lower().endswith(".wav"):
            audio_input = self._decode_wav_to_float32_16k(audio_path)

        segments, info = model.transcribe(audio_input, **kwargs)
        text = " ".join((getattr(seg, "text", "") or "").strip() for seg in segments).strip()
        detected_lang = getattr(info, "language", None) or language or "auto"
        return text, str(detected_lang)

    def transcribe_audio(
        self,
        audio_bytes: bytes,
        filename: str = "recording.wav",
        language: Optional[str] = None,
    ) -> Dict[str, Any]:
        """
        Transcribe explicit user-recorded audio bytes using local STT.
        Enforces byte size bounds and ResourceManager admission before inference.
        """
        if not self.voice_enabled:
            raise VoiceDisabledError(
                "Voice mode is OFF by default. Enable Voice in Settings to use Push-to-Talk."
            )

        if not audio_bytes:
            raise VoiceValidationError("Audio payload is empty.")
        if len(audio_bytes) > VOICE_MAX_AUDIO_BYTES:
            raise VoiceValidationError(
                f"Audio payload exceeds maximum allowed size of {VOICE_MAX_AUDIO_BYTES // (1024 * 1024)} MB."
            )

        ext = os.path.splitext(filename or "recording.wav")[1].lower() or ".wav"
        if ext not in ALLOWED_AUDIO_EXTENSIONS:
            raise VoiceValidationError(f"Unsupported audio format '{ext}'.")

        engines = self.detect_engines()
        if not engines["stt"]["ready"]:
            raise VoiceEngineUnavailableError(
                "No local offline STT runtime installed (missing 'faster-whisper')."
            )

        admitted, reason = ResourceManager.get_instance().check_inference_admission(
            min_ram_override_gb=2.0
        )
        if not admitted:
            raise VoiceAdmissionError(
                reason or "System CPU/RAM load too high for local speech transcription."
            )

        started = time.perf_counter()
        tmp_path: Optional[str] = None
        self._is_transcribing = True
        try:
            with tempfile.NamedTemporaryFile(delete=False, suffix=ext) as tmp:
                tmp.write(audio_bytes)
                tmp_path = tmp.name

            text, detected_lang = self._run_faster_whisper_sync(tmp_path, language)
            elapsed_ms = int((time.perf_counter() - started) * 1000)
            self._last_stt_ms = elapsed_ms
            self._last_stt_engine = "faster-whisper"
            return {
                "text": text,
                "language": detected_lang,
                "engine": "faster-whisper",
                "model": self.stt_model,
                "stt_ms": elapsed_ms,
            }
        finally:
            self._is_transcribing = False
            if tmp_path and os.path.exists(tmp_path):
                try:
                    os.remove(tmp_path)
                except OSError:
                    pass

    @staticmethod
    def _resolve_sapi5_profile_params(
        rate: int,
        voice_profile: Optional[str] = None,
    ) -> Dict[str, Any]:
        """Resolve SAPI5 voice tokens, pitch, and effective rate for the active voice profile."""
        try:
            prof = validate_voice_profile(voice_profile or "female_nova")
        except ValueError:
            prof = validate_voice_profile("female_nova")

        effective_wpm = max(110, min(260, int(rate) + int(prof.get("rate_delta", 0))))
        sapi_rate = max(-10, min(10, int(round((effective_wpm - 185) / 12.0))))
        pitch_shift = max(-10, min(10, int(prof.get("pitch_shift", 0))))
        return {
            "profile_id": prof["id"],
            "sapi_gender": prof.get("sapi_gender", "Female"),
            "sapi_voice_tokens": list(prof.get("sapi_voice_tokens") or []),
            "pitch_shift": pitch_shift,
            "effective_wpm": effective_wpm,
            "sapi_rate": sapi_rate,
        }

    def _spawn_sapi5_tts(
        self,
        text: str,
        rate: int,
        voice_profile: Optional[str] = None,
    ) -> subprocess.Popen:
        """
        Launch isolated short-lived local Windows SAPI5 worker without shell=True.
        Selects profile-matched Windows SAPI5 voice (e.g. Zira Female vs David Male)
        and applies profile pitch + cadence via SAPI XML (`SVSFIsXML = 8`).
        Passes text via stdin so untrusted strings never touch command arguments.
        Termination gives instant (<20 ms) barge-in cancellation with zero COM deadlocks.
        """
        params = self._resolve_sapi5_profile_params(rate, voice_profile or self.voice_profile)
        tokens_json = repr(params["sapi_voice_tokens"])
        gender_l = repr(str(params["sapi_gender"]).lower())
        pitch_shift = int(params["pitch_shift"])
        sapi_rate = int(params["sapi_rate"])
        effective_wpm = int(params["effective_wpm"])

        script = (
            "import html, sys\n"
            "text = sys.stdin.read()\n"
            f"tokens = {tokens_json}\n"
            f"target_gender = {gender_l}\n"
            f"pitch_shift = {pitch_shift}\n"
            f"sapi_rate = {sapi_rate}\n"
            "try:\n"
            "    import win32com.client\n"
            "    sp = win32com.client.Dispatch('SAPI.SpVoice')\n"
            "    selected = False\n"
            "    for tok_name in tokens:\n"
            "        try:\n"
            "            tok = win32com.client.Dispatch('SAPI.SpObjectToken')\n"
            "            tok.SetId('HKEY_LOCAL_MACHINE\\\\SOFTWARE\\\\Microsoft\\\\Speech\\\\Voices\\\\Tokens\\\\' + tok_name)\n"
            "            sp.Voice = tok\n"
            "            selected = True\n"
            "            break\n"
            "        except Exception:\n"
            "            pass\n"
            "    if not selected:\n"
            "        try:\n"
            "            cat = win32com.client.Dispatch('SAPI.SpObjectTokenCategory')\n"
            "            cat.SetId('HKEY_LOCAL_MACHINE\\\\SOFTWARE\\\\Microsoft\\\\Speech\\\\Voices')\n"
            "            hints = ('zira', 'hazel', 'susan', 'female') if target_gender == 'female' else ('david', 'mark', 'george', 'male')\n"
            "            for tok in cat.EnumerateTokens():\n"
            "                desc = str(tok.GetDescription()).lower()\n"
            "                if any(h in desc for h in hints):\n"
            "                    sp.Voice = tok\n"
            "                    break\n"
            "        except Exception:\n"
            "            pass\n"
            "    sp.Rate = sapi_rate\n"
            "    try:\n"
            "        ssml = f\"<pitch absmiddle='{pitch_shift}'>{html.escape(text)}</pitch>\"\n"
            "        sp.Speak(ssml, 8)\n"
            "    except Exception:\n"
            "        sp.Speak(text)\n"
            "except Exception:\n"
            "    import comtypes.client\n"
            "    comtypes.client.gen_dir = None\n"
            "    import pyttsx3\n"
            "    engine = pyttsx3.init('sapi5')\n"
            "    try:\n"
            "        hints = ('zira', 'hazel', 'susan', 'female') if target_gender == 'female' else ('david', 'mark', 'george', 'male')\n"
            "        for v in engine.getProperty('voices') or []:\n"
            "            vtext = f\"{getattr(v, 'name', '')} {getattr(v, 'id', '')}\".lower()\n"
            "            if any(h in vtext for h in hints):\n"
            "                engine.setProperty('voice', v.id)\n"
            "                break\n"
            "    except Exception:\n"
            "        pass\n"
            f"    engine.setProperty('rate', {effective_wpm})\n"
            "    engine.say(text)\n"
            "    engine.runAndWait()\n"
        )
        creationflags = getattr(subprocess, "CREATE_NO_WINDOW", 0)
        proc = subprocess.Popen(
            [sys.executable, "-c", script],
            stdin=subprocess.PIPE,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
            creationflags=creationflags,
        )
        if proc.stdin is not None:
            proc.stdin.write(text.encode("utf-8", errors="replace"))
            proc.stdin.close()
        return proc

    def _select_tts_engine(self) -> Optional[str]:
        engines = self.detect_engines()["tts"]["installed_engines"]
        if not engines:
            return None
        pref = self.preferred_tts
        if pref == "kokoro" and "kokoro-onnx" in engines:
            return "kokoro-onnx"
        if pref == "piper" and "piper" in engines:
            return "piper"
        if pref == "edge_tts" and importlib.util.find_spec("edge_tts") is not None:
            return "edge-tts"
        if pref == "sapi5":
            if "pywin32-sapi5" in engines:
                return "pywin32-sapi5"
            if "pyttsx3-sapi5" in engines:
                return "pyttsx3-sapi5"
        return engines[0]

    def _spawn_edge_tts_playback(self, text: str, rate: int, voice_profile: str) -> Optional[subprocess.Popen]:
        """Synthesize natural neural speech via optional edge-tts to a short-lived temp MP3 and play silently."""
        profile = VOICE_PROFILE_CATALOG.get(voice_profile) or {}
        edge_voice = str(profile.get("edge_voice") or "en-US-AriaNeural")
        # Map WPM delta (~175 baseline) to edge-tts percentage rate string.
        pct = max(-40, min(50, int(round((rate - 175) / 2.5))))
        rate_str = f"{pct:+d}%"
        tmp_mp3 = tempfile.NamedTemporaryFile(suffix=".mp3", delete=False)
        mp3_path = tmp_mp3.name
        tmp_mp3.close()
        script = (
            "import asyncio, edge_tts, sys\n"
            "async def main():\n"
            "    comm = edge_tts.Communicate(sys.stdin.read(), sys.argv[1], rate=sys.argv[2])\n"
            "    await comm.save(sys.argv[3])\n"
            "asyncio.run(main())\n"
        )
        creationflags = getattr(subprocess, "CREATE_NO_WINDOW", 0x08000000) if sys.platform == "win32" else 0
        try:
            synth = subprocess.run(
                [sys.executable, "-c", script, edge_voice, rate_str, mp3_path],
                input=text.encode("utf-8", errors="replace"),
                stdout=subprocess.DEVNULL,
                stderr=subprocess.DEVNULL,
                timeout=15,
                creationflags=creationflags,
            )
            if synth.returncode != 0 or not os.path.exists(mp3_path) or os.path.getsize(mp3_path) == 0:
                try:
                    os.remove(mp3_path)
                except OSError:
                    pass
                return None
            # Play silently via WPF MediaPlayer and remove temp MP3 immediately on exit.
            escaped = mp3_path.replace("'", "''")
            ps_script = (
                "Add-Type -AssemblyName PresentationCore;"
                "$p = New-Object System.Windows.Media.MediaPlayer;"
                f"$p.Open([Uri]'{escaped}');"
                "$p.Play();"
                "Start-Sleep -Milliseconds 250;"
                "while ($p.NaturalDuration.HasTimeSpan -and $p.Position -lt $p.NaturalDuration.TimeSpan) { Start-Sleep -Milliseconds 120 };"
                "Start-Sleep -Milliseconds 200;"
                "$p.Close();"
                f"Remove-Item -LiteralPath '{escaped}' -Force -ErrorAction SilentlyContinue"
            )
            return subprocess.Popen(
                ["powershell", "-NoProfile", "-WindowStyle", "Hidden", "-Command", ps_script],
                stdout=subprocess.DEVNULL,
                stderr=subprocess.DEVNULL,
                creationflags=creationflags,
            )
        except Exception:
            try:
                os.remove(mp3_path)
            except OSError:
                pass
            return None

    def stop_speaking(self) -> bool:
        """Immediately cancel any active speech playback (barge-in)."""
        with self._lock:
            was_speaking = self._is_speaking or (
                self._active_tts_proc is not None and self._active_tts_proc.poll() is None
            )
            self._speak_generation += 1
            proc = self._active_tts_proc
            self._active_tts_proc = None
            self._is_speaking = False

        if proc is not None:
            try:
                if proc.poll() is None:
                    proc.terminate()
                    try:
                        proc.wait(timeout=0.5)
                    except subprocess.TimeoutExpired:
                        proc.kill()
            except Exception:
                pass
        return was_speaking

    def speak_text(
        self,
        text: str,
        source: str = "voice",
        force: bool = False,
    ) -> Dict[str, Any]:
        """
        Speak assistant reply aloud if policy permits (or force=True for Read Aloud).
        Preempts any earlier utterance cleanly so audio never overlaps.
        """
        cleaned, truncated = clean_text_for_speech(text)
        if not cleaned:
            raise VoiceValidationError("Speech text is empty after sanitization.")

        if not self.voice_enabled:
            return {
                "started": False,
                "reason": "voice_disabled",
                "engine": None,
                "truncated": truncated,
            }

        if not force:
            if not self.tts_enabled:
                return {
                    "started": False,
                    "reason": "voice_tts_disabled",
                    "engine": None,
                    "truncated": truncated,
                }
            if source == "main_chat" and not self.speak_main_chat:
                return {
                    "started": False,
                    "reason": "main_chat_silent_policy",
                    "engine": None,
                    "truncated": truncated,
                }

        engine_name = self._select_tts_engine()
        if not engine_name:
            raise VoiceEngineUnavailableError("No local offline TTS runtime installed.")

        # Stop any active playback before starting new utterance (barge-in)
        self.stop_speaking()

        started_ts = time.perf_counter()
        with self._lock:
            self._speak_generation += 1
            gen = self._speak_generation
            self._is_speaking = True
            self._last_tts_engine = engine_name

        active_profile = self.voice_profile

        def _worker() -> None:
            proc: Optional[subprocess.Popen] = None
            actual_engine = engine_name
            try:
                if engine_name == "edge-tts":
                    proc = self._spawn_edge_tts_playback(cleaned, self.tts_rate, voice_profile=active_profile)
                    if proc is None:
                        actual_engine = "sapi5-fallback"
                if proc is None:
                    proc = self._spawn_sapi5_tts(cleaned, self.tts_rate, voice_profile=active_profile)
                with self._lock:
                    self._last_tts_engine = actual_engine
                    if gen != self._speak_generation:
                        try:
                            proc.terminate()
                        except Exception:
                            pass
                        return
                    self._active_tts_proc = proc

                proc.wait()
            except Exception:
                pass
            finally:
                with self._lock:
                    if self._speak_generation == gen:
                        self._is_speaking = False
                        if self._active_tts_proc is proc:
                            self._active_tts_proc = None
                        self._last_tts_ms = int((time.perf_counter() - started_ts) * 1000)

        t = threading.Thread(target=_worker, name="nexus-voice-tts", daemon=True)
        t.start()
        return {
            "started": True,
            "engine": engine_name,
            "voice_profile": active_profile,
            "truncated": truncated,
            "chars": len(cleaned),
        }

    def shutdown(self) -> None:
        """Cancel active speech and release cached local voice models cleanly."""
        self.stop_speaking()
        with self._lock:
            self._whisper_model = None
            self._whisper_model_name = None

    async def benchmark_voice_pipeline(
        self,
        provider: Any,
        resource_mgr: Optional[ResourceManager] = None,
    ) -> Dict[str, Any]:
        """
        Evaluate STT (`faster-whisper`), TTS (`kokoro-onnx` / `sapi5`, noting `piper` archived),
        and fast chat model (`gemma3:1b`) together against live system RAM headroom.
        """
        rm = resource_mgr or ResourceManager.get_instance()
        before = rm.sample_metrics()
        engines = self.detect_engines()

        stt_result: Dict[str, Any] = {
            "engine": engines["stt"].get("active_engine"),
            "ready": bool(engines["stt"].get("ready")),
            "stt_model": self.stt_model,
            "status": "ready" if engines["stt"].get("ready") else "not_installed",
        }
        tts_result: Dict[str, Any] = {
            "engine": engines["tts"].get("active_engine"),
            "ready": bool(engines["tts"].get("ready")),
            "kokoro_installed": "kokoro-onnx" in (engines["tts"].get("installed_engines") or []),
            "piper_note": VOICE_ENGINE_EVALUATION["piper"]["note"],
            "voice_profile": self.voice_profile,
        }

        chat_result: Dict[str, Any] = {"model": "gemma3:1b", "status": "skipped"}
        admitted, reason = rm.check_inference_admission(min_ram_override_gb=2.0)
        if admitted and provider is not None:
            t0 = time.perf_counter()
            try:
                res = await provider.generate_response(
                    [{"role": "user", "content": "Say ready in one short sentence."}],
                    model_name="gemma3:1b",
                    temperature=0.1,
                    max_tokens=16,
                )
                elapsed_ms = round((time.perf_counter() - t0) * 1000.0, 1)
                usage = res.get("usage") or {}
                chat_result = {
                    "model": "gemma3:1b",
                    "status": "ok",
                    "elapsed_ms": elapsed_ms,
                    "tokens_per_second": usage.get("tokens_per_second"),
                    "is_mock": bool(res.get("is_mock", False)),
                }
            except Exception as exc:
                chat_result = {"model": "gemma3:1b", "status": "failed", "error": str(exc)}
        else:
            chat_result = {"model": "gemma3:1b", "status": "skipped_admission", "reason": reason}

        after = rm.sample_metrics()
        return {
            "ram_total_gb": before.get("ram_total_gb"),
            "ram_available_before_gb": before.get("ram_available_gb"),
            "ram_available_after_gb": after.get("ram_available_gb"),
            "stt": stt_result,
            "tts": tts_result,
            "chat": chat_result,
            "evaluation": VOICE_ENGINE_EVALUATION,
        }
