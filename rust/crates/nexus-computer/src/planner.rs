//! Phase 6 Universal AI Task Planner.
//!
//! Executes natural-language goals as structured, sequential, verified steps:
//! - Checks [`EmergencyStop`] before every step.
//! - Pauses cleanly (`TaskState::AwaitingApproval`) before any unconfirmed Level 4 step.
//! - Verifies every step's explicit success condition; never reports `Completed`
//!   when a step fails or verification returns `false`.
//! - Produces an honest [`PlanExecutionReport`] with exact completed/total counts.

use crate::session::{EmergencyStop, TaskState};
use crate::ExecutionTier;
use nexus_permissions::PermissionLevel;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanStep {
    pub step_id: String,
    pub description: String,
    pub tier: ExecutionTier,
    pub risk_level: PermissionLevel,
    pub idempotency_key: String,
    pub success_condition: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskPlan {
    pub goal: String,
    pub steps: Vec<PlanStep>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StepReport {
    pub step_id: String,
    pub description: String,
    pub verified: bool,
    pub outcome: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanExecutionReport {
    pub goal: String,
    pub final_state: TaskState,
    pub completed_steps: usize,
    pub total_steps: usize,
    pub step_reports: Vec<StepReport>,
    pub message: String,
}

/// Execute a structured [`TaskPlan`] sequentially with EmergencyStop, Level 4 gating,
/// and mandatory post-step verification.
pub fn execute_plan<F, V>(
    plan: &TaskPlan,
    stop: &EmergencyStop,
    approved_sensitive_steps: &[String],
    mut run_step: F,
    mut verify_step: V,
) -> PlanExecutionReport
where
    F: FnMut(&PlanStep) -> Result<(), String>,
    V: FnMut(&PlanStep) -> bool,
{
    let total = plan.steps.len();
    let mut reports = Vec::with_capacity(total);
    let mut completed = 0usize;

    for step in &plan.steps {
        if stop.is_stopped() {
            return PlanExecutionReport {
                goal: plan.goal.clone(),
                final_state: TaskState::Cancelled,
                completed_steps: completed,
                total_steps: total,
                step_reports: reports,
                message: format!(
                    "Emergency stop triggered before step '{}'. Completed {completed}/{total} steps.",
                    step.step_id
                ),
            };
        }

        if step.risk_level == PermissionLevel::Sensitive
            && !approved_sensitive_steps.iter().any(|id| id == &step.step_id)
        {
            return PlanExecutionReport {
                goal: plan.goal.clone(),
                final_state: TaskState::AwaitingApproval,
                completed_steps: completed,
                total_steps: total,
                step_reports: reports,
                message: format!(
                    "Explicit Level 4 confirmation required for '{}' ({}). Completed {completed}/{total} steps.",
                    step.description, step.step_id
                ),
            };
        }

        match run_step(step) {
            Ok(()) => {
                let verified = verify_step(step);
                if verified {
                    completed += 1;
                    reports.push(StepReport {
                        step_id: step.step_id.clone(),
                        description: step.description.clone(),
                        verified: true,
                        outcome: "completed_and_verified".to_string(),
                    });
                } else {
                    reports.push(StepReport {
                        step_id: step.step_id.clone(),
                        description: step.description.clone(),
                        verified: false,
                        outcome: format!(
                            "verification_failed: {}",
                            step.success_condition
                        ),
                    });
                    return PlanExecutionReport {
                        goal: plan.goal.clone(),
                        final_state: TaskState::Failed,
                        completed_steps: completed,
                        total_steps: total,
                        step_reports: reports,
                        message: format!(
                            "Stopped after step '{}': could not verify '{}'. Completed {completed}/{total} verified steps.",
                            step.step_id, step.success_condition
                        ),
                    };
                }
            }
            Err(err) => {
                reports.push(StepReport {
                    step_id: step.step_id.clone(),
                    description: step.description.clone(),
                    verified: false,
                    outcome: format!("failed: {err}"),
                });
                return PlanExecutionReport {
                    goal: plan.goal.clone(),
                    final_state: TaskState::Failed,
                    completed_steps: completed,
                    total_steps: total,
                    step_reports: reports,
                    message: format!(
                        "Step '{}' failed ({err}). Completed {completed}/{total} verified steps.",
                        step.step_id
                    ),
                };
            }
        }
    }

    PlanExecutionReport {
        goal: plan.goal.clone(),
        final_state: TaskState::Completed,
        completed_steps: completed,
        total_steps: total,
        step_reports: reports,
        message: format!("Completed and verified {completed}/{total} steps."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_plan() -> TaskPlan {
        TaskPlan {
            goal: "Open Spotify and play Starboy".into(),
            steps: vec![
                PlanStep {
                    step_id: "s1".into(),
                    description: "Open Spotify".into(),
                    tier: ExecutionTier::OfficialApi,
                    risk_level: PermissionLevel::ApprovedExecution,
                    idempotency_key: "k1".into(),
                    success_condition: "Spotify window visible".into(),
                },
                PlanStep {
                    step_id: "s2".into(),
                    description: "Play Starboy".into(),
                    tier: ExecutionTier::WindowsUia,
                    risk_level: PermissionLevel::ApprovedExecution,
                    idempotency_key: "k2".into(),
                    success_condition: "Playback active".into(),
                },
            ],
        }
    }

    #[test]
    fn completes_only_when_all_steps_verify() {
        let stop = EmergencyStop::new();
        let ok = execute_plan(&sample_plan(), &stop, &[], |_| Ok(()), |_| true);
        assert_eq!(ok.final_state, TaskState::Completed);
        assert_eq!(ok.completed_steps, 2);

        let unverified = execute_plan(
            &sample_plan(),
            &stop,
            &[],
            |_| Ok(()),
            |s| s.step_id == "s1",
        );
        assert_eq!(unverified.final_state, TaskState::Failed);
        assert_eq!(unverified.completed_steps, 1);
    }

    #[test]
    fn pauses_for_level4_confirmation_and_emergency_stop() {
        let mut plan = sample_plan();
        plan.steps[1].risk_level = PermissionLevel::Sensitive;
        let stop = EmergencyStop::new();

        let paused = execute_plan(&plan, &stop, &[], |_| Ok(()), |_| true);
        assert_eq!(paused.final_state, TaskState::AwaitingApproval);
        assert_eq!(paused.completed_steps, 1);

        let approved = execute_plan(&plan, &stop, &["s2".into()], |_| Ok(()), |_| true);
        assert_eq!(approved.final_state, TaskState::Completed);
        assert_eq!(approved.completed_steps, 2);

        stop.trigger();
        let cancelled = execute_plan(&plan, &stop, &["s2".into()], |_| Ok(()), |_| true);
        assert_eq!(cancelled.final_state, TaskState::Cancelled);
        assert_eq!(cancelled.completed_steps, 0);
    }
}
