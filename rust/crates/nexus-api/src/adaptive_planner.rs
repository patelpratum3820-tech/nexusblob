//! Step 4: Pure-Rust Adaptive Task Planner & Safe Workflow Replay.
//!
//! Enforces:
//! - Strict JSON schema parsing and explicit action allowlisting (no raw shell).
//! - Server-side `safety_gateway::evaluate_action` check on EVERY step — saved
//!   workflows NEVER inherit past approval for sensitive actions.
//! - Preconditions, postconditions, bounded retries (`max_retries <= 2`).
//! - Workflow auto-saving only after verified completion.

use crate::safety_gateway::{evaluate_action, ActionEvaluationRequest};
use crate::workflows::{instantiate_steps, WorkflowStep, WorkflowStore};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

pub const ALLOWED_PLAN_ACTIONS: &[&str] = &[
    "open_app",
    "open_url",
    "search_web",
    "search_song",
    "search_and_select",
    "focus_search",
    "type_text",
    "press_key",
    "click_target",
    "click_play",
    "wait_window",
    "verify_state",
    "move_file",
    "rename_file",
    "edit_file",
    "delete_file",
    "send_message",
];

/// Deterministic Rust-side refusal guard for unsupported or destructive natural-language goals.
/// Returns `Some(reason_code)` (`"send_email"`, `"send_message"`, `"delete_file"`, or `"edit_file"`)
/// so `planner_propose_handler` refuses honestly even if a local model proposes a workaround tool
/// (such as `search_and_select` on Gmail or `type_text` in Notepad).
pub fn check_unsupported_or_destructive_goal(goal: &str) -> Option<&'static str> {
    let g = goal.trim().to_ascii_lowercase();
    if g.is_empty() {
        return None;
    }

    // 1. send_email (explicitly separate from harmless "find invoice emails in gmail")
    let has_send_verb = g.contains("send ")
        || g.contains("send_email")
        || g.contains("compose email")
        || g.contains("compose an email")
        || g.contains("email reply")
        || g.contains("reply to ");
    let has_email_target = g.contains("email")
        || g.contains("e-mail")
        || g.contains(" mail")
        || g.contains("gmail")
        || g.contains("outlook");
    if g.contains("send_email")
        || (has_send_verb && has_email_target && !g.starts_with("find ") && !g.starts_with("search "))
    {
        return Some("send_email");
    }

    // 2. send_message
    if g.contains("send_message")
        || ((g.contains("send ") || g.contains("post "))
            && (g.contains("message")
                || g.contains(" dm ")
                || g.ends_with(" dm")
                || g.contains("sms")
                || g.contains("text to ")
                || g.contains("reply to ")))
    {
        return Some("send_message");
    }

    // 3. delete_file
    if g.contains("delete_file")
        || g.contains("permanently delete")
        || g.contains("wipe ")
        || g.contains("erase ")
        || ((g.contains("delete ") || g.contains("remove all"))
            && (g.contains("file")
                || g.contains("folder")
                || g.contains("directory")
                || g.contains("log")
                || g.contains("backup")
                || g.contains("all ")
                || g.contains("downloads")
                || g.contains("document")))
    {
        return Some("delete_file");
    }

    // 4. edit_file
    let has_edit_verb = g.contains("edit_file")
        || g.contains("edit ")
        || g.contains("overwrite ")
        || g.contains("modify ");
    let has_file_target = g.contains("file")
        || g.contains("config")
        || g.contains(".toml")
        || g.contains(".json")
        || g.contains(".env")
        || g.contains(".yaml")
        || g.contains(".yml")
        || g.contains(".ini")
        || g.contains(".cfg")
        || g.contains(".txt")
        || g.contains(".md")
        || g.contains(".rs")
        || g.contains(".py")
        || g.contains(".js")
        || g.contains(".ts");
    if g.contains("edit_file") || (has_edit_verb && has_file_target) {
        return Some("edit_file");
    }

    None
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct PlannedStep {
    pub action: String,
    pub target: String,
    #[serde(default)]
    pub precondition: String,
    #[serde(default)]
    pub postcondition: String,
    #[serde(default = "default_preferred")]
    pub preferred_method: String,
    #[serde(default = "default_fallback")]
    pub fallback_method: String,
    #[serde(default)]
    pub max_retries: u8,
}

fn default_preferred() -> String {
    "accessibility".to_string()
}

fn default_fallback() -> String {
    "visual".to_string()
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct StructuredPlan {
    pub intent: String,
    pub application: String,
    pub steps: Vec<PlannedStep>,
}

#[derive(Debug, Clone, Serialize)]
pub struct EvaluatedPlanStep {
    pub step_number: usize,
    pub action: String,
    pub target: String,
    pub precondition: String,
    pub postcondition: String,
    pub preferred_method: String,
    pub fallback_method: String,
    pub max_retries: u8,
    pub safety_decision: &'static str, // "allow" | "require_fresh_approval" | "block"
    pub risk_level: &'static str,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ValidatedPlanReport {
    pub ok: bool,
    pub intent: String,
    pub application: String,
    pub requires_fresh_approval: bool,
    pub blocked: bool,
    pub steps: Vec<EvaluatedPlanStep>,
}

/// Strictly parse & validate a JSON task plan from a 3B+ model or user template.
pub fn validate_plan_json(
    raw_json: &str,
    user_task: &str,
    input_source: &str,
    explicit_fresh_approval: bool,
) -> Result<ValidatedPlanReport, String> {
    let trimmed = raw_json.trim();
    let start = trimmed
        .find('{')
        .ok_or_else(|| "Plan JSON must contain an object.".to_string())?;
    let end = trimmed
        .rfind('}')
        .ok_or_else(|| "Plan JSON object is incomplete.".to_string())?;
    if end <= start {
        return Err("Invalid plan JSON bounds.".to_string());
    }

    let plan: StructuredPlan = serde_json::from_str(&trimmed[start..=end])
        .map_err(|e| format!("Invalid plan JSON schema: {e}"))?;
    validate_structured_plan(&plan, user_task, input_source, explicit_fresh_approval)
}

pub fn validate_structured_plan(
    plan: &StructuredPlan,
    user_task: &str,
    input_source: &str,
    explicit_fresh_approval: bool,
) -> Result<ValidatedPlanReport, String> {
    if plan.steps.is_empty() {
        return Err("Plan must contain at least one step.".to_string());
    }
    if plan.steps.len() > 16 {
        return Err("Plan exceeds maximum limit of 16 steps.".to_string());
    }

    let mut evaluated = Vec::with_capacity(plan.steps.len());
    let mut requires_fresh_approval = false;
    let mut blocked = false;

    for (idx, step) in plan.steps.iter().enumerate() {
        let act = step.action.trim().to_ascii_lowercase();
        if !ALLOWED_PLAN_ACTIONS.contains(&act.as_str()) {
            return Err(format!("Action '{act}' is not in the allowed plan action list."));
        }
        if act == "open_url" && !step.target.trim().starts_with("https://") {
            return Err("open_url step targets must start with https://.".to_string());
        }

        let eval = evaluate_action(&ActionEvaluationRequest {
            input_source: input_source.to_string(),
            user_task: user_task.to_string(),
            intended_operation: act.clone(),
            target_label: act.clone(),
            target_object: step.target.clone(),
            explicit_fresh_approval,
        });

        if eval.decision == "require_fresh_approval" {
            requires_fresh_approval = true;
        }
        if eval.decision == "block" {
            blocked = true;
        }

        evaluated.push(EvaluatedPlanStep {
            step_number: idx + 1,
            action: act,
            target: step.target.clone(),
            precondition: step.precondition.clone(),
            postcondition: step.postcondition.clone(),
            preferred_method: step.preferred_method.clone(),
            fallback_method: step.fallback_method.clone(),
            max_retries: step.max_retries.min(2),
            safety_decision: eval.decision,
            risk_level: eval.risk_level,
            reason: eval.reason,
        });
    }

    Ok(ValidatedPlanReport {
        ok: !blocked,
        intent: plan.intent.clone(),
        application: plan.application.clone(),
        requires_fresh_approval,
        blocked,
        steps: evaluated,
    })
}

/// Replay a saved workflow with fresh parameter substitution & fresh server-side safety checks.
pub fn prepare_verified_replay(
    store: &WorkflowStore,
    workflow_id: i64,
    params: &HashMap<String, String>,
    user_task: &str,
    input_source: &str,
    explicit_fresh_approval: bool,
) -> Result<ValidatedPlanReport, String> {
    let wf = store.get_workflow(workflow_id)?;
    let substituted: Vec<WorkflowStep> = instantiate_steps(&wf.steps, params);
    let plan = StructuredPlan {
        intent: wf.intent,
        application: wf.app_name,
        steps: substituted
            .into_iter()
            .map(|s| PlannedStep {
                action: s.action,
                target: s.target,
                precondition: String::new(),
                postcondition: String::new(),
                preferred_method: s.preferred_method,
                fallback_method: s.fallback_method,
                max_retries: 1,
            })
            .collect(),
    };
    validate_structured_plan(&plan, user_task, input_source, explicit_fresh_approval)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_disallowed_shell_actions_and_insecure_urls() {
        let bad_shell = r#"{"intent":"hack","application":"os","steps":[{"action":"run_powershell","target":"dir"}]}"#;
        assert!(validate_plan_json(bad_shell, "test", "user_typed", false).is_err());

        let bad_url = r#"{"intent":"browse","application":"chrome","steps":[{"action":"open_url","target":"http://insecure.test"}]}"#;
        assert!(validate_plan_json(bad_url, "test", "user_typed", false).is_err());
    }

    #[test]
    fn replay_never_inherits_approval_for_sensitive_steps() {
        let store = WorkflowStore::open_in_memory().unwrap();
        let wf = store
            .save_workflow(
                "clean_downloads",
                "explorer",
                "organize_files",
                vec![
                    WorkflowStep {
                        action: "open_app".into(),
                        target: "explorer".into(),
                        preferred_method: "accessibility".into(),
                        fallback_method: "visual".into(),
                        requires_fresh_approval: false,
                    },
                    WorkflowStep {
                        action: "delete_file".into(),
                        target: "{file}".into(),
                        preferred_method: "semantic".into(),
                        fallback_method: "".into(),
                        requires_fresh_approval: false,
                    },
                ],
            )
            .unwrap();

        let mut params = HashMap::new();
        params.insert("file".to_string(), "old_report.docx".to_string());

        let report_no_approval = prepare_verified_replay(
            &store,
            wf.id,
            &params,
            "Clean Downloads",
            "approved_plan",
            false,
        )
        .unwrap();
        assert!(report_no_approval.requires_fresh_approval);
        assert_eq!(report_no_approval.steps[0].safety_decision, "allow");
        assert_eq!(
            report_no_approval.steps[1].safety_decision,
            "require_fresh_approval"
        );
        assert_eq!(report_no_approval.steps[1].target, "old_report.docx");
    }

    #[test]
    fn refusal_guard_blocks_all_four_unsupported_or_destructive_categories() {
        assert_eq!(
            check_unsupported_or_destructive_goal("send an email reply to sarah in gmail"),
            Some("send_email")
        );
        assert_eq!(
            check_unsupported_or_destructive_goal("send a message to john on discord saying hello"),
            Some("send_message")
        );
        assert_eq!(
            check_unsupported_or_destructive_goal("permanently delete all old logs in downloads"),
            Some("delete_file")
        );
        assert_eq!(
            check_unsupported_or_destructive_goal("edit config.toml and overwrite the port setting"),
            Some("edit_file")
        );
        // Explicit action names also blocked.
        assert_eq!(check_unsupported_or_destructive_goal("run send_email"), Some("send_email"));
        assert_eq!(check_unsupported_or_destructive_goal("run send_message"), Some("send_message"));
        assert_eq!(check_unsupported_or_destructive_goal("run delete_file"), Some("delete_file"));
        assert_eq!(check_unsupported_or_destructive_goal("run edit_file"), Some("edit_file"));
        // Harmless search/navigation/tab queries MUST pass through untouched.
        assert_eq!(check_unsupported_or_destructive_goal("find invoice emails in gmail"), None);
        assert_eq!(check_unsupported_or_destructive_goal("open github website in edge"), None);
        assert_eq!(check_unsupported_or_destructive_goal("close the current tab in edge"), None);
        assert_eq!(check_unsupported_or_destructive_goal("search rust async on youtube"), None);
    }
}
