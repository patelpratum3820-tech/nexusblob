//! Pure-Rust Voice settings, profiles & status routes (Step 6.5c).
//!
//! Stores Push-to-Talk STT/TTS preferences in `system_settings` (`nexus.db`).
//! Voice cloning is strictly disallowed by policy (`cloning_allowed: false`).
//! Heavy Whisper audio transcription (`/api/voice/transcribe`) remains safely on
//! the Python sidecar until a pure-Rust Whisper runtime is integrated.

use nexus_db::NexusDb;
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::sync::{Arc, Mutex};

pub type SharedVoiceSettingsStore = Arc<VoiceSettingsStore>;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VoiceSettings {
    pub voice_enabled: bool,
    pub tts_enabled: bool,
    pub speak_main_chat: bool,
    pub stt_model: String,
    pub tts_rate: i64,
    pub preferred_tts: String,
    pub voice_profile: String,
    pub voice_cloning_enabled: bool,
}

impl Default for VoiceSettings {
    fn default() -> Self {
        Self {
            voice_enabled: false,
            tts_enabled: true,
            speak_main_chat: false,
            stt_model: "base".into(),
            tts_rate: 175,
            preferred_tts: "windows_sapi".into(),
            voice_profile: "neutral_clear".into(),
            voice_cloning_enabled: false,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct VoiceSettingsUpdateRequest {
    pub voice_enabled: Option<bool>,
    pub tts_enabled: Option<bool>,
    pub speak_main_chat: Option<bool>,
    pub stt_model: Option<String>,
    pub tts_rate: Option<i64>,
    pub preferred_tts: Option<String>,
    pub voice_profile: Option<String>,
    pub voice_cloning_enabled: Option<bool>,
}

struct VoiceInner {
    settings: VoiceSettings,
    db: Option<NexusDb>,
}

pub struct VoiceSettingsStore {
    inner: Mutex<VoiceInner>,
}

impl VoiceSettingsStore {
    pub fn in_memory() -> Self {
        Self {
            inner: Mutex::new(VoiceInner {
                settings: VoiceSettings::default(),
                db: None,
            }),
        }
    }

    pub fn open_db(path: &Path) -> Self {
        let store = Self::in_memory();
        if let Ok(db) = NexusDb::open(path) {
            let _ = db.ensure_settings_table();
            let mut inner = store.inner.lock().expect("voice mutex poisoned");
            if let Ok(Some(json_str)) = db.get_setting("voice_settings_json") {
                if let Ok(mut parsed) = serde_json::from_str::<VoiceSettings>(&json_str) {
                    parsed.voice_cloning_enabled = false;
                    inner.settings = parsed;
                }
            }
            inner.db = Some(db);
        }
        store
    }

    pub fn get_settings(&self) -> VoiceSettings {
        self.inner.lock().expect("voice mutex poisoned").settings.clone()
    }

    pub fn update(&self, req: &VoiceSettingsUpdateRequest) -> Result<VoiceSettings, String> {
        if req.voice_cloning_enabled == Some(true) {
            return Err("Voice cloning is disabled by NEXUS safety policy".into());
        }
        let mut inner = self.inner.lock().expect("voice mutex poisoned");
        if let Some(v) = req.voice_enabled {
            inner.settings.voice_enabled = v;
        }
        if let Some(v) = req.tts_enabled {
            inner.settings.tts_enabled = v;
        }
        if let Some(v) = req.speak_main_chat {
            inner.settings.speak_main_chat = v;
        }
        if let Some(ref m) = req.stt_model {
            let trimmed = m.trim();
            if !["tiny", "base", "small"].contains(&trimmed) {
                return Err("stt_model must be one of: tiny, base, small".into());
            }
            inner.settings.stt_model = trimmed.to_string();
        }
        if let Some(rate) = req.tts_rate {
            if !(100..=300).contains(&rate) {
                return Err("tts_rate must be between 100 and 300".into());
            }
            inner.settings.tts_rate = rate;
        }
        if let Some(ref tts) = req.preferred_tts {
            let trimmed = tts.trim();
            if !trimmed.is_empty() {
                inner.settings.preferred_tts = trimmed.to_string();
            }
        }
        if let Some(ref prof) = req.voice_profile {
            let trimmed = prof.trim();
            if !trimmed.is_empty() {
                inner.settings.voice_profile = trimmed.to_string();
            }
        }
        inner.settings.voice_cloning_enabled = false;
        if let Some(ref db) = inner.db {
            if let Ok(json_str) = serde_json::to_string(&inner.settings) {
                let _ = db.set_setting("voice_settings_json", &json_str);
            }
        }
        Ok(inner.settings.clone())
    }
}

pub fn voice_profiles_json() -> serde_json::Value {
    serde_json::json!({
        "profiles": [
            { "id": "neutral_clear", "label": "Neutral Clear", "engine": "windows_sapi", "local": true },
            { "id": "warm_assistant", "label": "Warm Assistant", "engine": "windows_sapi", "local": true }
        ],
        "cloning_allowed": false,
        "evaluation": "Push-to-Talk local-only; cloning disallowed by policy."
    })
}

/// Manages an active Windows SAPI speech child process for instant barge-in stop.
pub struct ActiveSpeechTracker {
    child: Mutex<Option<std::process::Child>>,
}

impl Default for ActiveSpeechTracker {
    fn default() -> Self {
        Self {
            child: Mutex::new(None),
        }
    }
}

impl ActiveSpeechTracker {
    pub fn stop(&self) -> bool {
        let mut guard = self.child.lock().expect("speech mutex poisoned");
        if let Some(mut proc) = guard.take() {
            let _ = proc.kill();
            let _ = proc.wait();
            return true;
        }
        false
    }

    pub fn speak(&self, text: &str, rate_wpm: i64) -> Result<(), String> {
        let clean = text.trim();
        if clean.is_empty() {
            return Err("Text to speak cannot be empty".into());
        }
        if clean.chars().count() > 2000 {
            return Err("Text to speak exceeds 2000 character limit".into());
        }
        // Barge-in: stop any previous utterance first.
        self.stop();

        #[cfg(not(windows))]
        {
            let _ = rate_wpm;
            return Err("Windows SAPI TTS is only available on Windows".into());
        }

        #[cfg(windows)]
        {
            // Map 100..=300 WPM roughly onto SAPI Rate -5..=5.
            let sapi_rate = ((rate_wpm.clamp(100, 300) - 175) / 25).clamp(-5, 5);
            let script_path = std::env::temp_dir().join(format!("nexus_tts_{}.ps1", std::process::id()));
            let text_path = std::env::temp_dir().join(format!("nexus_tts_{}.txt", std::process::id()));
            // Write text via UTF-8 file so no text ever gets interpolated into shell code.
            std::fs::write(&text_path, clean).map_err(|e| format!("Failed to stage TTS text: {e}"))?;
            let script = format!(
                "param([string]$TextFile)\n\
                 $ErrorActionPreference = 'Stop'\n\
                 Add-Type -AssemblyName System.Speech\n\
                 $s = New-Object System.Speech.Synthesis.SpeechSynthesizer\n\
                 $s.Rate = {sapi_rate}\n\
                 $msg = Get-Content -LiteralPath $TextFile -Raw -Encoding UTF8\n\
                 $s.Speak($msg)\n\
                 Remove-Item -LiteralPath $TextFile -ErrorAction SilentlyContinue\n"
            );
            std::fs::write(&script_path, script)
                .map_err(|e| format!("Failed to stage TTS script: {e}"))?;

            let mut cmd = std::process::Command::new("powershell");
            cmd.args([
                "-NoProfile",
                "-ExecutionPolicy",
                "Bypass",
                "-File",
                &script_path.to_string_lossy(),
                "-TextFile",
                &text_path.to_string_lossy(),
            ]);
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                cmd.creation_flags(0x08000000);
            }
            let child = cmd
                .spawn()
                .map_err(|e| format!("Failed to start Windows SAPI TTS: {e}"))?;

            let mut guard = self.child.lock().expect("speech mutex poisoned");
            *guard = Some(child);
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn voice_defaults_off_and_blocks_cloning() {
        let store = VoiceSettingsStore::in_memory();
        let def = store.get_settings();
        assert!(!def.voice_enabled);
        assert!(!def.voice_cloning_enabled);
        assert!(store
            .update(&VoiceSettingsUpdateRequest {
                voice_enabled: None,
                tts_enabled: None,
                speak_main_chat: None,
                stt_model: None,
                tts_rate: None,
                preferred_tts: None,
                voice_profile: None,
                voice_cloning_enabled: Some(true),
            })
            .is_err());
        let updated = store
            .update(&VoiceSettingsUpdateRequest {
                voice_enabled: Some(true),
                tts_enabled: None,
                speak_main_chat: None,
                stt_model: Some("small".into()),
                tts_rate: Some(190),
                preferred_tts: None,
                voice_profile: None,
                voice_cloning_enabled: None,
            })
            .unwrap();
        assert!(updated.voice_enabled);
        assert_eq!(updated.stt_model, "small");
        assert_eq!(updated.tts_rate, 190);
    }
}
