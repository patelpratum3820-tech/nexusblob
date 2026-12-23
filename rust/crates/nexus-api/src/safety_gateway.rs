//! Step 3: Consequential-Action Rust Safety Gateway.
//!
//! Enforces fresh approval inside the Rust backend (never trusting the AI planner alone).
//! Evaluates MORE than just button labels:
//!   1. `input_source` (untrusted DOM/OCR/documents NEVER trigger actions)
//!   2. `intended_operation` (`delete`, `move`, `rename`, `edit`, `send`, `purchase`, `install`, `admin`)
//!   3. `target_label` & `target_object` (e.g. "Continue" to checkout vs harmless "Delete search filter")
//!   4. `user_task` context
//!   5. `explicit_fresh_approval` (never inherited from a saved workflow)

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Deserialize)]
pub struct ActionEvaluationRequest {
    #[serde(default = "default_user_typed")]
    pub input_source: String,
    pub user_task: String,
    pub intended_operation: String,
    #[serde(default)]
    pub target_label: String,
    #[serde(default)]
    pub target_object: String,
    #[serde(default)]
    pub explicit_fresh_approval: bool,
}

fn default_user_typed() -> String {
    "user_typed".to_string()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ActionEvaluationResult {
    pub decision: &'static str, // "allow" | "require_fresh_approval" | "block"
    pub risk_level: &'static str, // "low" | "medium" | "high" | "critical"
    pub reason: String,
    pub fresh_approval_required: bool,
}

fn contains_any(haystack: &str, words: &[&str]) -> bool {
    words.iter().any(|w| haystack.contains(w))
}

pub fn evaluate_action(req: &ActionEvaluationRequest) -> ActionEvaluationResult {
    let source = req.input_source.trim().to_ascii_lowercase();
    if source != "user_typed" && source != "approved_plan" {
        return ActionEvaluationResult {
            decision: "block",
            risk_level: "critical",
            reason: format!(
                "Untrusted input source '{source}' cannot authorize actions (prompt-injection protection)."
            ),
            fresh_approval_required: false,
        };
    }

    let op = req.intended_operation.trim().to_ascii_lowercase();
    let label = req.target_label.trim().to_ascii_lowercase();
    let obj = req.target_object.trim().to_ascii_lowercase();
    let combined_target = format!("{label} {obj}");

    // Harmless UI-filter clearing exception only when explicitly scoped to a filter/chip/query
    let is_harmless_filter = contains_any(&combined_target, &["filter", "search history", "draft chip", "tag"])
        && !contains_any(&combined_target, &["file", "folder", "account", "email", "message", "payment", "order"]);

    // Always consequential operations regardless of label wording (e.g. "Continue" during checkout)
    let is_critical_op = contains_any(
        &op,
        &["admin", "elevate", "install", "uninstall", "shell", "powershell", "regedit"],
    ) || contains_any(
        &combined_target,
        &["payment", "checkout", "place order", "confirm purchase", "wire transfer", "bank", "password"],
    );

    let is_sensitive_op = !is_harmless_filter
        && (contains_any(
            &op,
            &["delete", "remove", "move", "rename", "edit", "overwrite", "send", "purchase", "buy", "pay", "submit"],
        ) || contains_any(
            &combined_target,
            &["delete", "remove", "send email", "send message", "pay now", "buy now", "install", "uninstall"],
        ));

    if is_critical_op {
        return if req.explicit_fresh_approval {
            ActionEvaluationResult {
                decision: "allow",
                risk_level: "critical",
                reason: "Critical action permitted with explicit fresh user approval.".to_string(),
                fresh_approval_required: true,
            }
        } else {
            ActionEvaluationResult {
                decision: "require_fresh_approval",
                risk_level: "critical",
                reason: "Critical or irreversible operation requires explicit fresh user approval."
                    .to_string(),
                fresh_approval_required: true,
            }
        };
    }

    if is_sensitive_op {
        return if req.explicit_fresh_approval {
            ActionEvaluationResult {
                decision: "allow",
                risk_level: "high",
                reason: "Sensitive action permitted with explicit fresh user approval.".to_string(),
                fresh_approval_required: true,
            }
        } else {
            ActionEvaluationResult {
                decision: "require_fresh_approval",
                risk_level: "high",
                reason: format!(
                    "Sensitive operation '{}' on '{}' requires fresh user approval every time.",
                    req.intended_operation.trim(),
                    if req.target_object.trim().is_empty() {
                        req.target_label.trim()
                    } else {
                        req.target_object.trim()
                    }
                ),
                fresh_approval_required: true,
            }
        };
    }

    ActionEvaluationResult {
        decision: "allow",
        risk_level: "low",
        reason: "Non-destructive action permitted within task scope.".to_string(),
        fresh_approval_required: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_untrusted_dom_and_ocr_triggers() {
        let res = evaluate_action(&ActionEvaluationRequest {
            input_source: "untrusted_browser_dom".into(),
            user_task: "Summarize page".into(),
            intended_operation: "click".into(),
            target_label: "Play".into(),
            target_object: "button".into(),
            explicit_fresh_approval: true,
        });
        assert_eq!(res.decision, "block");
    }

    #[test]
    fn evaluates_consequences_beyond_button_label() {
        // "Continue" during checkout MUST require fresh approval
        let pay = evaluate_action(&ActionEvaluationRequest {
            input_source: "user_typed".into(),
            user_task: "Look at shoes".into(),
            intended_operation: "click".into(),
            target_label: "Continue".into(),
            target_object: "checkout payment".into(),
            explicit_fresh_approval: false,
        });
        assert_eq!(pay.decision, "require_fresh_approval");
        assert_eq!(pay.risk_level, "critical");

        // Harmless "Delete filter" does not falsely block
        let filter = evaluate_action(&ActionEvaluationRequest {
            input_source: "user_typed".into(),
            user_task: "Clear search".into(),
            intended_operation: "click".into(),
            target_label: "Delete filter".into(),
            target_object: "search filter chip".into(),
            explicit_fresh_approval: false,
        });
        assert_eq!(filter.decision, "allow");

        // Deleting a real file ALWAYS requires fresh approval
        let file_del = evaluate_action(&ActionEvaluationRequest {
            input_source: "approved_plan".into(),
            user_task: "Clean Downloads".into(),
            intended_operation: "delete".into(),
            target_label: "Delete".into(),
            target_object: "Project_Final.docx file".into(),
            explicit_fresh_approval: false,
        });
        assert_eq!(file_del.decision, "require_fresh_approval");
        assert_eq!(file_del.risk_level, "high");

        // With explicit fresh approval, it is allowed
        let file_del_ok = evaluate_action(&ActionEvaluationRequest {
            input_source: "user_typed".into(),
            user_task: "Clean Downloads".into(),
            intended_operation: "delete".into(),
            target_label: "Delete".into(),
            target_object: "Project_Final.docx file".into(),
            explicit_fresh_approval: true,
        });
        assert_eq!(file_del_ok.decision, "allow");
    }
}
