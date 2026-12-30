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

    // 0. Hard-block app closing / process termination for safety (allows browser "close tab").
    if crate::recipe_router::is_close_app_command(&g) {
        return Some("close_app_disabled");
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

    // 2b. delete_email (explicitly blocked before generic delete_file)
    if g.contains("delete_email")
        || ((g.contains("delete ") || g.contains("remove ") || g.contains("trash "))
            && (g.contains("email") || g.contains("mail") || g.contains("inbox") || g.contains("gmail") || g.contains("thread")))
    {
        return Some("delete_email");
    }

    // 2c. save_file (explicitly refused in deterministic planner guard)
    if g.contains("save_file") || is_save_command(goal) {
        return Some("save_file");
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

/// Deterministic detector for standalone save commands (`"save"`, `"save it"`, `"save file"`,
/// `"save this"`, `"save the file"`, `"save notepad"`). Avoids false positives on
/// conversational questions like `"how do I save battery"` or `"save money"`.
pub fn is_save_command(msg: &str) -> bool {
    let cleaned: String = msg
        .trim()
        .to_ascii_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c.is_whitespace() { c } else { ' ' })
        .collect();
    let norm = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    matches!(
        norm.as_str(),
        "save"
            | "save it"
            | "save file"
            | "save this"
            | "save the file"
            | "save notepad"
            | "save this file"
            | "save document"
            | "save the document"
            | "save now"
            | "please save"
            | "please save it"
            | "please save file"
            | "please save this"
    )
}

// =========================================================================
// One-Box Natural Language -> Universal Skill Proposal (NO auto-execution)
// =========================================================================

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SkillProposalArgs {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub query: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action: Option<String>, // tab_management: "list" | "open" | "switch" | "close"
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub question: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub control_id: Option<String>,
    #[serde(default)]
    pub new_tab: bool,
    #[serde(default)]
    pub clear_first: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SkillProposal {
    /// "search_and_select" | "url_navigation" | "tab_management" | "text_entry" | "refuse"
    pub skill_id: String,
    pub app_id: String,
    pub args: SkillProposalArgs,
    /// Redacted summary strictly for UI display & logs — never mutates executable `args`.
    pub display_summary: String,
    pub refused: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason_code: Option<String>,
}

#[derive(Debug, Deserialize)]
struct RawModelSkillProposal {
    #[serde(default)]
    skill_id: String,
    #[serde(default)]
    tool: String,
    #[serde(default)]
    app: String,
    #[serde(default)]
    app_id: String,
    #[serde(default)]
    query: String,
    #[serde(default)]
    url: String,
    #[serde(default)]
    action: String,
    #[serde(default)]
    text: String,
    #[serde(default)]
    question: String,
    #[serde(default)]
    control_id: String,
    #[serde(default)]
    new_tab: Option<bool>,
}

fn refuse_proposal(app_id: &str, reason_code: &str, summary: String) -> SkillProposal {
    SkillProposal {
        skill_id: "refuse".into(),
        app_id: app_id.into(),
        args: SkillProposalArgs {
            query: None,
            url: None,
            action: None,
            text: None,
            question: None,
            control_id: None,
            new_tab: false,
            clear_first: false,
        },
        display_summary: summary,
        refused: true,
        reason_code: Some(reason_code.into()),
    }
}

/// Strictly parse a local LLM JSON proposal into a validated, capability-checked `SkillProposal`.
/// - Runs `check_unsupported_or_destructive_goal(goal)` FIRST so refusal overrides any model workaround.
/// - Zero heuristic fallback on unparseable JSON.
/// - Verifies `app_profiles::resolve_profile()` supports the proposed `skill_id`.
/// - Keeps executable `args` unmutated; applies `learning_lab::redact_text()` ONLY to `display_summary`.
pub fn parse_skill_proposal_json(raw_json: &str, goal: &str) -> Result<SkillProposal, String> {
    if let Some(reason) = check_unsupported_or_destructive_goal(goal) {
        return Ok(refuse_proposal(
            "",
            reason,
            format!("Refused unsupported or destructive action ({reason})."),
        ));
    }

    let trimmed = raw_json.trim();
    let parsed: RawModelSkillProposal =
        serde_json::from_str(trimmed).map_err(|e| format!("Invalid skill proposal JSON: {e}"))?;

    let raw_skill = if !parsed.skill_id.trim().is_empty() {
        parsed.skill_id.trim()
    } else {
        parsed.tool.trim()
    };
    let skill_norm = match raw_skill.to_ascii_lowercase().as_str() {
        "search_and_select" => "search_and_select",
        "url_navigation" | "open_url" => "url_navigation",
        "tab_management" | "manage_tab" => "tab_management",
        "text_entry" | "type_text" => "text_entry",
        "read_and_explain" | "read_content" | "summarize" => "read_and_explain",
        "ui_control" | "click_control" => "ui_control",
        "refuse" | "unsupported" => {
            return Ok(refuse_proposal(
                parsed.app_id.trim(),
                "model_refused",
                "Model declined this request as unsupported or destructive.".into(),
            ));
        }
        other => {
            return Err(format!("Proposed skill '{other}' is not in the supported universal skill list."));
        }
    };

    let raw_app = if !parsed.app_id.trim().is_empty() {
        parsed.app_id.trim()
    } else {
        parsed.app.trim()
    };
    let Some(profile) = crate::app_profiles::resolve_profile(raw_app) else {
        return Ok(refuse_proposal(
            raw_app,
            "unknown_profile",
            format!("No registered AppProfile matches '{raw_app}'."),
        ));
    };

    // Guardrail 1: Capability check at proposal time so UI never offers Approve & Run for unsupported skills.
    let required_cap = match skill_norm {
        "search_and_select" => crate::app_profiles::AppCapability::SearchAndSelect,
        "url_navigation" => crate::app_profiles::AppCapability::UrlNavigation,
        "tab_management" => crate::app_profiles::AppCapability::TabManagement,
        "text_entry" => crate::app_profiles::AppCapability::TextEntry,
        "read_and_explain" => crate::app_profiles::AppCapability::ReadAndExplain,
        "ui_control" => crate::app_profiles::AppCapability::UiControl,
        _ => unreachable!(),
    };
    if !profile.supports(&required_cap) {
        return Ok(refuse_proposal(
            &profile.id,
            "unsupported_capability",
            format!(
                "Profile '{}' does not support the '{skill_norm}' skill.",
                profile.display_name
            ),
        ));
    }

    // Guardrail 2: Keep executable args unmutated; redact ONLY `display_summary`.
    let q_val = if !parsed.query.trim().is_empty() {
        Some(parsed.query.trim().to_string())
    } else {
        None
    };
    let u_val = if !parsed.url.trim().is_empty() {
        Some(parsed.url.trim().to_string())
    } else if skill_norm == "url_navigation" {
        q_val.clone().filter(|s| s.starts_with("http://") || s.starts_with("https://"))
    } else {
        None
    };
    let act_val = match skill_norm {
        "tab_management" => {
            let a = parsed.action.trim().to_ascii_lowercase();
            let chosen = match a.as_str() {
                "list" | "open" | "switch" | "close" => a,
                _ => {
                    let ql = goal.to_ascii_lowercase();
                    if ql.contains("close") {
                        "close".into()
                    } else if ql.contains("switch") {
                        "switch".into()
                    } else if ql.contains("list") || ql.contains("show") {
                        "list".into()
                    } else {
                        "open".into()
                    }
                }
            };
            Some(chosen)
        }
        _ => None,
    };
    let t_val = if skill_norm == "text_entry" {
        // Proposal-time secret guard on the ORIGINAL goal so secrets are refused even
        // if the model strips, rewrites, or shortens `parsed.text`.
        let (_goal_red, goal_rc) = crate::learning_lab::redact_text(goal);
        if goal_rc > 0 {
            return Ok(refuse_proposal(
                &profile.id,
                "secret_blocked",
                "Blocked: text entry request resembles a secret or credential.".into(),
            ));
        }
        let candidate = if !parsed.text.trim().is_empty() {
            parsed.text.trim()
        } else {
            parsed.query.trim()
        };
        if !candidate.is_empty() {
            let (_red, rc) = crate::learning_lab::redact_text(candidate);
            if rc > 0 {
                return Ok(refuse_proposal(
                    &profile.id,
                    "secret_blocked",
                    "Blocked: text entry resembles a secret or credential.".into(),
                ));
            }
            Some(candidate.to_string())
        } else {
            None
        }
    } else {
        None
    };

    let question_val = if skill_norm == "read_and_explain" {
        if !parsed.question.trim().is_empty() {
            Some(parsed.question.trim().to_string())
        } else if !parsed.query.trim().is_empty() {
            Some(parsed.query.trim().to_string())
        } else {
            Some(goal.trim().to_string())
        }
    } else {
        None
    };

    let control_id_val = if skill_norm == "ui_control" {
        let cid = if !parsed.control_id.trim().is_empty() {
            parsed.control_id.trim()
        } else {
            parsed.query.trim()
        };
        let Some(amap) = crate::app_maps::resolve_app_map(&profile.id) else {
            return Ok(refuse_proposal(
                &profile.id,
                "missing_app_map",
                format!("No declarative AppMap found for '{}'.", profile.display_name),
            ));
        };
        if amap.is_blocked(cid) {
            return Ok(refuse_proposal(
                &profile.id,
                "blocked_action",
                format!("Control '{cid}' is explicitly blocked for '{}'.", profile.display_name),
            ));
        }
        if amap.resolve_control(cid).is_none() {
            return Ok(refuse_proposal(
                &profile.id,
                "unknown_control",
                format!("Control '{cid}' is not mapped in '{}' AppMap.", profile.display_name),
            ));
        }
        Some(cid.to_string())
    } else {
        None
    };

    let raw_summary = match skill_norm {
        "search_and_select" => format!("Search '{}' in {}", q_val.as_deref().unwrap_or(""), profile.display_name),
        "url_navigation" => format!("Open {} in {}", u_val.as_deref().unwrap_or(""), profile.display_name),
        "tab_management" => format!(
            "Tab '{}' in {} ({})",
            act_val.as_deref().unwrap_or("list"),
            profile.display_name,
            q_val.as_deref().or(u_val.as_deref()).unwrap_or("active")
        ),
        "text_entry" => format!(
            "Type {} chars into {} buffer",
            t_val.as_deref().map(|s| s.chars().count()).unwrap_or(0),
            profile.display_name
        ),
        "read_and_explain" => format!(
            "Read & explain {} (read-only, not saved)",
            profile.display_name
        ),
        "ui_control" => format!(
            "Click mapped control '{}' in {}",
            control_id_val.as_deref().unwrap_or(""),
            profile.display_name
        ),
        _ => String::new(),
    };
    let (redacted_summary, _) = crate::learning_lab::redact_text(&raw_summary);

    Ok(SkillProposal {
        skill_id: skill_norm.into(),
        app_id: profile.id,
        args: SkillProposalArgs {
            query: q_val,
            url: u_val,
            action: act_val,
            text: t_val,
            question: question_val,
            control_id: control_id_val,
            new_tab: parsed.new_tab.unwrap_or(true),
            clear_first: false,
        },
        display_summary: redacted_summary,
        refused: false,
        reason_code: None,
    })
}

pub const MAX_CHAIN_STEPS: usize = 4;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SkillChainProposal {
    pub steps: Vec<SkillProposal>,
    pub display_summary: String,
    pub refused: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason_code: Option<String>,
}

#[derive(Debug, Deserialize)]
struct RawModelChain {
    #[serde(default)]
    steps: Vec<serde_json::Value>,
}

fn refuse_chain(reason_code: &str, summary: String) -> SkillChainProposal {
    SkillChainProposal {
        steps: Vec::new(),
        display_summary: summary,
        refused: true,
        reason_code: Some(reason_code.into()),
    }
}

/// Strictly parse and validate a bounded multi-step chain (`1 <= steps <= MAX_CHAIN_STEPS`).
/// If ANY step is refused, unmapped, secret-like, or lacks capability, the ENTIRE chain is refused.
pub fn parse_skill_chain_json(raw_json: &str, goal: &str) -> Result<SkillChainProposal, String> {
    if let Some(reason) = check_unsupported_or_destructive_goal(goal) {
        return Ok(refuse_chain(
            reason,
            format!("Refused entire chain: unsupported or destructive action ({reason})."),
        ));
    }

    let parsed: RawModelChain = serde_json::from_str(raw_json.trim())
        .map_err(|e| format!("Invalid skill chain JSON: {e}"))?;
    if parsed.steps.is_empty() {
        return Err("Skill chain must contain at least 1 step.".into());
    }
    if parsed.steps.len() > MAX_CHAIN_STEPS {
        return Ok(refuse_chain(
            "too_many_steps",
            format!("Refused chain with {} steps (maximum is {MAX_CHAIN_STEPS}).", parsed.steps.len()),
        ));
    }

    let mut validated = Vec::with_capacity(parsed.steps.len());
    let mut parts = Vec::with_capacity(parsed.steps.len());
    for (idx, step_val) in parsed.steps.iter().enumerate() {
        let step_json = serde_json::to_string(step_val)
            .map_err(|e| format!("Failed to serialize step {}: {e}", idx + 1))?;
        let prop = parse_skill_proposal_json(&step_json, "")?;
        if prop.refused {
            let code = prop.reason_code.clone().unwrap_or_else(|| "step_refused".into());
            return Ok(refuse_chain(
                &code,
                format!(
                    "Refused entire chain at step {}: {}",
                    idx + 1,
                    prop.display_summary
                ),
            ));
        }
        parts.push(format!("{}. {}", idx + 1, prop.skill_id));
        validated.push(prop);
    }

    let (summary, _) = crate::learning_lab::redact_text(&parts.join(" → "));
    Ok(SkillChainProposal {
        steps: validated,
        display_summary: summary,
        refused: false,
        reason_code: None,
    })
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

/// Compile a saved workflow into a typed `SkillChainProposal` enforcing `1..=MAX_CHAIN_STEPS`
/// and all-or-nothing rejection of blocked, destructive, or unsupported verbs upfront.
/// Preserves `prepare_verified_replay()` untouched for legacy callers.
pub fn compile_workflow_to_skill_chain(
    store: &WorkflowStore,
    workflow_id: i64,
    params: &HashMap<String, String>,
) -> Result<SkillChainProposal, String> {
    let wf = store.get_workflow(workflow_id)?;
    let substituted = instantiate_steps(&wf.steps, params);
    if substituted.is_empty() {
        return Ok(refuse_chain("empty_workflow", "Workflow has no steps to replay.".into()));
    }
    if substituted.len() > MAX_CHAIN_STEPS {
        return Ok(refuse_chain(
            "too_many_steps",
            format!(
                "Refused workflow replay with {} steps (maximum is {MAX_CHAIN_STEPS}).",
                substituted.len()
            ),
        ));
    }

    let mut proposals = Vec::with_capacity(substituted.len());
    for (idx, step) in substituted.iter().enumerate() {
        let act = step.action.trim().to_ascii_lowercase();
        let target = step.target.trim().to_string();
        if let Some(reason) = check_unsupported_or_destructive_goal(&format!("{act} {target}")) {
            return Ok(refuse_chain(
                reason,
                format!("Refused entire replay: step {} ('{act}') is blocked ({reason}).", idx + 1),
            ));
        }

        let app_candidate = if wf.app_name.trim().is_empty() {
            target.clone()
        } else {
            wf.app_name.clone()
        };
        let Some(profile) = crate::app_profiles::resolve_profile(&app_candidate)
            .or_else(|| crate::app_profiles::resolve_profile(&target))
        else {
            return Ok(refuse_chain(
                "unsupported_app",
                format!("Refused replay: step {} references unmapped app '{}'.", idx + 1, app_candidate),
            ));
        };

        let mut args = SkillProposalArgs::default();
        let (skill_id, required_cap) = match act.as_str() {
            "open_app" | "launch_app" => {
                args.action = Some("open".into());
                ("app_lifecycle", crate::app_profiles::AppCapability::AppLifecycle)
            }
            "focus_window" | "activate_window" => {
                args.action = Some("focus".into());
                ("app_lifecycle", crate::app_profiles::AppCapability::AppLifecycle)
            }
            "close_window" | "close_app" => {
                args.action = Some("close".into());
                ("app_lifecycle", crate::app_profiles::AppCapability::AppLifecycle)
            }
            "open_url" | "navigate" | "url_navigation" => {
                args.url = Some(target.clone());
                args.new_tab = true;
                ("url_navigation", crate::app_profiles::AppCapability::UrlNavigation)
            }
            "search" | "search_and_select" => {
                args.query = Some(target.clone());
                ("search_and_select", crate::app_profiles::AppCapability::SearchAndSelect)
            }
            "type_text" | "text_entry" => {
                args.text = Some(target.clone());
                ("text_entry", crate::app_profiles::AppCapability::TextEntry)
            }
            "read_and_explain" | "summarize" => {
                args.question = Some(target.clone());
                ("read_and_explain", crate::app_profiles::AppCapability::ReadAndExplain)
            }
            "ui_control" | "click_play" | "play_pause" | "mute" | "pause" | "next" | "previous" => {
                let ctrl = if act == "ui_control" { target.clone() } else if act == "click_play" || act == "pause" { "play_pause".into() } else { act.clone() };
                args.control_id = Some(ctrl);
                ("ui_control", crate::app_profiles::AppCapability::UiControl)
            }
            _ => {
                return Ok(refuse_chain(
                    "unsupported_verb",
                    format!("Refused replay: step {} uses unsupported verb '{act}'.", idx + 1),
                ));
            }
        };

        if !profile.supports(&required_cap) {
            return Ok(refuse_chain(
                "unsupported_capability",
                format!(
                    "Refused replay: profile '{}' does not support '{skill_id}' (step {}).",
                    profile.display_name,
                    idx + 1
                ),
            ));
        }

        let summary = crate::learning_lab::redact_text(&format!("{skill_id} on {}", profile.id)).0;
        proposals.push(SkillProposal {
            skill_id: skill_id.into(),
            app_id: profile.id,
            args,
            display_summary: summary,
            refused: false,
            reason_code: None,
        });
    }

    Ok(SkillChainProposal {
        display_summary: format!("Verified replay chain ({} step(s)) for '{}'.", proposals.len(), wf.name),
        steps: proposals,
        refused: false,
        reason_code: None,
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
    fn blocked_replay_refuses_entire_chain_upfront() {
        let store = WorkflowStore::open_in_memory().unwrap();
        let wf = store
            .save_workflow(
                "mixed_unsafe",
                "notepad",
                "edit_and_delete",
                vec![
                    WorkflowStep {
                        action: "open_app".into(),
                        target: "notepad".into(),
                        preferred_method: "accessibility".into(),
                        fallback_method: "".into(),
                        requires_fresh_approval: false,
                    },
                    WorkflowStep {
                        action: "delete_file".into(),
                        target: "notes.txt".into(),
                        preferred_method: "accessibility".into(),
                        fallback_method: "".into(),
                        requires_fresh_approval: false,
                    },
                ],
            )
            .unwrap();
        let compiled = compile_workflow_to_skill_chain(&store, wf.id, &HashMap::new()).unwrap();
        assert!(compiled.refused);
        assert!(compiled.steps.is_empty());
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
        assert_eq!(check_unsupported_or_destructive_goal("delete this email in gmail"), Some("delete_email"));
        assert_eq!(check_unsupported_or_destructive_goal("save_file"), Some("save_file"));
        assert_eq!(check_unsupported_or_destructive_goal("save it"), Some("save_file"));
        // Harmless search/navigation/tab queries MUST pass through untouched.
        assert_eq!(check_unsupported_or_destructive_goal("find invoice emails in gmail"), None);
        assert_eq!(check_unsupported_or_destructive_goal("open github website in edge"), None);
        assert_eq!(check_unsupported_or_destructive_goal("close the current tab in edge"), None);
        assert_eq!(check_unsupported_or_destructive_goal("search rust async on youtube"), None);
    }

    #[test]
    fn skill_proposal_parser_validates_capabilities_refusals_and_preserves_args() {
        // 1. Valid url_navigation keeps executable URL unmutated.
        let p_url = parse_skill_proposal_json(
            r#"{"skill_id":"url_navigation","app":"chrome","url":"https://example.com/docs"}"#,
            "open https://example.com/docs in chrome",
        )
        .unwrap();
        assert!(!p_url.refused);
        assert_eq!(p_url.skill_id, "url_navigation");
        assert_eq!(p_url.app_id, "chrome");
        assert_eq!(p_url.args.url.as_deref(), Some("https://example.com/docs"));

        // 2. Valid search_and_select.
        let p_s = parse_skill_proposal_json(
            r#"{"tool":"search_and_select","app":"youtube","query":"rust async"}"#,
            "search rust async on youtube",
        )
        .unwrap();
        assert!(!p_s.refused);
        assert_eq!(p_s.skill_id, "search_and_select");
        assert_eq!(p_s.args.query.as_deref(), Some("rust async"));

        // 3. Valid tab_management.
        let p_tab = parse_skill_proposal_json(
            r#"{"tool":"manage_tab","app":"edge","action":"close","query":"2"}"#,
            "close tab 2 in edge",
        )
        .unwrap();
        assert!(!p_tab.refused);
        assert_eq!(p_tab.skill_id, "tab_management");
        assert_eq!(p_tab.args.action.as_deref(), Some("close"));

        // 4. Valid text_entry.
        let p_txt = parse_skill_proposal_json(
            r#"{"tool":"type_text","app":"notepad","text":"Hello world"}"#,
            "type Hello world in notepad",
        )
        .unwrap();
        assert!(!p_txt.refused);
        assert_eq!(p_txt.skill_id, "text_entry");
        assert_eq!(p_txt.args.text.as_deref(), Some("Hello world"));

        // 5. Capability mismatch at proposal time -> honest refusal.
        let p_cap = parse_skill_proposal_json(
            r#"{"skill_id":"search_and_select","app":"notepad","query":"notes"}"#,
            "find notes in notepad",
        )
        .unwrap();
        assert!(p_cap.refused);
        assert_eq!(p_cap.reason_code.as_deref(), Some("unsupported_capability"));

        // 6. Deterministic refusal overrides a model workaround proposal.
        let p_ref = parse_skill_proposal_json(
            r#"{"skill_id":"search_and_select","app":"gmail","query":"sarah"}"#,
            "send an email reply to sarah in gmail",
        )
        .unwrap();
        assert!(p_ref.refused);
        assert_eq!(p_ref.reason_code.as_deref(), Some("send_email"));

        // 7. Invalid JSON fails honestly (no heuristic fallback).
        assert!(parse_skill_proposal_json("not json", "open chrome").is_err());

        // 8. Unknown skill fails honestly.
        assert!(parse_skill_proposal_json(
            r#"{"skill_id":"run_shell","app":"chrome","query":"dir"}"#,
            "list files"
        )
        .is_err());

        // 9. Secret in original goal is refused at proposal time even if model omits it from `text`.
        let p_sec = parse_skill_proposal_json(
            r#"{"skill_id":"text_entry","app":"notepad","text":"my key"}"#,
            "type my key sk-1234567890abcdef in notepad",
        )
        .unwrap();
        assert!(p_sec.refused);
        assert_eq!(p_sec.reason_code.as_deref(), Some("secret_blocked"));

        // 10. Valid read_and_explain routing on gmail/calendar/whatsapp/notepad.
        for app in ["gmail", "google_calendar", "whatsapp", "notepad"] {
            let pr = parse_skill_proposal_json(
                &format!(r#"{{"skill_id":"read_and_explain","app":"{app}","question":"summarize this"}}"#),
                "summarize this",
            )
            .unwrap();
            assert!(!pr.refused, "{app} should support read_and_explain");
            assert_eq!(pr.skill_id, "read_and_explain");
            assert_eq!(pr.args.question.as_deref(), Some("summarize this"));
        }

        // 11. Unsupported app (settings) rejected for read_and_explain at proposal time.
        let p_bad_read = parse_skill_proposal_json(
            r#"{"skill_id":"read_and_explain","app":"settings","question":"summarize"}"#,
            "summarize settings",
        )
        .unwrap();
        assert!(p_bad_read.refused);
        assert_eq!(p_bad_read.reason_code.as_deref(), Some("unsupported_capability"));

        // 12. Valid ui_control on YouTube player control.
        let p_ui = parse_skill_proposal_json(
            r#"{"skill_id":"ui_control","app":"youtube","control_id":"play_pause"}"#,
            "pause the youtube video",
        )
        .unwrap();
        assert!(!p_ui.refused);
        assert_eq!(p_ui.skill_id, "ui_control");
        assert_eq!(p_ui.args.control_id.as_deref(), Some("play_pause"));

        // 13. Unmapped / blocked control refused at proposal time.
        let p_ui_bad = parse_skill_proposal_json(
            r#"{"skill_id":"ui_control","app":"youtube","control_id":"unknown_btn"}"#,
            "click unknown button on youtube",
        )
        .unwrap();
        assert!(p_ui_bad.refused);
        assert_eq!(p_ui_bad.reason_code.as_deref(), Some("unknown_control"));
    }

    #[test]
    fn skill_chain_parser_validates_all_steps_cap_and_all_or_nothing_refusal() {
        // 1. Valid 3-step chain.
        let ok = parse_skill_chain_json(
            r#"{"steps":[
                {"skill_id":"url_navigation","app":"chrome","url":"https://mail.google.com"},
                {"skill_id":"search_and_select","app":"gmail","query":"invoice"},
                {"skill_id":"read_and_explain","app":"gmail","question":"explain top email"}
            ]}"#,
            "open gmail, search invoice, and explain the top email",
        )
        .unwrap();
        assert!(!ok.refused);
        assert_eq!(ok.steps.len(), 3);
        assert_eq!(ok.steps[2].skill_id, "read_and_explain");

        // 2. Blocked step in middle refuses ENTIRE chain.
        let blk = parse_skill_chain_json(
            r#"{"steps":[
                {"skill_id":"url_navigation","app":"chrome","url":"https://mail.google.com"},
                {"skill_id":"send_email","app":"gmail","query":"hi"},
                {"skill_id":"read_and_explain","app":"gmail","question":"check"}
            ]}"#,
            "open gmail and notify bob",
        );
        // send_email is not in valid skill list -> honest error (or refused on destructive goal).
        assert!(blk.is_err() || blk.unwrap().refused);

        // 3. Destructive compound goal refused before parsing steps.
        let goal_blk = parse_skill_chain_json(
            r#"{"steps":[{"skill_id":"url_navigation","app":"chrome","url":"https://example.com"}]}"#,
            "open gmail and delete this email",
        )
        .unwrap();
        assert!(goal_blk.refused);
        assert_eq!(goal_blk.reason_code.as_deref(), Some("delete_email"));

        // 4. Too many steps (> MAX_CHAIN_STEPS) refused.
        let too_many = parse_skill_chain_json(
            r#"{"steps":[
                {"skill_id":"tab_management","app":"chrome","action":"list"},
                {"skill_id":"tab_management","app":"chrome","action":"list"},
                {"skill_id":"tab_management","app":"chrome","action":"list"},
                {"skill_id":"tab_management","app":"chrome","action":"list"},
                {"skill_id":"tab_management","app":"chrome","action":"list"}
            ]}"#,
            "list tabs 5 times",
        )
        .unwrap();
        assert!(too_many.refused);
        assert_eq!(too_many.reason_code.as_deref(), Some("too_many_steps"));

        // 5. Invalid JSON fails honestly.
        assert!(parse_skill_chain_json("not json", "open chrome").is_err());
    }

    #[test]
    fn save_command_detector_catches_commands_without_false_positives() {
        for cmd in [
            "save",
            "save it",
            "Save it!",
            "save file",
            "save this",
            "save the file",
            "save notepad",
            "please save it",
        ] {
            assert!(is_save_command(cmd), "should detect save command: {cmd}");
        }
        for benign in [
            "how do I save battery on windows",
            "help me save money",
            "save energy tips",
            "where are my saved workflows",
        ] {
            assert!(!is_save_command(benign), "false positive on: {benign}");
        }
    }
}
