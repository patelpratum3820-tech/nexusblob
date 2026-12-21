//! Deterministic secret scrubber safety net (Stage R1).
//!
//! Ports `backend/app/core/scrubber.py` rules to Rust.
//! This is a **safety net, not a security guarantee**: recognizable credential
//! patterns are blocked or redacted before writing to memory or logs.

use regex::Regex;
use std::fmt;
use std::sync::OnceLock;

/// Error raised when text matches a recognizable secret pattern.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SecretDetectedError {
    pub category: &'static str,
}

impl fmt::Display for SecretDetectedError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "Blocked by secret scrubber safety net: potential {} detected. Credentials and private keys must not be saved into ordinary memory.",
            self.category
        )
    }
}

impl std::error::Error for SecretDetectedError {}

struct SecretRule {
    category: &'static str,
    regex: Regex,
}

fn rules() -> &'static [SecretRule] {
    static RULES: OnceLock<Vec<SecretRule>> = OnceLock::new();
    RULES.get_or_init(|| {
        vec![
            SecretRule {
                category: "private key block",
                regex: Regex::new(r"-----BEGIN (?:[A-Z0-9 ]+ )?PRIVATE KEY-----").unwrap(),
            },
            SecretRule {
                category: "GitHub personal/OAuth token",
                regex: Regex::new(r"\b(?:ghp|gho|ghu|ghs|ghr)_[A-Za-z0-9]{20,}\b").unwrap(),
            },
            SecretRule {
                category: "GitHub fine-grained token",
                regex: Regex::new(r"\bgithub_pat_[A-Za-z0-9_]{20,}\b").unwrap(),
            },
            SecretRule {
                category: "OpenAI/Anthropic/Stripe API key",
                regex: Regex::new(r"\b(?:sk-(?:proj-|ant-|live-)|rk_live_)[A-Za-z0-9_-]{16,}\b")
                    .unwrap(),
            },
            SecretRule {
                category: "secret API key (sk-...)",
                regex: Regex::new(r"\bsk-[A-Za-z0-9]{24,}\b").unwrap(),
            },
            SecretRule {
                category: "AWS access key ID",
                regex: Regex::new(r"\b(?:AKIA|ASIA)[0-9A-Z]{16}\b").unwrap(),
            },
            SecretRule {
                category: "Google API key",
                regex: Regex::new(r"\bAIza[0-9A-Za-z_-]{30,}\b").unwrap(),
            },
            SecretRule {
                category: "Slack token",
                regex: Regex::new(r"\bxox[baprs]-[0-9A-Za-z-]{10,}\b").unwrap(),
            },
            SecretRule {
                category: "JWT token",
                regex: Regex::new(
                    r"\beyJ[A-Za-z0-9_-]{10,}\.eyJ[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{10,}\b",
                )
                .unwrap(),
            },
            SecretRule {
                category: "Bearer authorization token",
                regex: Regex::new(r"(?i)\bBearer\s+[A-Za-z0-9._~+/=-]{20,}\b").unwrap(),
            },
            SecretRule {
                category: "URL with embedded credentials",
                regex: Regex::new(
                    r"(?i)\b(?:https?|postgres(?:ql)?|mysql|mongodb(?:\+srv)?|redis|amqp|ftp)://[^:\s/@]+:[^@\s]{4,}@[^\s/]+",
                )
                .unwrap(),
            },
            SecretRule {
                category: "explicit credential assignment",
                regex: Regex::new(
                    r#"(?i)\b(?:password|passwd|api_secret|client_secret|access_token|secret_key|app_password)\b\s*[:=]\s*['"]?[^\s'"]{8,}['"]?"#,
                )
                .unwrap(),
            },
        ]
    })
}

/// Return a safe secret category name if text matches a common secret pattern.
pub fn scan_for_secret(text: &str) -> Option<&'static str> {
    if text.is_empty() {
        return None;
    }
    rules()
        .iter()
        .find(|rule| rule.regex.is_match(text))
        .map(|rule| rule.category)
}

/// Ensure none of the provided fields contain recognizable secrets.
pub fn assert_no_secrets(fields: &[&str]) -> Result<(), SecretDetectedError> {
    for field in fields {
        if let Some(category) = scan_for_secret(field) {
            return Err(SecretDetectedError { category });
        }
    }
    Ok(())
}

/// Redact recognizable secret patterns without echoing raw credential values.
pub fn redact_secrets(text: &str) -> String {
    if text.is_empty() {
        return String::new();
    }
    let mut cleaned = text.to_string();
    for rule in rules() {
        let replacement = format!("[REDACTED:{}]", rule.category);
        cleaned = rule.regex.replace_all(&cleaned, replacement.as_str()).into_owned();
    }
    cleaned
}
