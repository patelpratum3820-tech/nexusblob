//! Local Voice sidecar contract & Push-to-Talk safety guard (Stage R8).
//!
//! Evaluation decision:
//! - Keep `faster-whisper` (INT8 CPU, already benchmarked ~1.0s tiny / ~1.76s base on i3-1215U)
//!   and Windows native `SAPI5` TTS as an **on-demand loopback-only Python sidecar**.
//! - Avoids heavy C++/CMake `whisper-rs` compilation complexity until native benchmarks
//!   demonstrate a clear RAM or latency advantage.
//!
//! Safety invariants:
//! - Voice defaults to **OFF** (`voice_enabled: false`).
//! - **Push-to-talk only** — wake-word / passive background listening is disallowed.
//! - Audio stays strictly on `127.0.0.1` loopback (never sent to external hosts).
//! - Barge-in immediately cancels active TTS playback when user triggers Push-to-Talk.

use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

/// Voice configuration enforcing Push-to-Talk only & OFF-by-default.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VoiceConfig {
    pub voice_enabled: bool,
    pub passive_wake_word_allowed: bool,
    pub active_profile: String,
    pub sidecar_url: String,
}

impl Default for VoiceConfig {
    fn default() -> Self {
        Self {
            voice_enabled: false,
            passive_wake_word_allowed: false,
            active_profile: "default".to_string(),
            sidecar_url: "http://127.0.0.1:8765".to_string(),
        }
    }
}

/// Strictly verify that the voice sidecar endpoint is local loopback only.
pub fn is_loopback_sidecar_url(url: &str) -> bool {
    let trimmed = url.trim().to_ascii_lowercase();
    trimmed.starts_with("http://127.0.0.1:") || trimmed.starts_with("http://localhost:")
}

/// Validate a voice config against NEXUS privacy & Push-to-Talk rules.
pub fn validate_voice_config(cfg: &VoiceConfig) -> Result<(), String> {
    if cfg.passive_wake_word_allowed {
        return Err("Passive wake-word listening is disabled; Push-to-Talk only.".to_string());
    }
    if !is_loopback_sidecar_url(&cfg.sidecar_url) {
        return Err("Voice sidecar must bind strictly to local loopback (127.0.0.1).".to_string());
    }
    Ok(())
}

/// Thread-safe barge-in controller so Push-to-Talk immediately stops active TTS.
#[derive(Clone, Default)]
pub struct VoicePlaybackState {
    speaking: Arc<AtomicBool>,
    cancel_requested: Arc<AtomicBool>,
}

impl VoicePlaybackState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn begin_speaking(&self) {
        self.cancel_requested.store(false, Ordering::SeqCst);
        self.speaking.store(true, Ordering::SeqCst);
    }

    /// Trigger immediate barge-in cancellation (called when Push-to-Talk starts).
    pub fn barge_in_stop(&self) {
        self.cancel_requested.store(true, Ordering::SeqCst);
        self.speaking.store(false, Ordering::SeqCst);
    }

    pub fn finish_speaking(&self) {
        self.speaking.store(false, Ordering::SeqCst);
    }

    pub fn is_speaking(&self) -> bool {
        self.speaking.load(Ordering::SeqCst)
    }

    pub fn was_cancelled(&self) -> bool {
        self.cancel_requested.load(Ordering::SeqCst)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn voice_defaults_off_push_to_talk_only_and_loopback_only() {
        let cfg = VoiceConfig::default();
        assert!(!cfg.voice_enabled);
        assert!(!cfg.passive_wake_word_allowed);
        assert!(validate_voice_config(&cfg).is_ok());

        let mut bad_wake = cfg.clone();
        bad_wake.passive_wake_word_allowed = true;
        assert!(validate_voice_config(&bad_wake).is_err());

        let mut bad_url = cfg;
        bad_url.sidecar_url = "https://cloud.example.com/stt".to_string();
        assert!(validate_voice_config(&bad_url).is_err());
    }

    #[test]
    fn barge_in_immediately_stops_active_tts() {
        let state = VoicePlaybackState::new();
        assert!(!state.is_speaking());

        state.begin_speaking();
        assert!(state.is_speaking());
        assert!(!state.was_cancelled());

        state.barge_in_stop();
        assert!(!state.is_speaking());
        assert!(state.was_cancelled());
    }
}
