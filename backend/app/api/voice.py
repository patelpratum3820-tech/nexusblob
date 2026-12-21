"""
Voice Intelligence API endpoints (/api/voice/*).
Protected by HostValidationMiddleware and SessionAuthMiddleware (X-NEXUS-Token required).
"""
from typing import Optional
from fastapi import APIRouter, File, Form, HTTPException, UploadFile
from fastapi.concurrency import run_in_threadpool
from pydantic import BaseModel

from app.api.ai_provider import provider as active_ai_provider, resource_mgr
from app.services.voice import (
    VOICE_MAX_AUDIO_BYTES,
    VoiceAdmissionError,
    VoiceDisabledError,
    VoiceEngineUnavailableError,
    VoiceService,
    VoiceValidationError,
)
from app.services.voice.profiles import VOICE_ENGINE_EVALUATION, list_voice_profiles

router = APIRouter(prefix="/api/voice", tags=["Voice"])


class VoiceSettingsUpdateRequest(BaseModel):
    voice_enabled: Optional[bool] = None
    tts_enabled: Optional[bool] = None
    speak_main_chat: Optional[bool] = None
    stt_model: Optional[str] = None
    tts_rate: Optional[int] = None
    preferred_tts: Optional[str] = None
    voice_profile: Optional[str] = None
    voice_cloning_enabled: Optional[bool] = None


class VoiceSpeakRequest(BaseModel):
    text: str
    source: str = "voice"
    force: bool = False


@router.get("/status")
def get_voice_status():
    """Return local STT/TTS engine availability, runtime state, and persisted voice settings."""
    return VoiceService.get_instance().get_status()


@router.post("/settings")
def update_voice_settings(req: VoiceSettingsUpdateRequest):
    """Update persisted Push-to-Talk STT and TTS preferences."""
    svc = VoiceService.get_instance()
    try:
        updated = svc.update_settings(
            voice_enabled=req.voice_enabled,
            tts_enabled=req.tts_enabled,
            speak_main_chat=req.speak_main_chat,
            stt_model=req.stt_model,
            tts_rate=req.tts_rate,
            preferred_tts=req.preferred_tts,
            voice_profile=req.voice_profile,
            voice_cloning_enabled=req.voice_cloning_enabled,
        )
        return {"status": "updated", "settings": updated, "voice": svc.get_status()}
    except VoiceValidationError as e:
        raise HTTPException(status_code=400, detail=str(e))


@router.post("/transcribe")
async def transcribe_voice(
    file: UploadFile = File(...),
    language: Optional[str] = Form(None),
    input_source: str = Form("unknown"),
):
    """
    Transcribe explicit Push-to-Talk user audio cleanly off the event loop.
    Rejects untrusted input sources (403) and oversized recordings (413).
    """
    if input_source != "voice_user":
        raise HTTPException(
            status_code=403,
            detail="Voice transcription requires explicit Push-to-Talk input_source='voice_user'.",
        )

    audio_bytes = await file.read(VOICE_MAX_AUDIO_BYTES + 1)
    if len(audio_bytes) > VOICE_MAX_AUDIO_BYTES:
        raise HTTPException(
            status_code=413,
            detail=f"Audio upload exceeds {VOICE_MAX_AUDIO_BYTES // (1024 * 1024)} MB Push-to-Talk limit.",
        )

    svc = VoiceService.get_instance()
    try:
        result = await run_in_threadpool(
            svc.transcribe_audio,
            audio_bytes,
            file.filename or "recording.wav",
            language,
        )
        return {**result, "input_source": "voice_user"}
    except VoiceDisabledError as e:
        raise HTTPException(status_code=403, detail=str(e))
    except VoiceValidationError as e:
        raise HTTPException(status_code=400, detail=str(e))
    except (VoiceEngineUnavailableError, VoiceAdmissionError) as e:
        raise HTTPException(status_code=503, detail=str(e))


@router.post("/speak")
def speak_voice(req: VoiceSpeakRequest):
    """
    Speak text aloud via local offline TTS with automatic barge-in preemption.
    """
    svc = VoiceService.get_instance()
    try:
        return svc.speak_text(text=req.text, source=req.source, force=req.force)
    except VoiceValidationError as e:
        raise HTTPException(status_code=400, detail=str(e))
    except VoiceEngineUnavailableError as e:
        raise HTTPException(status_code=503, detail=str(e))


@router.post("/stop")
def stop_voice_playback():
    """Immediately stop active TTS playback (barge-in)."""
    stopped = VoiceService.get_instance().stop_speaking()
    return {"stopped": stopped}


@router.get("/profiles")
def get_voice_profiles():
    """List verified open-licensed voice presets (no real-person or character cloning)."""
    return {
        "profiles": list_voice_profiles(),
        "cloning_allowed": False,
        "evaluation": VOICE_ENGINE_EVALUATION,
    }


@router.post("/benchmark")
async def run_voice_benchmark():
    """Benchmark STT + TTS + fast chat readiness & RAM headroom together."""
    return await VoiceService.get_instance().benchmark_voice_pipeline(
        provider=active_ai_provider,
        resource_mgr=resource_mgr,
    )
