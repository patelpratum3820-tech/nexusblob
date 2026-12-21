//! Deterministic 4-level permission engine for NexusBlob (Stage R3).
//!
//! Levels:
//! - Level 1 (`Read`): read approved local/connected resources.
//! - Level 2 (`Prepare`): prepare drafts, previews, and proposed plans.
//! - Level 3 (`ApprovedExecution`): execute reversible allowlisted actions under rules.
//! - Level 4 (`Sensitive`): ALWAYS requires explicit per-action confirmation
//!   (e.g., send email, delete files, cloud upload of screenshots, shell commands).
//!
//! Enforced strictly by Rust code — LLM outputs can never grant or escalate permissions.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Mutex;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum PermissionLevel {
    Read = 1,
    Prepare = 2,
    ApprovedExecution = 3,
    Sensitive = 4,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AuditEntry {
    pub capability: String,
    pub requested_level: PermissionLevel,
    pub allowed: bool,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PermissionDecision {
    Allowed,
    RequiresExplicitConfirmation { capability: String, level: PermissionLevel },
    Denied { reason: String },
}

/// Deterministic permission registry with revocation and bounded audit logging.
pub struct PermissionEngine {
    /// Maximum standing grant per capability (never bypasses Level 4 confirmation).
    grants: Mutex<HashMap<String, PermissionLevel>>,
    audit_log: Mutex<Vec<AuditEntry>>,
    max_audit_entries: usize,
}

impl Default for PermissionEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl PermissionEngine {
    pub fn new() -> Self {
        Self {
            grants: Mutex::new(HashMap::new()),
            audit_log: Mutex::new(Vec::new()),
            max_audit_entries: 500,
        }
    }

    /// Grant standing permission up to `level` for `capability`.
    /// Level 4 (`Sensitive`) grants are clamped to `ApprovedExecution` so sensitive
    /// operations always require explicit per-action confirmation.
    pub fn grant(&self, capability: &str, level: PermissionLevel) {
        let clamped = if level == PermissionLevel::Sensitive {
            PermissionLevel::ApprovedExecution
        } else {
            level
        };
        self.grants
            .lock()
            .expect("grants mutex poisoned")
            .insert(capability.trim().to_ascii_lowercase(), clamped);
    }

    /// Immediately revoke all standing permissions for `capability`.
    pub fn revoke(&self, capability: &str) {
        self.grants
            .lock()
            .expect("grants mutex poisoned")
            .remove(&capability.trim().to_ascii_lowercase());
    }

    /// Evaluate whether `capability` at `required_level` may proceed.
    pub fn check(
        &self,
        capability: &str,
        required_level: PermissionLevel,
        explicit_user_confirmation: bool,
    ) -> PermissionDecision {
        let key = capability.trim().to_ascii_lowercase();

        let decision = if required_level == PermissionLevel::Sensitive {
            if explicit_user_confirmation {
                PermissionDecision::Allowed
            } else {
                PermissionDecision::RequiresExplicitConfirmation {
                    capability: key.clone(),
                    level: required_level,
                }
            }
        } else {
            let granted = self
                .grants
                .lock()
                .expect("grants mutex poisoned")
                .get(&key)
                .copied();
            match granted {
                Some(g) if g >= required_level => PermissionDecision::Allowed,
                Some(_) => PermissionDecision::Denied {
                    reason: format!(
                        "Permission '{}' granted below required level {:?}.",
                        key, required_level
                    ),
                },
                None => PermissionDecision::Denied {
                    reason: format!("Permission '{}' has not been granted.", key),
                },
            }
        };

        let (allowed, reason) = match &decision {
            PermissionDecision::Allowed => (true, "allowed".to_string()),
            PermissionDecision::RequiresExplicitConfirmation { .. } => {
                (false, "explicit confirmation required".to_string())
            }
            PermissionDecision::Denied { reason } => (false, reason.clone()),
        };

        let mut log = self.audit_log.lock().expect("audit_log mutex poisoned");
        if log.len() >= self.max_audit_entries {
            log.remove(0);
        }
        log.push(AuditEntry {
            capability: key,
            requested_level: required_level,
            allowed,
            reason,
        });

        decision
    }

    pub fn audit_snapshot(&self) -> Vec<AuditEntry> {
        self.audit_log.lock().expect("audit_log mutex poisoned").clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enforces_four_level_permissions_and_revocation() {
        let engine = PermissionEngine::new();

        // Denied by default
        assert!(matches!(
            engine.check("calendar.read", PermissionLevel::Read, false),
            PermissionDecision::Denied { .. }
        ));

        engine.grant("calendar.read", PermissionLevel::Read);
        assert_eq!(
            engine.check("calendar.read", PermissionLevel::Read, false),
            PermissionDecision::Allowed
        );
        assert!(matches!(
            engine.check("calendar.read", PermissionLevel::ApprovedExecution, false),
            PermissionDecision::Denied { .. }
        ));

        // Level 4 NEVER bypasses explicit confirmation even if grant("...", Sensitive) is called
        engine.grant("gmail.send", PermissionLevel::Sensitive);
        assert!(matches!(
            engine.check("gmail.send", PermissionLevel::Sensitive, false),
            PermissionDecision::RequiresExplicitConfirmation { .. }
        ));
        assert_eq!(
            engine.check("gmail.send", PermissionLevel::Sensitive, true),
            PermissionDecision::Allowed
        );

        engine.revoke("calendar.read");
        assert!(matches!(
            engine.check("calendar.read", PermissionLevel::Read, false),
            PermissionDecision::Denied { .. }
        ));
        assert!(!engine.audit_snapshot().is_empty());
    }
}
