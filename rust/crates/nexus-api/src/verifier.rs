//! Phase 1 — Post-action verification & safe feedback-signal handling.
//!
//! Confirms that desktop actions (open app, close app, navigation) actually
//! changed window state before claiming success. Uses OCR only as a fallback
//! when window-state verification is inconclusive, and never blindly repeats
//! potentially destructive actions.

use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VerificationMethod {
    WindowState,
    OcrFallback,
    Unverified,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VerificationResult {
    pub verified: bool,
    pub method: VerificationMethod,
    pub detail: String,
    pub elapsed_ms: u64,
    pub matched_window_title: Option<String>,
}

/// Detect when the user says "no, you didn't" / "still open" / "didn't work".
/// Treated strictly as a **correction/re-check signal**, never proof by itself
/// and never authorization to repeat a destructive action.
pub fn is_negative_feedback_signal(raw: &str) -> bool {
    let low = raw.trim().to_ascii_lowercase();
    for phrase in [
        "no you didn't",
        "no, you didn't",
        "you didn't do it",
        "didnt do it",
        "didn't work",
        "did not work",
        "not closed",
        "still open",
        "not open",
        "didn't open",
        "did not open",
        "it's still there",
        "check screen",
        "check the screen",
        "look at my screen",
    ] {
        if low.contains(phrase) {
            return true;
        }
    }
    false
}

/// Determine whether an action is safe to auto-verify/re-check vs destructive
/// (never blindly repeated).
pub fn is_destructive_action(action: &str) -> bool {
    matches!(
        action.trim().to_ascii_lowercase().as_str(),
        "delete_file" | "move_file" | "rename_file" | "overwrite_file" | "send_email" | "install"
    )
}

#[cfg(windows)]
fn find_matching_window(exe_hints: &[&str], title_hints: &[&str]) -> Option<String> {
    let windows = nexus_computer::list_open_windows();
    for w in windows {
        if w.is_blocked {
            continue;
        }
        let exe_l = w.exe_name.to_ascii_lowercase();
        let title_l = w.title.to_ascii_lowercase();
        if exe_hints.iter().any(|e| exe_l == e.to_ascii_lowercase())
            || title_hints
                .iter()
                .any(|t| !t.is_empty() && title_l.contains(&t.to_ascii_lowercase()))
        {
            return Some(w.title);
        }
    }
    None
}

#[cfg(not(windows))]
fn find_matching_window(_exe_hints: &[&str], _title_hints: &[&str]) -> Option<String> {
    None
}

/// Wait up to `timeout` (bounded polling) to verify that an app window opened.
pub async fn verify_window_opened(
    exe_hints: &[&str],
    title_hints: &[&str],
    timeout: Duration,
) -> VerificationResult {
    let start = Instant::now();
    loop {
        if let Some(title) = find_matching_window(exe_hints, title_hints) {
            return VerificationResult {
                verified: true,
                method: VerificationMethod::WindowState,
                detail: format!("Verified window opened: \"{title}\"."),
                elapsed_ms: start.elapsed().as_millis() as u64,
                matched_window_title: Some(title),
            };
        }
        if start.elapsed() >= timeout {
            break;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    VerificationResult {
        verified: false,
        method: VerificationMethod::WindowState,
        detail: "Window did not appear before timeout.".to_string(),
        elapsed_ms: start.elapsed().as_millis() as u64,
        matched_window_title: None,
    }
}

/// Wait up to `timeout` (bounded polling) to verify that an app window closed.
pub async fn verify_window_closed(
    exe_hints: &[&str],
    title_hints: &[&str],
    timeout: Duration,
) -> VerificationResult {
    let start = Instant::now();
    loop {
        if find_matching_window(exe_hints, title_hints).is_none() {
            return VerificationResult {
                verified: true,
                method: VerificationMethod::WindowState,
                detail: "Verified window is no longer open.".to_string(),
                elapsed_ms: start.elapsed().as_millis() as u64,
                matched_window_title: None,
            };
        }
        if start.elapsed() >= timeout {
            break;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    let remaining = find_matching_window(exe_hints, title_hints);
    VerificationResult {
        verified: false,
        method: VerificationMethod::WindowState,
        detail: match &remaining {
            Some(t) => format!("Window is still open: \"{t}\"."),
            None => "Window close could not be verified.".to_string(),
        },
        elapsed_ms: start.elapsed().as_millis() as u64,
        matched_window_title: remaining,
    }
}

/// OCR fallback used ONLY when normal window-state verification is inconclusive
/// or when the user asks NexusBlob to re-check the screen.
pub async fn verify_screen_contains_ocr(expected_hint: &str) -> VerificationResult {
    let start = Instant::now();
    let needle = expected_hint.trim().to_ascii_lowercase();
    if needle.is_empty() {
        return VerificationResult {
            verified: false,
            method: VerificationMethod::Unverified,
            detail: "No OCR verification hint provided.".to_string(),
            elapsed_ms: 0,
            matched_window_title: None,
        };
    }
    let res = tokio::task::spawn_blocking(crate::ocr_win::observe_primary_screen).await;
    match res {
        Ok(ocr) if ocr.ok => {
            let joined = ocr
                .boxes
                .iter()
                .map(|b| b.text.as_str())
                .collect::<Vec<_>>()
                .join(" ")
                .to_ascii_lowercase();
            let found = joined.contains(&needle);
            VerificationResult {
                verified: found,
                method: VerificationMethod::OcrFallback,
                detail: if found {
                    format!("OCR confirmed \"{expected_hint}\" is visible on screen.")
                } else {
                    format!("OCR did not see \"{expected_hint}\" on screen.")
                },
                elapsed_ms: start.elapsed().as_millis() as u64,
                matched_window_title: None,
            }
        }
        Ok(ocr) => VerificationResult {
            verified: false,
            method: VerificationMethod::OcrFallback,
            detail: ocr
                .error
                .unwrap_or_else(|| "OCR observation failed.".to_string()),
            elapsed_ms: start.elapsed().as_millis() as u64,
            matched_window_title: None,
        },
        Err(e) => VerificationResult {
            verified: false,
            method: VerificationMethod::OcrFallback,
            detail: format!("OCR task join error: {e}"),
            elapsed_ms: start.elapsed().as_millis() as u64,
            matched_window_title: None,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_negative_feedback_signals() {
        assert!(is_negative_feedback_signal("no you didn't close it"));
        assert!(is_negative_feedback_signal("Notepad is still open"));
        assert!(is_negative_feedback_signal("check the screen please"));
        assert!(!is_negative_feedback_signal("open spotify"));
        assert!(!is_negative_feedback_signal("what is rust"));
    }

    #[test]
    fn marks_destructive_actions_never_blindly_retried() {
        assert!(is_destructive_action("delete_file"));
        assert!(is_destructive_action("send_email"));
        assert!(!is_destructive_action("open_app"));
        assert!(!is_destructive_action("open_url"));
    }
}
