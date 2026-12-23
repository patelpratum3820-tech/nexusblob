//! Phase 4 Universal Browser Automation (Playwright isolated per-user profile contract).
//!
//! Works across ANY legitimate website or SPA (not limited to YouTube/Google/GitHub):
//! - Uses an isolated per-user browser profile directory (never hijacks personal cookies).
//! - Allows `https://` navigation only (blocks `javascript:`, `file://`, `data:`, `http://`).
//! - Permanently tags DOM/accessibility snapshots as untrusted (`screen_observation`).
//! - **Mandatory human-in-the-loop pause:** detects login, MFA/2FA, and CAPTCHA/anti-bot
//!   screens and pauses cleanly for user participation — never attempts to bypass.

use crate::observe::UNTRUSTED_OBSERVATION_SOURCE;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Isolated per-user Playwright browser configuration (no hardcoded usernames or paths).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BrowserProfileConfig {
    pub profile_dir: PathBuf,
    pub headless: bool,
    pub max_tabs: usize,
}

impl BrowserProfileConfig {
    /// Construct an isolated profile rooted under the active user's app-data directory.
    pub fn for_user_data_dir(user_data_dir: impl Into<PathBuf>) -> Self {
        Self {
            profile_dir: user_data_dir.into().join("browser_profile"),
            headless: false, // Visible by default so users can handle login/MFA/CAPTCHA directly
            max_tabs: 8,
        }
    }
}

/// Strictly permit `https://` URLs only for general browser navigation.
pub fn validate_browser_url(url: &str) -> Result<String, String> {
    let clean = url.trim();
    if clean.is_empty() {
        return Err("URL cannot be empty.".to_string());
    }
    if !clean.to_ascii_lowercase().starts_with("https://") {
        return Err(
            "Only HTTPS URLs (https://...) are permitted for browser automation.".to_string(),
        );
    }
    Ok(clean.to_string())
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BrowserTab {
    pub tab_id: String,
    pub url: String,
    pub title: String,
    pub active: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DomElement {
    pub element_id: String,
    pub role: String,
    pub label: String,
    pub enabled: bool,
    pub is_password_input: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PageSnapshot {
    pub tab: BrowserTab,
    pub elements: Vec<DomElement>,
    pub input_source: String,
}

impl PageSnapshot {
    pub fn new(tab: BrowserTab, elements: Vec<DomElement>) -> Self {
        // Redact labels of password fields defensively.
        let safe_elements = elements
            .into_iter()
            .map(|mut el| {
                if el.is_password_input {
                    el.label = "[PASSWORD_FIELD]".to_string();
                }
                el
            })
            .collect();
        Self {
            tab,
            elements: safe_elements,
            input_source: UNTRUSTED_OBSERVATION_SOURCE.to_string(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum HumanGateKind {
    LoginRequired,
    MfaRequired,
    CaptchaOrAntiBot,
}

/// Detect screens that require direct user participation — NEVER bypass.
pub fn detect_human_verification_gate(snapshot: &PageSnapshot) -> Option<HumanGateKind> {
    let title = snapshot.tab.title.to_ascii_lowercase();
    let combined_labels = snapshot
        .elements
        .iter()
        .map(|e| e.label.to_ascii_lowercase())
        .collect::<Vec<_>>()
        .join(" ");

    let hay = format!("{title} {combined_labels}");
    if hay.contains("captcha")
        || hay.contains("recaptcha")
        || hay.contains("hcaptcha")
        || hay.contains("verify you are human")
        || hay.contains("cloudflare")
    {
        return Some(HumanGateKind::CaptchaOrAntiBot);
    }
    if hay.contains("two-factor")
        || hay.contains("2fa")
        || hay.contains("one-time code")
        || hay.contains("verification code")
        || hay.contains("authenticator")
    {
        return Some(HumanGateKind::MfaRequired);
    }
    if snapshot.elements.iter().any(|e| e.is_password_input)
        || hay.contains("sign in")
        || hay.contains("log in")
    {
        return Some(HumanGateKind::LoginRequired);
    }
    None
}

/// Provider- & runtime-independent browser automation adapter (implemented by Playwright runner).
pub trait BrowserAdapter: Send + Sync {
    fn navigate(&self, tab_id: &str, https_url: &str) -> Result<PageSnapshot, String>;
    fn click_element(&self, tab_id: &str, element_id: &str) -> Result<PageSnapshot, String>;
    fn fill_input(&self, tab_id: &str, element_id: &str, text: &str) -> Result<PageSnapshot, String>;
    fn list_tabs(&self) -> Result<Vec<BrowserTab>, String>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_https_urls_and_builds_isolated_user_profile() {
        let cfg = BrowserProfileConfig::for_user_data_dir("C:/Users/Alice/AppData/Roaming/NexusBlob");
        assert!(cfg.profile_dir.ends_with("browser_profile"));
        assert!(!cfg.headless);

        assert!(validate_browser_url("https://example.org/app").is_ok());
        assert!(validate_browser_url("http://insecure.example.org").is_err());
        assert!(validate_browser_url("javascript:alert(1)").is_err());
        assert!(validate_browser_url("file:///C:/Windows/win.ini").is_err());
    }

    #[test]
    fn redacts_password_fields_tags_untrusted_and_pauses_for_human_gates() {
        let tab = BrowserTab {
            tab_id: "t1".into(),
            url: "https://example.org/login".into(),
            title: "Sign in to Workspace".into(),
            active: true,
        };
        let snap = PageSnapshot::new(
            tab.clone(),
            vec![DomElement {
                element_id: "pw".into(),
                role: "textbox".into(),
                label: "secret-hint".into(),
                enabled: true,
                is_password_input: true,
            }],
        );
        assert_eq!(snap.input_source, UNTRUSTED_OBSERVATION_SOURCE);
        assert_eq!(snap.elements[0].label, "[PASSWORD_FIELD]");
        assert_eq!(
            detect_human_verification_gate(&snap),
            Some(HumanGateKind::LoginRequired)
        );

        let captcha_snap = PageSnapshot::new(
            BrowserTab {
                title: "Verify you are human".into(),
                ..tab.clone()
            },
            vec![],
        );
        assert_eq!(
            detect_human_verification_gate(&captcha_snap),
            Some(HumanGateKind::CaptchaOrAntiBot)
        );

        let mfa_snap = PageSnapshot::new(
            BrowserTab {
                title: "Enter 2FA verification code".into(),
                ..tab
            },
            vec![],
        );
        assert_eq!(
            detect_human_verification_gate(&mfa_snap),
            Some(HumanGateKind::MfaRequired)
        );
    }
}
