"""
Original / Open-Licensed Voice Profile Catalog & Cloning Guardrails (Master Plan Batch 7).

Rules:
- All multi-voice presets (`female`, `male`, `child_style`, `anime_style`) use ORIGINAL or
  open-licensed synthetic presets only (never cloned from real actors, characters, or users).
- User voice cloning is permanently OFF (`voice_cloning_enabled = False`).
- Notes clearly that `piper` (rhasspy/piper) is archived; evaluates `kokoro-onnx` (Apache-2.0)
  and `faster-whisper` (MIT) alongside Windows SAPI5 fallback.
"""
from typing import Any, Dict, List

VOICE_PROFILE_CATALOG: Dict[str, Dict[str, Any]] = {
    "aria_natural": {
        "id": "aria_natural",
        "label": "Aria (Natural Neural · Edge TTS)",
        "style": "female",
        "license": "Online optional (edge-tts) / Windows SAPI5 fallback",
        "edge_voice": "en-US-AriaNeural",
        "piper_voice": "en_US-amy-medium",
        "kokoro_voice": "af_bella",
        "sapi_voice_tokens": ["TTS_MS_EN-US_ZIRA_11.0"],
        "sapi_gender": "Female",
        "pitch_shift": 0,
        "rate_delta": 0,
        "cloning_allowed": False,
        "origin_note": "Natural English neural preset (en-US-AriaNeural via optional edge-tts, offline SAPI5 fallback).",
    },
    "neerja_natural": {
        "id": "neerja_natural",
        "label": "Neerja (Indian English Neural · Edge TTS)",
        "style": "female",
        "license": "Online optional (edge-tts) / Windows SAPI5 fallback",
        "edge_voice": "en-IN-NeerjaNeural",
        "piper_voice": "en_US-amy-medium",
        "kokoro_voice": "af_bella",
        "sapi_voice_tokens": ["TTS_MS_EN-US_ZIRA_11.0"],
        "sapi_gender": "Female",
        "pitch_shift": 0,
        "rate_delta": 0,
        "cloning_allowed": False,
        "origin_note": "Clear Indian-English neural preset (en-IN-NeerjaNeural via optional edge-tts, offline SAPI5 fallback).",
    },
    "guy_natural": {
        "id": "guy_natural",
        "label": "Guy (Natural Male · Edge TTS)",
        "style": "male",
        "license": "Online optional (edge-tts) / Windows SAPI5 fallback",
        "edge_voice": "en-US-GuyNeural",
        "piper_voice": "en_US-lessac-medium",
        "kokoro_voice": "am_adam",
        "sapi_voice_tokens": ["TTS_MS_EN-US_DAVID_11.0"],
        "sapi_gender": "Male",
        "pitch_shift": 0,
        "rate_delta": 0,
        "cloning_allowed": False,
        "origin_note": "Natural English male preset (en-US-GuyNeural via optional edge-tts, offline SAPI5 fallback).",
    },
    "female_nova": {
        "id": "female_nova",
        "label": "Female (Original)",
        "style": "female",
        "license": "Apache-2.0 (Kokoro) / Windows SAPI5",
        "kokoro_voice": "af_bella",
        "sapi_voice_tokens": ["TTS_MS_EN-US_ZIRA_11.0"],
        "sapi_gender": "Female",
        "pitch_shift": 1,
        "rate_delta": 0,
        "cloning_allowed": False,
        "origin_note": "Original synthetic female preset (Zira / af_bella); never cloned from any person or character.",
    },
    "male_atlas": {
        "id": "male_atlas",
        "label": "Male (Original)",
        "style": "male",
        "license": "Apache-2.0 (Kokoro) / Windows SAPI5",
        "kokoro_voice": "am_adam",
        "sapi_voice_tokens": ["TTS_MS_EN-US_DAVID_11.0"],
        "sapi_gender": "Male",
        "pitch_shift": -3,
        "rate_delta": -15,
        "cloning_allowed": False,
        "origin_note": "Original synthetic male preset (David / am_adam); never cloned from any person or character.",
    },
    "child_pip": {
        "id": "child_pip",
        "label": "Child-Style (Synthetic Original)",
        "style": "child_style",
        "license": "Apache-2.0 (Kokoro) / Windows SAPI5",
        "kokoro_voice": "af_sky",
        "sapi_voice_tokens": ["TTS_MS_EN-US_ZIRA_11.0"],
        "sapi_gender": "Female",
        "pitch_shift": 8,
        "rate_delta": 22,
        "cloning_allowed": False,
        "origin_note": "High-pitched lively original synthetic voice; zero real-voice sampling or cloning.",
    },
    "anime_kira": {
        "id": "anime_kira",
        "label": "Anime-Style (Synthetic Original)",
        "style": "anime_style",
        "license": "Apache-2.0 (Kokoro) / Windows SAPI5",
        "kokoro_voice": "af_nicole",
        "sapi_voice_tokens": ["TTS_MS_EN-US_ZIRA_11.0"],
        "sapi_gender": "Female",
        "pitch_shift": 5,
        "rate_delta": 35,
        "cloning_allowed": False,
        "origin_note": "Bright energetic original synthetic voice; never clones anime characters or voice actors.",
    },
}

VOICE_ENGINE_EVALUATION: Dict[str, Dict[str, Any]] = {
    "faster-whisper": {
        "role": "STT",
        "license": "MIT",
        "status": "evaluated_active",
        "note": "Primary local INT8 Whisper STT on CPU/AVX2; Push-to-Talk only (zero wake word).",
    },
    "kokoro-onnx": {
        "role": "TTS",
        "license": "Apache-2.0",
        "status": "evaluated_primary",
        "note": "Evaluated open-licensed 82M neural TTS (~220 MB RAM when installed with ONNX weights).",
    },
    "edge-tts": {
        "role": "TTS",
        "license": "LGPL-3.0 (optional online neural TTS)",
        "status": "optional_online_ready",
        "note": "Zero local RAM model overhead; natural neural English voices (en-US-AriaNeural, en-IN-NeerjaNeural, en-US-GuyNeural). Only used when explicitly selected.",
    },
    "piper": {
        "role": "TTS",
        "license": "MIT",
        "status": "optional_offline",
        "note": "Lightweight offline neural TTS (en_US-amy-medium / en_US-lessac-medium) when piper-tts is installed locally.",
    },
    "sapi5": {
        "role": "TTS",
        "license": "Windows Built-in OS API",
        "status": "fallback_ready",
        "note": "Zero extra RAM download; instant Windows speech fallback when Kokoro weights aren't installed.",
    },
}


def list_voice_profiles() -> List[Dict[str, Any]]:
    return [dict(v) for v in VOICE_PROFILE_CATALOG.values()]


def validate_voice_profile(profile_id: str) -> Dict[str, Any]:
    clean = (profile_id or "").strip().lower()
    if clean in VOICE_PROFILE_CATALOG:
        return dict(VOICE_PROFILE_CATALOG[clean])
    raise ValueError(
        f"Voice profile '{profile_id}' is not in the verified open-licensed catalog. "
        "Voice cloning and external character voices are blocked."
    )
