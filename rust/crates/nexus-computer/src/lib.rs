//! Provider-independent computer intelligence & safe action engine (Stage R6).
//!
//! Deliberately has ZERO dependency on `nexus-providers`, so switching between
//! local Ollama and cloud Gemini/OpenAI/Anthropic never requires rebuilding automation.
//!
//! Execution hierarchy (ordered safest → fallback):
//!   1. `OfficialApi`
//!   2. `BrowserDom`
//!   3. `WindowsUia`
//!   4. `VisualGrounding`
//!   5. `Coordinates`
//!
//! Prompt-injection invariant: ONLY `InputSource::UserTyped` (or explicitly approved
//! plans) may trigger actions. Text from web pages, emails, files, screenshots, or
//! model outputs (`UntrustedContent`) is always rejected.

pub mod browser;
pub mod desktop;
pub mod files;
pub mod input;
pub mod observe;
pub mod planner;
pub mod platform;
pub mod session;
#[cfg(windows)]
pub mod win32_input;
#[cfg(windows)]
pub mod win32_window;

pub use browser::{
    detect_human_verification_gate, validate_browser_url, BrowserAdapter, BrowserProfileConfig,
    BrowserTab, DomElement, HumanGateKind, PageSnapshot,
};
pub use desktop::{
    resolve_desktop_target, DesktopControl, DesktopUiSnapshot, ResolvedTarget,
};
pub use files::{
    execute_file_batch, resolve_non_conflicting_path, undo_file_moves, validate_safe_path,
    ExecutedFileOp, FileOpKind, PlannedFileOp,
};
pub use platform::{
    platform_support_matrix, HardwareCapabilityReport, PlatformAdapterStatus, TargetOs,
};
pub use input::{
    is_dangerous_hotkey, BoundTargetWindow, ControlledInputEngine, HeldInputTracker, InputBackend,
    InputCommand, InputRejected, MouseButton,
};
pub use observe::{
    find_ocr_target_center, is_blocked_system_exe, OcrBlock, OcrEngine, OcrSnapshot,
    ScreenObservation, WindowSnapshot, BLOCKED_SYSTEM_EXES, UNTRUSTED_OBSERVATION_SOURCE,
};
pub use planner::{execute_plan, PlanExecutionReport, PlanStep, StepReport, TaskPlan};
pub use session::{
    CapabilityProfile, ComputerAdapter, ComputerPrimitive, EmergencyStop, PrimitiveOutcome,
    TaskState, UnfamiliarAppSessionGate,
};
#[cfg(windows)]
pub use win32_input::{
    capture_foreground_window, is_desktop_unlocked, map_media_control_to_vk, poll_escape_pressed,
    primary_screen_size, scroll_horizontal, send_media_key, Win32InputBackend,
    VK_MEDIA_NEXT_TRACK, VK_MEDIA_PLAY_PAUSE, VK_MEDIA_PREV_TRACK, VK_VOLUME_MUTE,
};
#[cfg(windows)]
pub use win32_window::{
    cursor_position, desktop_info, dpi_scale_percent, list_open_windows, perform_window_action,
    virtual_desktop_bounds, DesktopInfo, VirtualDesktopBounds, WindowAction, WindowInfo,
};

use nexus_permissions::{PermissionDecision, PermissionEngine, PermissionLevel};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum ExecutionTier {
    OfficialApi = 1,
    BrowserDom = 2,
    WindowsUia = 3,
    VisualGrounding = 4,
    Coordinates = 5,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum InputSource {
    UserTyped,
    ApprovedPlan,
    UntrustedContent,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ActionKind {
    OpenUrl { url: String },
    OpenAllowlistedApp { app_id: String },
    MoveFile { from: String, to: String },
    DeleteFile { path: String },
    RawShellCommand { command: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActionProposal {
    pub kind: ActionKind,
    pub tier: ExecutionTier,
    pub input_source: InputSource,
    pub explicit_confirmation: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ActionAuditRecord {
    pub action_label: String,
    pub tier: ExecutionTier,
    pub verified: bool,
    pub undoable: bool,
    pub outcome: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ActionValidationError {
    UntrustedTriggerBlocked,
    RawShellBlocked,
    InsecureUrlBlocked,
    AppNotAllowlisted(String),
    PermissionDenied(String),
    ExplicitConfirmationRequired(String),
}

/// Default safe allowlisted desktop app IDs (mirrors Python Level 2 allowlist).
pub const ALLOWED_APP_IDS: &[&str] = &["chrome", "edge", "explorer", "notepad", "vscode", "calculator"];

/// Deterministically validate an action proposal before any execution occurs.
pub fn validate_action(
    permissions: &PermissionEngine,
    proposal: &ActionProposal,
) -> Result<(PermissionLevel, bool), ActionValidationError> {
    // 1. Prompt-injection gate: untrusted content NEVER triggers OS actions
    if proposal.input_source == InputSource::UntrustedContent {
        return Err(ActionValidationError::UntrustedTriggerBlocked);
    }

    // 2. Action-specific deterministic allowlist & safety checks
    let (capability, level, undoable) = match &proposal.kind {
        ActionKind::RawShellCommand { .. } => {
            return Err(ActionValidationError::RawShellBlocked);
        }
        ActionKind::OpenUrl { url } => {
            let clean = url.trim();
            if !clean.starts_with("https://") {
                return Err(ActionValidationError::InsecureUrlBlocked);
            }
            ("browser.open_url", PermissionLevel::ApprovedExecution, false)
        }
        ActionKind::OpenAllowlistedApp { app_id } => {
            let normalized = app_id.trim().to_ascii_lowercase();
            if !ALLOWED_APP_IDS.contains(&normalized.as_str()) {
                return Err(ActionValidationError::AppNotAllowlisted(normalized));
            }
            ("desktop.open_app", PermissionLevel::ApprovedExecution, false)
        }
        ActionKind::MoveFile { .. } => {
            ("files.move", PermissionLevel::ApprovedExecution, true)
        }
        ActionKind::DeleteFile { .. } => {
            ("files.delete", PermissionLevel::Sensitive, false)
        }
    };

    // 3. Deterministic 4-level permission check
    match permissions.check(capability, level, proposal.explicit_confirmation) {
        PermissionDecision::Allowed => Ok((level, undoable)),
        PermissionDecision::RequiresExplicitConfirmation { capability, .. } => {
            Err(ActionValidationError::ExplicitConfirmationRequired(capability))
        }
        PermissionDecision::Denied { reason } => {
            Err(ActionValidationError::PermissionDenied(reason))
        }
    }
}

/// Choose the safest preferred execution tier available for a task.
pub fn select_safest_tier(available: &[ExecutionTier]) -> Option<ExecutionTier> {
    available.iter().copied().min()
}

/// Complete an `observe → reason → validate → act → verify` execution step record.
pub fn execute_and_verify<F, V>(
    permissions: &PermissionEngine,
    proposal: &ActionProposal,
    label: &str,
    act: F,
    verify: V,
) -> Result<ActionAuditRecord, ActionValidationError>
where
    F: FnOnce() -> Result<(), String>,
    V: FnOnce() -> bool,
{
    let (_level, undoable) = validate_action(permissions, proposal)?;
    match act() {
        Ok(()) => {
            let verified = verify();
            Ok(ActionAuditRecord {
                action_label: label.to_string(),
                tier: proposal.tier,
                verified,
                undoable,
                outcome: if verified {
                    "executed_and_verified".to_string()
                } else {
                    "executed_verification_failed".to_string()
                },
            })
        }
        Err(err) => Ok(ActionAuditRecord {
            action_label: label.to_string(),
            tier: proposal.tier,
            verified: false,
            undoable: false,
            outcome: format!("failed: {err}"),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn configured_perms() -> PermissionEngine {
        let p = PermissionEngine::new();
        p.grant("browser.open_url", PermissionLevel::ApprovedExecution);
        p.grant("desktop.open_app", PermissionLevel::ApprovedExecution);
        p.grant("files.move", PermissionLevel::ApprovedExecution);
        p
    }

    #[test]
    fn blocks_prompt_injection_raw_shell_and_insecure_urls() {
        let perms = configured_perms();

        let injected = ActionProposal {
            kind: ActionKind::OpenAllowlistedApp { app_id: "chrome".into() },
            tier: ExecutionTier::OfficialApi,
            input_source: InputSource::UntrustedContent,
            explicit_confirmation: true,
        };
        assert_eq!(
            validate_action(&perms, &injected),
            Err(ActionValidationError::UntrustedTriggerBlocked)
        );

        let shell = ActionProposal {
            kind: ActionKind::RawShellCommand { command: "rm -rf /".into() },
            tier: ExecutionTier::OfficialApi,
            input_source: InputSource::UserTyped,
            explicit_confirmation: true,
        };
        assert_eq!(
            validate_action(&perms, &shell),
            Err(ActionValidationError::RawShellBlocked)
        );

        let http_url = ActionProposal {
            kind: ActionKind::OpenUrl { url: "http://example.com".into() },
            tier: ExecutionTier::BrowserDom,
            input_source: InputSource::UserTyped,
            explicit_confirmation: false,
        };
        assert_eq!(
            validate_action(&perms, &http_url),
            Err(ActionValidationError::InsecureUrlBlocked)
        );
    }

    #[test]
    fn enforces_allowlist_level4_confirmation_and_safest_tier() {
        let perms = configured_perms();

        let unknown_app = ActionProposal {
            kind: ActionKind::OpenAllowlistedApp { app_id: "eviltool".into() },
            tier: ExecutionTier::WindowsUia,
            input_source: InputSource::UserTyped,
            explicit_confirmation: false,
        };
        assert!(matches!(
            validate_action(&perms, &unknown_app),
            Err(ActionValidationError::AppNotAllowlisted(_))
        ));

        let delete_unconfirmed = ActionProposal {
            kind: ActionKind::DeleteFile { path: "temp.txt".into() },
            tier: ExecutionTier::OfficialApi,
            input_source: InputSource::UserTyped,
            explicit_confirmation: false,
        };
        assert!(matches!(
            validate_action(&perms, &delete_unconfirmed),
            Err(ActionValidationError::ExplicitConfirmationRequired(_))
        ));

        assert_eq!(
            select_safest_tier(&[
                ExecutionTier::Coordinates,
                ExecutionTier::WindowsUia,
                ExecutionTier::OfficialApi,
            ]),
            Some(ExecutionTier::OfficialApi)
        );
    }

    #[test]
    fn observe_validate_act_verify_marks_move_undoable() {
        let perms = configured_perms();
        let proposal = ActionProposal {
            kind: ActionKind::MoveFile {
                from: "a.txt".into(),
                to: "docs/a.txt".into(),
            },
            tier: ExecutionTier::OfficialApi,
            input_source: InputSource::ApprovedPlan,
            explicit_confirmation: false,
        };
        let rec = execute_and_verify(&perms, &proposal, "Move a.txt", || Ok(()), || true).unwrap();
        assert!(rec.verified);
        assert!(rec.undoable);
        assert_eq!(rec.outcome, "executed_and_verified");
    }
}
