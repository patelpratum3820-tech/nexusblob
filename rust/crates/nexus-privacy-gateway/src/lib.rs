//! NEXUS Privacy Gateway — mandatory 6-stage outbound boundary (Stage R3).
//!
//! Every data flow from personal connectors (Gmail, Calendar, Screen, Files)
//! to ANY AI provider (local or cloud) must pass through [`PrivacyGateway::inspect`].
//!
//! **Compile-time barrier:** [`ApprovedPayload`] has a private constructor —
//! downstream AI providers accept only `ApprovedPayload`, making accidental
//! bypasses unrepresentable inside safe Rust code.

use nexus_core::scrubber::redact_secrets;
use nexus_core::security::{constant_time_token_eq, generate_ephemeral_token};
use nexus_permissions::{PermissionDecision, PermissionEngine, PermissionLevel};
use serde::{Deserialize, Serialize};
use std::collections::hash_map::DefaultHasher;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::Mutex;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum DataSource {
    GeneralChat,
    Gmail,
    Calendar,
    ScreenCapture,
    LocalFiles,
    AndroidNotification,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DestinationKind {
    LocalLoopback,
    CloudExternal,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SourcePrivacyPolicy {
    /// Never transmit this source to any external cloud AI provider.
    LocalOnly,
    /// Require a one-time explicit approval token bound to the redacted payload hash.
    AskBeforeCloud,
    /// Allow cloud transmission only after minimization & secret redaction.
    AllowRedactedCloud,
}

#[derive(Debug, Clone)]
pub struct OutboundRequest {
    pub source: DataSource,
    pub capability: String,
    pub destination: DestinationKind,
    pub provider_id: String,
    pub model_id: String,
    pub raw_content: String,
    pub max_chars: usize,
    pub approval_token: Option<String>,
}

/// Sealed payload produced exclusively by [`PrivacyGateway::inspect`].
#[derive(Debug, Clone)]
pub struct ApprovedPayload {
    source: DataSource,
    destination: DestinationKind,
    provider_id: String,
    model_id: String,
    sanitized_content: String,
    payload_hash: String,
    redacted: bool,
    truncated: bool,
}

impl ApprovedPayload {
    pub fn source(&self) -> DataSource {
        self.source
    }
    pub fn destination(&self) -> DestinationKind {
        self.destination
    }
    pub fn provider_id(&self) -> &str {
        &self.provider_id
    }
    pub fn model_id(&self) -> &str {
        &self.model_id
    }
    pub fn sanitized_content(&self) -> &str {
        &self.sanitized_content
    }
    pub fn payload_hash(&self) -> &str {
        &self.payload_hash
    }
    pub fn was_redacted(&self) -> bool {
        self.redacted
    }
    pub fn was_truncated(&self) -> bool {
        self.truncated
    }
}

/// Short-lived single-use cloud approval token bound to provider, model, and payload hash.
#[derive(Debug, Clone)]
struct CloudApprovalRecord {
    token: String,
    provider_id: String,
    model_id: String,
    payload_hash: String,
    expires_at: Instant,
    consumed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GatewayError {
    PermissionDenied(String),
    LocalOnlyBlocked { source: DataSource },
    CloudApprovalRequired {
        provider_id: String,
        model_id: String,
        payload_hash: String,
        redacted_preview: String,
        byte_len: usize,
    },
    InvalidApprovalToken,
}

/// Deterministic payload hash (used solely for in-memory token binding).
pub fn compute_payload_hash(provider_id: &str, model_id: &str, content: &str) -> String {
    let mut h = DefaultHasher::new();
    provider_id.hash(&mut h);
    model_id.hash(&mut h);
    content.hash(&mut h);
    format!("{:016x}", h.finish())
}

fn minimize_content(input: &str, max_chars: usize) -> (String, bool) {
    if max_chars == 0 || input.chars().count() <= max_chars {
        return (input.to_string(), false);
    }
    let truncated: String = input.chars().take(max_chars).collect();
    (format!("{truncated}\n[TRUNCATED_BY_PRIVACY_GATEWAY]"), true)
}

pub struct PrivacyGateway {
    policies: Mutex<HashMap<DataSource, SourcePrivacyPolicy>>,
    approvals: Mutex<HashMap<String, CloudApprovalRecord>>,
}

impl Default for PrivacyGateway {
    fn default() -> Self {
        Self::new()
    }
}

impl PrivacyGateway {
    /// Initialize with strict **local-first** defaults:
    /// - Screen captures: `LocalOnly`
    /// - Gmail / Calendar / Files / Android notifications: `AskBeforeCloud`
    /// - General chat: `AllowRedactedCloud`
    pub fn new() -> Self {
        let mut defaults = HashMap::new();
        defaults.insert(DataSource::ScreenCapture, SourcePrivacyPolicy::LocalOnly);
        defaults.insert(DataSource::Gmail, SourcePrivacyPolicy::AskBeforeCloud);
        defaults.insert(DataSource::Calendar, SourcePrivacyPolicy::AskBeforeCloud);
        defaults.insert(DataSource::LocalFiles, SourcePrivacyPolicy::AskBeforeCloud);
        defaults.insert(
            DataSource::AndroidNotification,
            SourcePrivacyPolicy::AskBeforeCloud,
        );
        defaults.insert(DataSource::GeneralChat, SourcePrivacyPolicy::AllowRedactedCloud);

        Self {
            policies: Mutex::new(defaults),
            approvals: Mutex::new(HashMap::new()),
        }
    }

    pub fn set_policy(&self, source: DataSource, policy: SourcePrivacyPolicy) {
        self.policies
            .lock()
            .expect("policies mutex poisoned")
            .insert(source, policy);
    }

    pub fn policy_for(&self, source: DataSource) -> SourcePrivacyPolicy {
        self.policies
            .lock()
            .expect("policies mutex poisoned")
            .get(&source)
            .copied()
            .unwrap_or(SourcePrivacyPolicy::LocalOnly)
    }

    /// Issue a short-lived one-time approval token bound strictly to `(provider, model, payload_hash)`.
    pub fn issue_cloud_approval(
        &self,
        provider_id: &str,
        model_id: &str,
        payload_hash: &str,
        ttl: Duration,
    ) -> String {
        let token = generate_ephemeral_token();
        let rec = CloudApprovalRecord {
            token: token.clone(),
            provider_id: provider_id.to_string(),
            model_id: model_id.to_string(),
            payload_hash: payload_hash.to_string(),
            expires_at: Instant::now() + ttl,
            consumed: false,
        };
        self.approvals
            .lock()
            .expect("approvals mutex poisoned")
            .insert(payload_hash.to_string(), rec);
        token
    }

    fn consume_approval(&self, req: &OutboundRequest, payload_hash: &str, token: &str) -> bool {
        let mut map = self.approvals.lock().expect("approvals mutex poisoned");
        let Some(rec) = map.get_mut(payload_hash) else {
            return false;
        };
        if rec.consumed || Instant::now() > rec.expires_at {
            return false;
        }
        if rec.provider_id != req.provider_id
            || rec.model_id != req.model_id
            || rec.payload_hash != payload_hash
        {
            return false;
        }
        if !constant_time_token_eq(token, &rec.token) {
            return false;
        }
        rec.consumed = true;
        true
    }

    /// Execute all 6 deterministic Privacy Gateway checks and return a sealed [`ApprovedPayload`].
    pub fn inspect(
        &self,
        permissions: &PermissionEngine,
        req: OutboundRequest,
    ) -> Result<ApprovedPayload, GatewayError> {
        // 1. Permission validation (deterministic Level 1 read minimum)
        match permissions.check(&req.capability, PermissionLevel::Read, false) {
            PermissionDecision::Allowed => {}
            PermissionDecision::RequiresExplicitConfirmation { capability, .. } => {
                return Err(GatewayError::PermissionDenied(format!(
                    "Explicit confirmation required for '{capability}'."
                )));
            }
            PermissionDecision::Denied { reason } => {
                return Err(GatewayError::PermissionDenied(reason));
            }
        }

        // 2. Data minimization
        let (minimized, truncated) = minimize_content(&req.raw_content, req.max_chars);

        // 3. Sensitive-data detection & redaction
        let sanitized = redact_secrets(&minimized);
        let redacted = sanitized != minimized;

        // 4. Payload hash for binding disclosures & one-time approvals
        let payload_hash = compute_payload_hash(&req.provider_id, &req.model_id, &sanitized);

        // 5 & 6. Destination validation + Cloud transmission approval
        if req.destination == DestinationKind::CloudExternal {
            match self.policy_for(req.source) {
                SourcePrivacyPolicy::LocalOnly => {
                    return Err(GatewayError::LocalOnlyBlocked { source: req.source });
                }
                SourcePrivacyPolicy::AskBeforeCloud => match req.approval_token.as_deref() {
                    Some(tok) if self.consume_approval(&req, &payload_hash, tok) => {}
                    Some(_) => return Err(GatewayError::InvalidApprovalToken),
                    None => {
                        let preview: String = sanitized.chars().take(180).collect();
                        return Err(GatewayError::CloudApprovalRequired {
                            provider_id: req.provider_id,
                            model_id: req.model_id,
                            payload_hash,
                            redacted_preview: preview,
                            byte_len: sanitized.len(),
                        });
                    }
                },
                SourcePrivacyPolicy::AllowRedactedCloud => {}
            }
        }

        Ok(ApprovedPayload {
            source: req.source,
            destination: req.destination,
            provider_id: req.provider_id,
            model_id: req.model_id,
            sanitized_content: sanitized,
            payload_hash,
            redacted,
            truncated,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn perms_with(cap: &str) -> PermissionEngine {
        let p = PermissionEngine::new();
        p.grant(cap, PermissionLevel::Read);
        p
    }

    #[test]
    fn screen_capture_is_local_only_by_default() {
        let gw = PrivacyGateway::new();
        let perms = perms_with("screen.capture");

        let cloud_err = gw.inspect(
            &perms,
            OutboundRequest {
                source: DataSource::ScreenCapture,
                capability: "screen.capture".into(),
                destination: DestinationKind::CloudExternal,
                provider_id: "gemini".into(),
                model_id: "gemini-2.5-flash".into(),
                raw_content: "screen pixels summary".into(),
                max_chars: 500,
                approval_token: None,
            },
        );
        assert!(matches!(
            cloud_err,
            Err(GatewayError::LocalOnlyBlocked { source: DataSource::ScreenCapture })
        ));

        let local_ok = gw.inspect(
            &perms,
            OutboundRequest {
                source: DataSource::ScreenCapture,
                capability: "screen.capture".into(),
                destination: DestinationKind::LocalLoopback,
                provider_id: "ollama".into(),
                model_id: "moondream:latest".into(),
                raw_content: "screen pixels summary".into(),
                max_chars: 500,
                approval_token: None,
            },
        );
        assert!(local_ok.is_ok());
    }

    #[test]
    fn gmail_cloud_requires_single_use_hash_bound_approval_and_redacts_secrets() {
        let gw = PrivacyGateway::new();
        let perms = perms_with("gmail.read");
        let secret = "ghp_1234567890abcdefghij1234";
        let email = format!("Internship offer. Token: {secret}");

        // First call without approval returns disclosure + payload_hash
        let first = gw.inspect(
            &perms,
            OutboundRequest {
                source: DataSource::Gmail,
                capability: "gmail.read".into(),
                destination: DestinationKind::CloudExternal,
                provider_id: "gemini".into(),
                model_id: "gemini-2.5-flash".into(),
                raw_content: email.clone(),
                max_chars: 500,
                approval_token: None,
            },
        );

        let (payload_hash, preview) = match first {
            Err(GatewayError::CloudApprovalRequired {
                payload_hash,
                redacted_preview,
                ..
            }) => (payload_hash, redacted_preview),
            other => panic!("expected CloudApprovalRequired, got {other:?}"),
        };
        assert!(!preview.contains(secret), "Disclosure preview must redact secrets");

        // Issue one-time token bound to that exact redacted payload hash
        let tok = gw.issue_cloud_approval("gemini", "gemini-2.5-flash", &payload_hash, Duration::from_secs(60));

        // Approved call succeeds and keeps secret redacted
        let ok = gw
            .inspect(
                &perms,
                OutboundRequest {
                    source: DataSource::Gmail,
                    capability: "gmail.read".into(),
                    destination: DestinationKind::CloudExternal,
                    provider_id: "gemini".into(),
                    model_id: "gemini-2.5-flash".into(),
                    raw_content: email.clone(),
                    max_chars: 500,
                    approval_token: Some(tok.clone()),
                },
            )
            .expect("approved payload");
        assert!(ok.was_redacted());
        assert!(!ok.sanitized_content().contains(secret));

        // Reusing the same one-time token MUST fail
        let reuse = gw.inspect(
            &perms,
            OutboundRequest {
                source: DataSource::Gmail,
                capability: "gmail.read".into(),
                destination: DestinationKind::CloudExternal,
                provider_id: "gemini".into(),
                model_id: "gemini-2.5-flash".into(),
                raw_content: email,
                max_chars: 500,
                approval_token: Some(tok),
            },
        );
        assert!(matches!(reuse, Err(GatewayError::InvalidApprovalToken)));
    }
}
