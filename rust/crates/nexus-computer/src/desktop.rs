//! Phase 5 Desktop Application Automation (`UIA → OCR → Visual` fallback resolver).
//!
//! Operates both known and unfamiliar desktop applications safely by preferring:
//!   1. Native Windows UI Automation (`ExecutionTier::WindowsUia`)
//!   2. Offline OCR (`find_ocr_target_center` — works without a local VLM)
//!   3. `None` (caller escalates to visual grounding or asks user — never guesses)

use crate::observe::{
    find_ocr_target_center, is_blocked_system_exe, OcrSnapshot, WindowSnapshot,
    UNTRUSTED_OBSERVATION_SOURCE,
};
use crate::ExecutionTier;
use serde::{Deserialize, Serialize};

/// Safe accessibility control descriptor (mirrors Python `uia_agent.py` password protection).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DesktopControl {
    pub control_id: String,
    pub role: String,
    pub name: String,
    pub enabled: bool,
    pub is_password: bool,
    pub center_x: i32,
    pub center_y: i32,
}

impl DesktopControl {
    pub fn sanitized(mut self) -> Self {
        if self.is_password {
            self.name = "[PASSWORD_CONTROL]".to_string();
        }
        self
    }
}

/// Sanitized accessibility snapshot of a single desktop window.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DesktopUiSnapshot {
    pub window: WindowSnapshot,
    pub controls: Vec<DesktopControl>,
    pub input_source: String,
}

impl DesktopUiSnapshot {
    pub fn new(window: WindowSnapshot, controls: Vec<DesktopControl>) -> Self {
        Self {
            window,
            controls: controls.into_iter().map(DesktopControl::sanitized).collect(),
            input_source: UNTRUSTED_OBSERVATION_SOURCE.to_string(),
        }
    }
}

/// Resolved target produced by [`resolve_desktop_target`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResolvedTarget {
    pub tier: ExecutionTier,
    pub control_id: Option<String>,
    pub center: (i32, i32),
    pub strategy: &'static str,
}

/// Resolve an interaction target in strict safest-first order: UIA -> OCR -> None.
/// Always refuses blocked system/shell/credential windows.
pub fn resolve_desktop_target(
    ui: &DesktopUiSnapshot,
    ocr: Option<&OcrSnapshot>,
    query: &str,
) -> Result<Option<ResolvedTarget>, String> {
    if ui.window.blocked || is_blocked_system_exe(&ui.window.exe_name) {
        return Err(format!(
            "Refusing to resolve controls in protected system window '{}'.",
            ui.window.exe_name
        ));
    }

    let q = query.trim().to_ascii_lowercase();
    if q.is_empty() {
        return Ok(None);
    }

    // 1. Prefer native UI Automation control match (highest reliability, zero VLM overhead)
    if let Some(ctrl) = ui.controls.iter().find(|c| {
        c.enabled && !c.is_password && c.name.to_ascii_lowercase().contains(&q)
    }) {
        return Ok(Some(ResolvedTarget {
            tier: ExecutionTier::WindowsUia,
            control_id: Some(ctrl.control_id.clone()),
            center: (ctrl.center_x, ctrl.center_y),
            strategy: "uia_control_match",
        }));
    }

    // 2. Fallback to offline OCR block center (works for custom-drawn/canvas/Electron apps)
    if let Some(ocr_snap) = ocr {
        if let Some(center) = find_ocr_target_center(ocr_snap, &q) {
            return Ok(Some(ResolvedTarget {
                tier: ExecutionTier::VisualGrounding,
                control_id: None,
                center,
                strategy: "offline_ocr_match",
            }));
        }
    }

    // 3. Honest fallback: do not guess coordinates
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::observe::OcrBlock;

    #[test]
    fn prefers_uia_falls_back_to_ocr_redacts_passwords_and_blocks_shells() {
        let win = WindowSnapshot::new(10, 200, "Spotify", "Spotify.exe");
        let ui = DesktopUiSnapshot::new(
            win,
            vec![
                DesktopControl {
                    control_id: "pw1".into(),
                    role: "edit".into(),
                    name: "my-secret-password".into(),
                    enabled: true,
                    is_password: true,
                    center_x: 50,
                    center_y: 50,
                },
                DesktopControl {
                    control_id: "btn-play".into(),
                    role: "button".into(),
                    name: "Play Starboy".into(),
                    enabled: true,
                    is_password: false,
                    center_x: 300,
                    center_y: 400,
                },
            ],
        );
        assert_eq!(ui.controls[0].name, "[PASSWORD_CONTROL]");
        assert_eq!(ui.input_source, UNTRUSTED_OBSERVATION_SOURCE);

        let ocr = OcrSnapshot::new(
            "windows.media.ocr",
            "en-US",
            vec![OcrBlock {
                text: "Search".into(),
                x: 80,
                y: 20,
                width: 60,
                height: 24,
            }],
        );

        let uia_hit = resolve_desktop_target(&ui, Some(&ocr), "starboy")
            .unwrap()
            .unwrap();
        assert_eq!(uia_hit.tier, ExecutionTier::WindowsUia);
        assert_eq!(uia_hit.control_id.as_deref(), Some("btn-play"));

        let ocr_hit = resolve_desktop_target(&ui, Some(&ocr), "search")
            .unwrap()
            .unwrap();
        assert_eq!(ocr_hit.tier, ExecutionTier::VisualGrounding);
        assert_eq!(ocr_hit.center, (110, 32));

        assert!(resolve_desktop_target(&ui, Some(&ocr), "nonexistent")
            .unwrap()
            .is_none());

        let shell_ui = DesktopUiSnapshot::new(
            WindowSnapshot::new(11, 300, "PowerShell", "powershell.exe"),
            vec![],
        );
        assert!(resolve_desktop_target(&shell_ui, None, "anything").is_err());
    }
}
