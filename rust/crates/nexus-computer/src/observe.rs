//! Phase 2 Screen Observation: window snapshots, offline OCR contract, and untrusted tagging.
//!
//! Designed around **Windows built-in `Windows.Media.Ocr`** (zero extra install,
//! works on 4–8 GB `Basic` laptops without a local vision model).
//!
//! Security invariant:
//! - Every observed string (window titles, OCR text, UI labels) is permanently tagged
//!   `UNTRUSTED_OBSERVATION_SOURCE` so hidden screen text can never trigger OS actions.
//! - Sensitive system/shell/credential executables are explicitly blocked from inspection.

use serde::{Deserialize, Serialize};

/// Permanent taint tag attached to all screen/OCR/UI observation outputs.
pub const UNTRUSTED_OBSERVATION_SOURCE: &str = "screen_observation";

/// System, shell, and credential executables that must never be automated or inspected.
pub const BLOCKED_SYSTEM_EXES: &[&str] = &[
    "cmd.exe",
    "powershell.exe",
    "pwsh.exe",
    "conhost.exe",
    "taskmgr.exe",
    "regedit.exe",
    "mmc.exe",
    "consent.exe",
    "lsass.exe",
    "winlogon.exe",
    "csrss.exe",
];

/// Returns `true` if `exe_name` is a protected system/shell/credential process.
pub fn is_blocked_system_exe(exe_name: &str) -> bool {
    let lower = exe_name.trim().to_ascii_lowercase();
    BLOCKED_SYSTEM_EXES.contains(&lower.as_str())
}

/// Safe metadata snapshot of a discovered desktop window.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowSnapshot {
    pub hwnd: u64,
    pub pid: u32,
    pub title: String,
    pub exe_name: String,
    pub blocked: bool,
}

impl WindowSnapshot {
    pub fn new(hwnd: u64, pid: u32, title: impl Into<String>, exe_name: impl Into<String>) -> Self {
        let exe = exe_name.into();
        let blocked = is_blocked_system_exe(&exe);
        Self {
            hwnd,
            pid,
            title: title.into(),
            exe_name: exe,
            blocked,
        }
    }
}

/// Single localized text region detected by offline OCR (`Windows.Media.Ocr`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OcrBlock {
    pub text: String,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

/// Structured offline OCR output for a screen or window region.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OcrSnapshot {
    pub engine: String,
    pub language: String,
    pub blocks: Vec<OcrBlock>,
    pub input_source: String,
}

impl OcrSnapshot {
    pub fn new(engine: impl Into<String>, language: impl Into<String>, blocks: Vec<OcrBlock>) -> Self {
        Self {
            engine: engine.into(),
            language: language.into(),
            blocks,
            input_source: UNTRUSTED_OBSERVATION_SOURCE.to_string(),
        }
    }

    pub fn full_text(&self) -> String {
        self.blocks
            .iter()
            .map(|b| b.text.trim())
            .filter(|t| !t.is_empty())
            .collect::<Vec<_>>()
            .join("\n")
    }
}

/// Unified read-only screen observation consumed by the Universal Task Planner.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScreenObservation {
    pub active_window: Option<WindowSnapshot>,
    pub ocr: Option<OcrSnapshot>,
    pub width: u32,
    pub height: u32,
    pub input_source: String,
}

impl ScreenObservation {
    pub fn new(
        active_window: Option<WindowSnapshot>,
        ocr: Option<OcrSnapshot>,
        width: u32,
        height: u32,
    ) -> Self {
        Self {
            active_window,
            ocr,
            width,
            height,
            input_source: UNTRUSTED_OBSERVATION_SOURCE.to_string(),
        }
    }
}

/// Pluggable offline OCR interface (primary Windows target: `Windows.Media.Ocr`).
pub trait OcrEngine: Send + Sync {
    fn engine_id(&self) -> &'static str;
    fn recognize_rgba(&self, width: u32, height: u32, rgba_bytes: &[u8]) -> Result<OcrSnapshot, String>;
}

/// Find the first OCR block matching a case-insensitive query and return its center coordinates.
pub fn find_ocr_target_center(ocr: &OcrSnapshot, query: &str) -> Option<(i32, i32)> {
    let q = query.trim().to_ascii_lowercase();
    if q.is_empty() {
        return None;
    }
    let block = ocr
        .blocks
        .iter()
        .find(|b| b.text.to_ascii_lowercase().contains(&q))?;
    Some((
        block.x + (block.width as i32) / 2,
        block.y + (block.height as i32) / 2,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_system_shell_and_credential_processes() {
        let cmd = WindowSnapshot::new(1, 100, "Command Prompt", "cmd.exe");
        assert!(cmd.blocked);

        let uac = WindowSnapshot::new(2, 101, "UAC", "consent.exe");
        assert!(uac.blocked);

        let spotify = WindowSnapshot::new(3, 102, "Spotify", "Spotify.exe");
        assert!(!spotify.blocked);
    }

    #[test]
    fn ocr_snapshot_tags_untrusted_source_and_locates_target_center() {
        let ocr = OcrSnapshot::new(
            "windows.media.ocr",
            "en-US",
            vec![
                OcrBlock {
                    text: "Play Starboy".into(),
                    x: 100,
                    y: 200,
                    width: 80,
                    height: 30,
                },
                OcrBlock {
                    text: "Settings".into(),
                    x: 20,
                    y: 40,
                    width: 60,
                    height: 20,
                },
            ],
        );
        assert_eq!(ocr.input_source, UNTRUSTED_OBSERVATION_SOURCE);
        assert_eq!(find_ocr_target_center(&ocr, "starboy"), Some((140, 215)));
        assert_eq!(find_ocr_target_center(&ocr, "missing"), None);

        let obs = ScreenObservation::new(None, Some(ocr), 1920, 1080);
        assert_eq!(obs.input_source, UNTRUSTED_OBSERVATION_SOURCE);
    }
}
