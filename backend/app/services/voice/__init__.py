"""
NEXUS Voice Intelligence Service package (Phase 3).
"""
from app.services.voice.service import (
    ALLOWED_STT_MODELS,
    ALLOWED_TTS_ENGINES,
    VOICE_MAX_AUDIO_BYTES,
    VOICE_MAX_TEXT_CHARS,
    VoiceAdmissionError,
    VoiceDisabledError,
    VoiceEngineUnavailableError,
    VoiceService,
    VoiceValidationError,
    clean_text_for_speech,
)

__all__ = [
    "ALLOWED_STT_MODELS",
    "ALLOWED_TTS_ENGINES",
    "VOICE_MAX_AUDIO_BYTES",
    "VOICE_MAX_TEXT_CHARS",
    "VoiceAdmissionError",
    "VoiceDisabledError",
    "VoiceEngineUnavailableError",
    "VoiceService",
    "VoiceValidationError",
    "clean_text_for_speech",
]
