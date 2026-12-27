//! Persistent Experience-Based Learning, Mistake Correction & Explainable Task Timeline.
//!
//! Stores task-level execution history, ordered step timelines, explicit user feedback,
//! verified learning rules, and experience links in SQLite with FTS5 similarity search.
//! Security guarantees:
//! - Parameterized SQL queries everywhere (never string interpolation).
//! - Never stores passwords, cookies, tokens, or raw screenshots.
//! - Unverified failures are NEVER promoted to permanent learning rules.
//! - Learning rules NEVER override `safety_gateway` or grant sensitive permissions.

use nexus_db::rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::sync::{Arc, Mutex};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FailureCategory {
    WrongAppDiscovery,
    WrongLaunchMethod,
    WrongWindow,
    WrongTab,
    WrongElement,
    IncorrectCoordinates,
    ElementUnavailable,
    AppNotResponding,
    PermissionDenied,
    IncorrectInterpretation,
    IncompleteTask,
    VerificationFailure,
    Unknown,
}

impl FailureCategory {
    pub fn as_str(&self) -> &'static str {
        match self {
            FailureCategory::WrongAppDiscovery => "wrong_app_discovery",
            FailureCategory::WrongLaunchMethod => "wrong_launch_method",
            FailureCategory::WrongWindow => "wrong_window",
            FailureCategory::WrongTab => "wrong_tab",
            FailureCategory::WrongElement => "wrong_element",
            FailureCategory::IncorrectCoordinates => "incorrect_coordinates",
            FailureCategory::ElementUnavailable => "element_unavailable",
            FailureCategory::AppNotResponding => "app_not_responding",
            FailureCategory::PermissionDenied => "permission_denied",
            FailureCategory::IncorrectInterpretation => "incorrect_interpretation",
            FailureCategory::IncompleteTask => "incomplete_task",
            FailureCategory::VerificationFailure => "verification_failure",
            FailureCategory::Unknown => "unknown",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TimelineStepStatus {
    Pending,
    Running,
    Completed,
    Failed,
    Paused,
    Cancelled,
    NeedsApproval,
    Verified,
}

impl TimelineStepStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            TimelineStepStatus::Pending => "pending",
            TimelineStepStatus::Running => "running",
            TimelineStepStatus::Completed => "completed",
            TimelineStepStatus::Failed => "failed",
            TimelineStepStatus::Paused => "paused",
            TimelineStepStatus::Cancelled => "cancelled",
            TimelineStepStatus::NeedsApproval => "needs_approval",
            TimelineStepStatus::Verified => "verified",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TaskStepRecord {
    pub id: i64,
    pub task_id: String,
    pub step_number: i64,
    pub action: String,
    pub target: String,
    pub method: String,
    pub status: String,
    pub detail: String,
    pub verification_result: String,
    pub duration_ms: i64,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TaskExperienceRecord {
    pub task_id: String,
    pub user_request: String,
    pub interpreted_intent: String,
    pub app_name: String,
    pub selected_method: String,
    pub why_app: String,
    pub why_method: String,
    pub identified_element: String,
    pub verification_detail: String,
    pub influenced_by_experience_id: Option<String>,
    pub final_outcome: String,
    pub verified: bool,
    pub failure_category: Option<String>,
    pub duration_ms: i64,
    pub created_at: String,
    #[serde(default)]
    pub steps: Vec<TaskStepRecord>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UserFeedbackRecord {
    pub id: i64,
    pub task_id: String,
    pub step_id: Option<i64>,
    pub message: String,
    pub category: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LearningRuleRecord {
    pub id: i64,
    pub task_category: String,
    pub app_context: String,
    pub previous_failure: String,
    pub corrected_method: String,
    pub verification_evidence: String,
    pub confidence: f64,
    pub success_count: i64,
    pub failure_count: i64,
    pub enabled: bool,
    pub source_task_id: Option<String>,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NewExperienceInput {
    pub task_id: String,
    pub user_request: String,
    pub interpreted_intent: String,
    pub app_name: String,
    pub selected_method: String,
    pub why_app: String,
    pub why_method: String,
    pub identified_element: String,
    pub verification_detail: String,
    pub influenced_by_experience_id: Option<String>,
    pub final_outcome: String,
    pub verified: bool,
    pub failure_category: Option<FailureCategory>,
    pub duration_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NewStepInput {
    pub step_number: i64,
    pub action: String,
    pub target: String,
    pub method: String,
    pub status: TimelineStepStatus,
    pub detail: String,
    pub verification_result: String,
    pub duration_ms: i64,
}

/// Evidence-only failure analyzer — never invents a root cause when evidence is missing.
pub fn analyze_failure(
    error_detail: &str,
    window_found: Option<bool>,
    verified: bool,
    permission_blocked: bool,
) -> FailureCategory {
    if permission_blocked {
        return FailureCategory::PermissionDenied;
    }
    let low = error_detail.to_ascii_lowercase();
    if low.contains("not found") && (low.contains("app") || low.contains("shortcut")) {
        return FailureCategory::WrongAppDiscovery;
    }
    if low.contains("launch") || low.contains("spawn") || low.contains("could not launch") {
        return FailureCategory::WrongLaunchMethod;
    }
    if low.contains("wrong window") || low.contains("focus") {
        return FailureCategory::WrongWindow;
    }
    if low.contains("wrong tab") || low.contains("no tab matched") {
        return FailureCategory::WrongTab;
    }
    if low.contains("element unavailable") || low.contains("target not found") {
        return FailureCategory::ElementUnavailable;
    }
    if low.contains("wrong button") || low.contains("wrong element") {
        return FailureCategory::WrongElement;
    }
    if low.contains("coordinate") {
        return FailureCategory::IncorrectCoordinates;
    }
    if low.contains("not responding") || low.contains("timed out") {
        return FailureCategory::AppNotResponding;
    }
    if low.contains("halfway") || low.contains("incomplete") {
        return FailureCategory::IncompleteTask;
    }
    if window_found == Some(false) || !verified {
        return FailureCategory::VerificationFailure;
    }
    FailureCategory::Unknown
}

/// Classify natural-language user corrections without assuming every negative sentence
/// is an instruction to repeat the last action.
pub fn classify_user_feedback(message: &str) -> FailureCategory {
    let low = message.trim().to_ascii_lowercase();
    if low.contains("wrong app") || low.contains("wrong application") {
        FailureCategory::WrongAppDiscovery
    } else if low.contains("didn't open") || low.contains("did not open") || low.contains("not open") {
        FailureCategory::WrongLaunchMethod
    } else if low.contains("wrong button") || low.contains("wrong element") || low.contains("wrong click") {
        FailureCategory::WrongElement
    } else if low.contains("wrong tab") {
        FailureCategory::WrongTab
    } else if low.contains("wrong window") {
        FailureCategory::WrongWindow
    } else if low.contains("halfway") || low.contains("incomplete") || low.contains("didn't finish") {
        FailureCategory::IncompleteTask
    } else if low.contains("not what i asked") || low.contains("misunderstood") || low.contains("incorrect") {
        FailureCategory::IncorrectInterpretation
    } else if low.contains("another way") || low.contains("different way") {
        FailureCategory::WrongLaunchMethod
    } else {
        FailureCategory::Unknown
    }
}

fn sanitize_fts_query(raw: &str) -> Option<String> {
    const STOP_WORDS: &[&str] = &[
        "open", "launch", "start", "close", "quit", "exit", "play", "search", "find",
        "click", "press", "type", "the", "and", "for", "app", "web", "new", "tab",
        "please", "can", "you", "my", "in", "on", "to", "it", "this", "that",
    ];
    let tokens: Vec<String> = raw
        .split(|c: char| !c.is_ascii_alphanumeric())
        .map(|t| t.to_ascii_lowercase())
        .filter(|t| t.len() >= 2 && !STOP_WORDS.contains(&t.as_str()))
        .take(6)
        .map(|t| format!("\"{t}\""))
        .collect();
    if tokens.is_empty() {
        None
    } else {
        Some(tokens.join(" OR "))
    }
}

pub struct ExperienceStore {
    conn: Mutex<Connection>,
}

impl ExperienceStore {
    pub fn open_file(path: &Path) -> Result<Self, String> {
        let conn = Connection::open(path).map_err(|e| format!("Failed to open experience DB: {e}"))?;
        let store = Self {
            conn: Mutex::new(conn),
        };
        store.init_schema()?;
        Ok(store)
    }

    pub fn open_in_memory() -> Result<Self, String> {
        let conn = Connection::open_in_memory()
            .map_err(|e| format!("Failed to open in-memory experience DB: {e}"))?;
        let store = Self {
            conn: Mutex::new(conn),
        };
        store.init_schema()?;
        Ok(store)
    }

    fn init_schema(&self) -> Result<(), String> {
        let conn = self.conn.lock().map_err(|_| "DB lock poisoned".to_string())?;
        conn.execute_batch(
            "
            PRAGMA foreign_keys = ON;
            CREATE TABLE IF NOT EXISTS task_experiences (
                task_id TEXT PRIMARY KEY,
                user_request TEXT NOT NULL,
                interpreted_intent TEXT NOT NULL,
                app_name TEXT NOT NULL DEFAULT '',
                selected_method TEXT NOT NULL DEFAULT '',
                why_app TEXT NOT NULL DEFAULT '',
                why_method TEXT NOT NULL DEFAULT '',
                identified_element TEXT NOT NULL DEFAULT '',
                verification_detail TEXT NOT NULL DEFAULT '',
                influenced_by_experience_id TEXT,
                final_outcome TEXT NOT NULL,
                verified INTEGER NOT NULL DEFAULT 0,
                failure_category TEXT,
                duration_ms INTEGER NOT NULL DEFAULT 0,
                created_at TEXT DEFAULT CURRENT_TIMESTAMP
            );
            CREATE INDEX IF NOT EXISTS idx_task_exp_app ON task_experiences(app_name);
            CREATE INDEX IF NOT EXISTS idx_task_exp_created ON task_experiences(created_at DESC);

            CREATE TABLE IF NOT EXISTS task_steps (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                task_id TEXT NOT NULL,
                step_number INTEGER NOT NULL,
                action TEXT NOT NULL,
                target TEXT NOT NULL DEFAULT '',
                method TEXT NOT NULL DEFAULT '',
                status TEXT NOT NULL,
                detail TEXT NOT NULL DEFAULT '',
                verification_result TEXT NOT NULL DEFAULT '',
                duration_ms INTEGER NOT NULL DEFAULT 0,
                created_at TEXT DEFAULT CURRENT_TIMESTAMP,
                FOREIGN KEY(task_id) REFERENCES task_experiences(task_id) ON DELETE CASCADE
            );
            CREATE INDEX IF NOT EXISTS idx_task_steps_task ON task_steps(task_id, step_number);

            CREATE TABLE IF NOT EXISTS user_feedback (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                task_id TEXT NOT NULL,
                step_id INTEGER,
                message TEXT NOT NULL,
                category TEXT NOT NULL,
                created_at TEXT DEFAULT CURRENT_TIMESTAMP,
                FOREIGN KEY(task_id) REFERENCES task_experiences(task_id) ON DELETE CASCADE
            );

            CREATE TABLE IF NOT EXISTS learning_rules (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                task_category TEXT NOT NULL,
                app_context TEXT NOT NULL,
                previous_failure TEXT NOT NULL DEFAULT '',
                corrected_method TEXT NOT NULL,
                verification_evidence TEXT NOT NULL,
                confidence REAL NOT NULL DEFAULT 0.6,
                success_count INTEGER NOT NULL DEFAULT 1,
                failure_count INTEGER NOT NULL DEFAULT 0,
                enabled INTEGER NOT NULL DEFAULT 1,
                source_task_id TEXT,
                updated_at TEXT DEFAULT CURRENT_TIMESTAMP,
                UNIQUE(task_category, app_context, corrected_method)
            );
            CREATE INDEX IF NOT EXISTS idx_learning_rules_app ON learning_rules(app_context, enabled);

            CREATE TABLE IF NOT EXISTS experience_links (
                source_task_id TEXT NOT NULL,
                related_task_id TEXT NOT NULL,
                relation TEXT NOT NULL DEFAULT 'similar',
                PRIMARY KEY(source_task_id, related_task_id),
                FOREIGN KEY(source_task_id) REFERENCES task_experiences(task_id) ON DELETE CASCADE,
                FOREIGN KEY(related_task_id) REFERENCES task_experiences(task_id) ON DELETE CASCADE
            );

            CREATE VIRTUAL TABLE IF NOT EXISTS task_experiences_fts USING fts5(
                task_id UNINDEXED,
                user_request,
                interpreted_intent,
                app_name,
                selected_method
            );
            ",
        )
        .map_err(|e| format!("Failed to initialize experience schema: {e}"))
    }

    pub fn record_experience(
        &self,
        exp: &NewExperienceInput,
        steps: &[NewStepInput],
    ) -> Result<(), String> {
        let mut conn = self.conn.lock().map_err(|_| "DB lock poisoned".to_string())?;
        let tx = conn
            .transaction()
            .map_err(|e| format!("Transaction begin failed: {e}"))?;
        let fail_str = exp.failure_category.map(|c| c.as_str().to_string());
        tx.execute(
            "INSERT OR REPLACE INTO task_experiences (
                task_id, user_request, interpreted_intent, app_name, selected_method,
                why_app, why_method, identified_element, verification_detail,
                influenced_by_experience_id, final_outcome, verified, failure_category, duration_ms
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
            params![
                exp.task_id,
                exp.user_request,
                exp.interpreted_intent,
                exp.app_name,
                exp.selected_method,
                exp.why_app,
                exp.why_method,
                exp.identified_element,
                exp.verification_detail,
                exp.influenced_by_experience_id,
                exp.final_outcome,
                if exp.verified { 1 } else { 0 },
                fail_str,
                exp.duration_ms
            ],
        )
        .map_err(|e| format!("Insert experience failed: {e}"))?;

        tx.execute(
            "DELETE FROM task_experiences_fts WHERE task_id = ?1",
            params![exp.task_id],
        )
        .ok();
        tx.execute(
            "INSERT INTO task_experiences_fts (task_id, user_request, interpreted_intent, app_name, selected_method)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                exp.task_id,
                exp.user_request,
                exp.interpreted_intent,
                exp.app_name,
                exp.selected_method
            ],
        )
        .map_err(|e| format!("Insert FTS index failed: {e}"))?;

        tx.execute("DELETE FROM task_steps WHERE task_id = ?1", params![exp.task_id])
            .ok();
        for s in steps {
            tx.execute(
                "INSERT INTO task_steps (
                    task_id, step_number, action, target, method, status, detail, verification_result, duration_ms
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                params![
                    exp.task_id,
                    s.step_number,
                    s.action,
                    s.target,
                    s.method,
                    s.status.as_str(),
                    s.detail,
                    s.verification_result,
                    s.duration_ms
                ],
            )
            .map_err(|e| format!("Insert task step failed: {e}"))?;
        }

        tx.commit().map_err(|e| format!("Transaction commit failed: {e}"))
    }

    /// Read-only list of recent user feedback entries for local Learning Lab pairing.
    pub fn list_feedback_all(&self, limit: usize) -> Result<Vec<UserFeedbackRecord>, String> {
        let conn = self.conn.lock().map_err(|_| "DB lock poisoned".to_string())?;
        let lim = limit.clamp(1, 500) as i64;
        let mut stmt = conn
            .prepare(
                "SELECT id, task_id, step_id, message, category, created_at
                 FROM user_feedback
                 ORDER BY id DESC
                 LIMIT ?1",
            )
            .map_err(|e| format!("Query feedback failed: {e}"))?;
        let out = stmt
            .query_map([lim], |r| {
                Ok(UserFeedbackRecord {
                    id: r.get(0)?,
                    task_id: r.get(1)?,
                    step_id: r.get(2)?,
                    message: r.get(3)?,
                    category: r.get(4)?,
                    created_at: r.get(5)?,
                })
            })
            .map_err(|e| format!("Map feedback failed: {e}"))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| format!("Read feedback failed: {e}"))?;
        Ok(out)
    }

    pub fn list_experiences(&self, limit: usize) -> Result<Vec<TaskExperienceRecord>, String> {
        let conn = self.conn.lock().map_err(|_| "DB lock poisoned".to_string())?;
        let lim = limit.clamp(1, 100) as i64;
        let mut stmt = conn
            .prepare(
                "SELECT task_id, user_request, interpreted_intent, app_name, selected_method,
                        why_app, why_method, identified_element, verification_detail,
                        influenced_by_experience_id, final_outcome, verified, failure_category,
                        duration_ms, created_at
                 FROM task_experiences ORDER BY created_at DESC, rowid DESC LIMIT ?1",
            )
            .map_err(|e| format!("Query experiences failed: {e}"))?;
        let mut items: Vec<TaskExperienceRecord> = stmt
            .query_map([lim], |r| {
                Ok(TaskExperienceRecord {
                    task_id: r.get(0)?,
                    user_request: r.get(1)?,
                    interpreted_intent: r.get(2)?,
                    app_name: r.get(3)?,
                    selected_method: r.get(4)?,
                    why_app: r.get(5)?,
                    why_method: r.get(6)?,
                    identified_element: r.get(7)?,
                    verification_detail: r.get(8)?,
                    influenced_by_experience_id: r.get(9)?,
                    final_outcome: r.get(10)?,
                    verified: r.get::<_, i64>(11)? != 0,
                    failure_category: r.get(12)?,
                    duration_ms: r.get(13)?,
                    created_at: r.get(14)?,
                    steps: Vec::new(),
                })
            })
            .map_err(|e| format!("Map experiences failed: {e}"))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| format!("Read experiences failed: {e}"))?;

        for item in &mut items {
            item.steps = load_steps_locked(&conn, &item.task_id)?;
        }
        Ok(items)
    }

    /// Returns true if `app_name` already has a verified successful experience for `interpreted_intent`.
    pub fn has_verified_skill_experience(
        &self,
        interpreted_intent: &str,
        app_name: &str,
    ) -> Result<bool, String> {
        let conn = self.conn.lock().map_err(|_| "DB lock poisoned".to_string())?;
        let count: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM task_experiences
                 WHERE LOWER(interpreted_intent) = LOWER(?1)
                   AND LOWER(app_name) = LOWER(?2)
                   AND verified = 1
                   AND LOWER(final_outcome) IN ('verified', 'succeeded', 'matched', 'ok')",
                params![interpreted_intent.trim(), app_name.trim()],
                |r| r.get(0),
            )
            .map_err(|e| format!("Skill experience lookup failed: {e}"))?;
        Ok(count > 0)
    }

    /// Retrieve the most recent verified, SUCCESSFUL universal skill experience from another app
    /// so an unseen app can reuse the abstract skill (NEVER coordinates, selectors, or permissions).
    /// Explicitly excludes unverified, failed, rejected, or cancelled records.
    pub fn find_verified_skill_transfer(
        &self,
        interpreted_intent: &str,
        target_app: &str,
    ) -> Result<Option<TaskExperienceRecord>, String> {
        let conn = self.conn.lock().map_err(|_| "DB lock poisoned".to_string())?;
        let mut stmt = conn
            .prepare(
                "SELECT task_id, user_request, interpreted_intent, app_name, selected_method,
                        why_app, why_method, identified_element, verification_detail,
                        influenced_by_experience_id, final_outcome, verified, failure_category,
                        duration_ms, created_at
                 FROM task_experiences
                 WHERE LOWER(interpreted_intent) = LOWER(?1)
                   AND LOWER(app_name) != LOWER(?2)
                   AND verified = 1
                   AND LOWER(final_outcome) IN ('verified', 'succeeded', 'matched', 'ok')
                 ORDER BY created_at DESC, rowid DESC
                 LIMIT 1",
            )
            .map_err(|e| format!("Transfer query prepare failed: {e}"))?;
        let mut rows = stmt
            .query_map(params![interpreted_intent.trim(), target_app.trim()], |r| {
                Ok(TaskExperienceRecord {
                    task_id: r.get(0)?,
                    user_request: r.get(1)?,
                    interpreted_intent: r.get(2)?,
                    app_name: r.get(3)?,
                    selected_method: r.get(4)?,
                    why_app: r.get(5)?,
                    why_method: r.get(6)?,
                    identified_element: r.get(7)?,
                    verification_detail: r.get(8)?,
                    influenced_by_experience_id: r.get(9)?,
                    final_outcome: r.get(10)?,
                    verified: r.get::<_, i64>(11)? != 0,
                    failure_category: r.get(12)?,
                    duration_ms: r.get(13)?,
                    created_at: r.get(14)?,
                    steps: Vec::new(),
                })
            })
            .map_err(|e| format!("Transfer query map failed: {e}"))?;
        match rows.next() {
            Some(Ok(item)) => Ok(Some(item)),
            Some(Err(e)) => Err(format!("Transfer row read failed: {e}")),
            None => Ok(None),
        }
    }

    pub fn retrieve_similar(
        &self,
        query: &str,
        limit: usize,
    ) -> Result<Vec<TaskExperienceRecord>, String> {
        let Some(fts_q) = sanitize_fts_query(query) else {
            return Ok(Vec::new());
        };
        let conn = self.conn.lock().map_err(|_| "DB lock poisoned".to_string())?;
        let lim = limit.clamp(1, 20) as i64;
        let mut stmt = conn
            .prepare(
                "SELECT e.task_id, e.user_request, e.interpreted_intent, e.app_name, e.selected_method,
                        e.why_app, e.why_method, e.identified_element, e.verification_detail,
                        e.influenced_by_experience_id, e.final_outcome, e.verified, e.failure_category,
                        e.duration_ms, e.created_at
                 FROM task_experiences_fts f
                 JOIN task_experiences e ON e.task_id = f.task_id
                 WHERE task_experiences_fts MATCH ?1
                 ORDER BY e.verified DESC, e.created_at DESC
                 LIMIT ?2",
            )
            .map_err(|e| format!("FTS query failed: {e}"))?;
        let mut items: Vec<TaskExperienceRecord> = stmt
            .query_map(params![fts_q, lim], |r| {
                Ok(TaskExperienceRecord {
                    task_id: r.get(0)?,
                    user_request: r.get(1)?,
                    interpreted_intent: r.get(2)?,
                    app_name: r.get(3)?,
                    selected_method: r.get(4)?,
                    why_app: r.get(5)?,
                    why_method: r.get(6)?,
                    identified_element: r.get(7)?,
                    verification_detail: r.get(8)?,
                    influenced_by_experience_id: r.get(9)?,
                    final_outcome: r.get(10)?,
                    verified: r.get::<_, i64>(11)? != 0,
                    failure_category: r.get(12)?,
                    duration_ms: r.get(13)?,
                    created_at: r.get(14)?,
                    steps: Vec::new(),
                })
            })
            .map_err(|e| format!("Map FTS experiences failed: {e}"))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| format!("Read FTS experiences failed: {e}"))?;
        for item in &mut items {
            item.steps = load_steps_locked(&conn, &item.task_id)?;
        }
        Ok(items)
    }

    pub fn record_feedback(
        &self,
        task_id: &str,
        step_id: Option<i64>,
        message: &str,
    ) -> Result<UserFeedbackRecord, String> {
        let cat = classify_user_feedback(message);
        let conn = self.conn.lock().map_err(|_| "DB lock poisoned".to_string())?;
        conn.execute(
            "INSERT INTO user_feedback (task_id, step_id, message, category) VALUES (?1, ?2, ?3, ?4)",
            params![task_id, step_id, message.trim(), cat.as_str()],
        )
        .map_err(|e| format!("Insert feedback failed: {e}"))?;
        let id = conn.last_insert_rowid();
        conn.query_row(
            "SELECT id, task_id, step_id, message, category, created_at FROM user_feedback WHERE id = ?1",
            [id],
            |r| {
                Ok(UserFeedbackRecord {
                    id: r.get(0)?,
                    task_id: r.get(1)?,
                    step_id: r.get(2)?,
                    message: r.get(3)?,
                    category: r.get(4)?,
                    created_at: r.get(5)?,
                })
            },
        )
        .map_err(|e| format!("Load feedback failed: {e}"))
    }

    /// Record a workflow replay outcome with strict verification & non-persistence gating.
    /// Zero SQLite schema changes:
    /// - When `contains_untrusted_read` is `true`, refuses to persist or promote anything.
    /// - When `!verified` or `verification_evidence` is empty, refuses to increment rule confidence.
    pub fn record_replay_outcome_gated(
        &self,
        task_category: &str,
        app_context: &str,
        method: &str,
        verification_evidence: &str,
        verified: bool,
        contains_untrusted_read: bool,
        source_task_id: Option<&str>,
    ) -> Result<Option<LearningRuleRecord>, String> {
        if contains_untrusted_read {
            return Ok(None);
        }
        if !verified || verification_evidence.trim().is_empty() {
            return Ok(None);
        }
        let rule = self.promote_verified_rule(
            task_category,
            app_context,
            "replay",
            method,
            verification_evidence,
            true,
            source_task_id,
        )?;
        Ok(Some(rule))
    }

    /// Promote a verified recovery strategy into a reusable learning rule.
    /// STRICT GUARD: refuses unverified failures/assumptions.
    pub fn promote_verified_rule(
        &self,
        task_category: &str,
        app_context: &str,
        previous_failure: &str,
        corrected_method: &str,
        verification_evidence: &str,
        verified: bool,
        source_task_id: Option<&str>,
    ) -> Result<LearningRuleRecord, String> {
        if !verified || verification_evidence.trim().is_empty() {
            return Err("Unverified strategies cannot be promoted to permanent learning rules.".into());
        }
        let conn = self.conn.lock().map_err(|_| "DB lock poisoned".to_string())?;
        conn.execute(
            "INSERT INTO learning_rules (
                task_category, app_context, previous_failure, corrected_method,
                verification_evidence, confidence, success_count, failure_count, enabled, source_task_id
            ) VALUES (?1, ?2, ?3, ?4, ?5, 0.75, 1, 0, 1, ?6)
            ON CONFLICT(task_category, app_context, corrected_method) DO UPDATE SET
                success_count = learning_rules.success_count + 1,
                confidence = MIN(0.98, learning_rules.confidence + 0.05),
                verification_evidence = excluded.verification_evidence,
                updated_at = CURRENT_TIMESTAMP",
            params![
                task_category.trim().to_ascii_lowercase(),
                app_context.trim().to_ascii_lowercase(),
                previous_failure.trim(),
                corrected_method.trim(),
                verification_evidence.trim(),
                source_task_id
            ],
        )
        .map_err(|e| format!("Promote rule failed: {e}"))?;
        conn.query_row(
            "SELECT id, task_category, app_context, previous_failure, corrected_method,
                    verification_evidence, confidence, success_count, failure_count,
                    enabled, source_task_id, updated_at
             FROM learning_rules
             WHERE task_category = ?1 AND app_context = ?2 AND corrected_method = ?3",
            params![
                task_category.trim().to_ascii_lowercase(),
                app_context.trim().to_ascii_lowercase(),
                corrected_method.trim()
            ],
            map_rule_row,
        )
        .map_err(|e| format!("Load rule failed: {e}"))
    }

    pub fn list_rules(&self) -> Result<Vec<LearningRuleRecord>, String> {
        let conn = self.conn.lock().map_err(|_| "DB lock poisoned".to_string())?;
        let mut stmt = conn
            .prepare(
                "SELECT id, task_category, app_context, previous_failure, corrected_method,
                        verification_evidence, confidence, success_count, failure_count,
                        enabled, source_task_id, updated_at
                 FROM learning_rules ORDER BY enabled DESC, confidence DESC, updated_at DESC",
            )
            .map_err(|e| format!("Query rules failed: {e}"))?;
        let rows = stmt
            .query_map([], map_rule_row)
            .map_err(|e| format!("Map rules failed: {e}"))?;
        let out = rows
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| format!("Read rules failed: {e}"));
        out
    }

    pub fn set_rule_enabled(&self, id: i64, enabled: bool) -> Result<bool, String> {
        let conn = self.conn.lock().map_err(|_| "DB lock poisoned".to_string())?;
        let n = conn
            .execute(
                "UPDATE learning_rules SET enabled = ?1, updated_at = CURRENT_TIMESTAMP WHERE id = ?2",
                params![if enabled { 1 } else { 0 }, id],
            )
            .map_err(|e| format!("Update rule failed: {e}"))?;
        Ok(n > 0)
    }

    /// Adaptive strategy selection: returns the highest-confidence ENABLED verified
    /// learning rule meeting `MIN_RULE_CONFIDENCE` (0.5) with non-empty verification evidence
    /// for `(task_category, app_context)`.
    pub fn select_preferred_method(
        &self,
        task_category: &str,
        app_context: &str,
    ) -> Result<Option<LearningRuleRecord>, String> {
        self.select_preferred_method_with_threshold(task_category, app_context, MIN_RULE_CONFIDENCE)
    }

    pub fn select_preferred_method_with_threshold(
        &self,
        task_category: &str,
        app_context: &str,
        min_confidence: f64,
    ) -> Result<Option<LearningRuleRecord>, String> {
        let cat = task_category.trim().to_ascii_lowercase();
        let app = app_context.trim().to_ascii_lowercase();
        if cat.is_empty() || app.is_empty() {
            return Ok(None);
        }
        let threshold = min_confidence.clamp(0.0, 1.0);
        let conn = self.conn.lock().map_err(|_| "DB lock poisoned".to_string())?;
        let mut stmt = conn
            .prepare(
                "SELECT id, task_category, app_context, previous_failure, corrected_method,
                        verification_evidence, confidence, success_count, failure_count,
                        enabled, source_task_id, updated_at
                 FROM learning_rules
                 WHERE enabled = 1
                   AND confidence >= ?3
                   AND success_count >= 1
                   AND TRIM(verification_evidence) != ''
                   AND task_category = ?1
                   AND app_context = ?2
                 ORDER BY confidence DESC, success_count DESC, updated_at DESC
                 LIMIT 1",
            )
            .map_err(|e| format!("Select rule failed: {e}"))?;
        let mut rows = stmt
            .query_map(params![cat, app, threshold], map_rule_row)
            .map_err(|e| format!("Map selected rule failed: {e}"))?;
        let out = match rows.next() {
            Some(Ok(r)) => Ok(Some(r)),
            Some(Err(e)) => Err(format!("Read selected rule failed: {e}")),
            None => Ok(None),
        };
        out
    }

    #[cfg(test)]
    pub fn force_rule_confidence_for_test(&self, id: i64, confidence: f64) {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "UPDATE learning_rules SET confidence = ?1 WHERE id = ?2",
            params![confidence, id],
        )
        .unwrap();
    }

    pub fn delete_rule(&self, id: i64) -> Result<bool, String> {
        let conn = self.conn.lock().map_err(|_| "DB lock poisoned".to_string())?;
        let n = conn
            .execute("DELETE FROM learning_rules WHERE id = ?1", [id])
            .map_err(|e| format!("Delete rule failed: {e}"))?;
        Ok(n > 0)
    }

    pub fn delete_experience(&self, task_id: &str) -> Result<bool, String> {
        let conn = self.conn.lock().map_err(|_| "DB lock poisoned".to_string())?;
        conn.execute("DELETE FROM task_experiences_fts WHERE task_id = ?1", [task_id])
            .ok();
        let n = conn
            .execute("DELETE FROM task_experiences WHERE task_id = ?1", [task_id])
            .map_err(|e| format!("Delete experience failed: {e}"))?;
        Ok(n > 0)
    }

    pub fn stats(&self) -> Result<serde_json::Value, String> {
        let conn = self.conn.lock().map_err(|_| "DB lock poisoned".to_string())?;
        let total: i64 = conn
            .query_row("SELECT COUNT(*) FROM task_experiences", [], |r| r.get(0))
            .unwrap_or(0);
        let verified: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM task_experiences WHERE verified = 1",
                [],
                |r| r.get(0),
            )
            .unwrap_or(0);
        let rules: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM learning_rules WHERE enabled = 1",
                [],
                |r| r.get(0),
            )
            .unwrap_or(0);
        let feedback: i64 = conn
            .query_row("SELECT COUNT(*) FROM user_feedback", [], |r| r.get(0))
            .unwrap_or(0);
        let rate = if total > 0 {
            ((verified as f64 / total as f64) * 100.0).round()
        } else {
            0.0
        };
        Ok(serde_json::json!({
            "total_tasks": total,
            "verified_tasks": verified,
            "success_rate_percent": rate,
            "active_rules": rules,
            "feedback_count": feedback,
        }))
    }
}

fn load_steps_locked(conn: &Connection, task_id: &str) -> Result<Vec<TaskStepRecord>, String> {
    let mut stmt = conn
        .prepare(
            "SELECT id, task_id, step_number, action, target, method, status, detail,
                    verification_result, duration_ms, created_at
             FROM task_steps WHERE task_id = ?1 ORDER BY step_number ASC, id ASC",
        )
        .map_err(|e| format!("Query steps failed: {e}"))?;
    let rows = stmt
        .query_map([task_id], |r| {
            Ok(TaskStepRecord {
                id: r.get(0)?,
                task_id: r.get(1)?,
                step_number: r.get(2)?,
                action: r.get(3)?,
                target: r.get(4)?,
                method: r.get(5)?,
                status: r.get(6)?,
                detail: r.get(7)?,
                verification_result: r.get(8)?,
                duration_ms: r.get(9)?,
                created_at: r.get(10)?,
            })
        })
        .map_err(|e| format!("Map steps failed: {e}"))?;
    let out = rows
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| format!("Read steps failed: {e}"));
    out
}

fn map_rule_row(r: &nexus_db::rusqlite::Row<'_>) -> nexus_db::rusqlite::Result<LearningRuleRecord> {
    Ok(LearningRuleRecord {
        id: r.get(0)?,
        task_category: r.get(1)?,
        app_context: r.get(2)?,
        previous_failure: r.get(3)?,
        corrected_method: r.get(4)?,
        verification_evidence: r.get(5)?,
        confidence: r.get(6)?,
        success_count: r.get(7)?,
        failure_count: r.get(8)?,
        enabled: r.get::<_, i64>(9)? != 0,
        source_task_id: r.get(10)?,
        updated_at: r.get(11)?,
    })
}

/// Default minimum confidence required before a learned rule can influence execution.
pub const MIN_RULE_CONFIDENCE: f64 = 0.5;

/// Default minimum confidence required before a rule is promoted (never inflates blindly).
pub type SharedExperienceStore = Arc<ExperienceStore>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chrome_failure_recovery_promotes_rule_and_retrieves_next_time() {
        let store = ExperienceStore::open_in_memory().unwrap();

        // 1. Failed Chrome launch
        store
            .record_experience(
                &NewExperienceInput {
                    task_id: "t-chrome-fail".into(),
                    user_request: "Open Chrome".into(),
                    interpreted_intent: "open_app".into(),
                    app_name: "Chrome".into(),
                    selected_method: "direct_exe".into(),
                    why_app: "Matched allowlisted Chrome".into(),
                    why_method: "Fastest direct launch".into(),
                    identified_element: "chrome.exe".into(),
                    verification_detail: "Window did not appear".into(),
                    influenced_by_experience_id: None,
                    final_outcome: "failed".into(),
                    verified: false,
                    failure_category: Some(FailureCategory::WrongLaunchMethod),
                    duration_ms: 820,
                },
                &[NewStepInput {
                    step_number: 1,
                    action: "launch_app".into(),
                    target: "chrome.exe".into(),
                    method: "direct_exe".into(),
                    status: TimelineStepStatus::Failed,
                    detail: "Direct exe returned no visible window".into(),
                    verification_result: "not_found".into(),
                    duration_ms: 820,
                }],
            )
            .unwrap();

        // 2. Unverified failure must NEVER become a permanent learning rule.
        assert!(store
            .promote_verified_rule(
                "open_app",
                "chrome",
                "direct_exe",
                "unverified_guess",
                "",
                false,
                Some("t-chrome-fail"),
            )
            .is_err());

        // 3. User reports feedback
        let fb = store
            .record_feedback("t-chrome-fail", None, "You didn't open it")
            .unwrap();
        assert_eq!(fb.category, "wrong_launch_method");

        // 4. Verified recovery via Start Menu discovery
        store
            .record_experience(
                &NewExperienceInput {
                    task_id: "t-chrome-ok".into(),
                    user_request: "Open Chrome".into(),
                    interpreted_intent: "open_app".into(),
                    app_name: "Chrome".into(),
                    selected_method: "app_discovery".into(),
                    why_app: "Matched Start Menu shortcut".into(),
                    why_method: "Recovered after direct_exe failed".into(),
                    identified_element: "Google Chrome.lnk".into(),
                    verification_detail: "Verified Chrome window visible".into(),
                    influenced_by_experience_id: Some("t-chrome-fail".into()),
                    final_outcome: "verified".into(),
                    verified: true,
                    failure_category: None,
                    duration_ms: 610,
                },
                &[NewStepInput {
                    step_number: 1,
                    action: "launch_discovered_app".into(),
                    target: "Google Chrome".into(),
                    method: "app_discovery".into(),
                    status: TimelineStepStatus::Verified,
                    detail: "Launched via Start Menu shortcut".into(),
                    verification_result: "window_visible".into(),
                    duration_ms: 610,
                }],
            )
            .unwrap();

        let rule = store
            .promote_verified_rule(
                "open_app",
                "chrome",
                "direct_exe",
                "app_discovery",
                "Verified Chrome window visible",
                true,
                Some("t-chrome-ok"),
            )
            .unwrap();
        assert!(rule.enabled);
        assert_eq!(rule.success_count, 1);

        // 5. Next similar request retrieves Chrome's verified experience first.
        let hits = store.retrieve_similar("Open Chrome", 5).unwrap();
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].task_id, "t-chrome-ok");
        assert!(hits[0].verified);

        // 6. Unrelated task does NOT retrieve Chrome experience.
        let unrelated = store.retrieve_similar("Open Calculator", 5).unwrap();
        assert!(unrelated.is_empty());

        // 7. Disable & delete rule cleanly
        assert!(store.set_rule_enabled(rule.id, false).unwrap());
        assert!(store.delete_rule(rule.id).unwrap());
        assert!(store.list_rules().unwrap().is_empty());
        assert!(store.delete_experience("t-chrome-fail").unwrap());
    }

    #[test]
    fn confidence_only_increments_when_verified_true() {
        let store = ExperienceStore::open_in_memory().unwrap();
        // Unverified replay must NOT create or increment any rule.
        let r0 = store
            .record_replay_outcome_gated("workflow_replay", "notepad", "app_lifecycle", "ev", false, false, None)
            .unwrap();
        assert!(r0.is_none());
        assert!(store.list_rules().unwrap().is_empty());

        // Untrusted read replay must NOT persist or promote even when verified=true.
        let r_untrusted = store
            .record_replay_outcome_gated("workflow_replay", "gmail", "read_and_explain", "ev", true, true, None)
            .unwrap();
        assert!(r_untrusted.is_none());
        assert!(store.list_rules().unwrap().is_empty());

        // First verified trusted replay promotes rule at 0.75.
        let r1 = store
            .record_replay_outcome_gated("workflow_replay", "notepad", "app_lifecycle", "window_verified", true, false, Some("t1"))
            .unwrap()
            .expect("verified replay must promote rule");
        assert!((r1.confidence - 0.75).abs() < 1e-6);

        // Second verified trusted replay increments confidence to 0.80.
        let r2 = store
            .record_replay_outcome_gated("workflow_replay", "notepad", "app_lifecycle", "window_verified", true, false, Some("t2"))
            .unwrap()
            .unwrap();
        assert!(r2.confidence > r1.confidence);
    }

    #[test]
    fn restart_experiment_actually_selects_learned_strategy_per_app() {
        let tmp_path = std::env::temp_dir().join(format!(
            "nexus_restart_exp_{}.db",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));

        // Session 1: Chrome fails with direct_exe -> user reports -> recovers with app_discovery -> promoted.
        {
            let store = ExperienceStore::open_file(&tmp_path).unwrap();
            let _ = store
                .promote_verified_rule(
                    "open_app",
                    "chrome",
                    "direct_exe",
                    "app_discovery",
                    "Verified Chrome window appeared",
                    true,
                    Some("sess1-chrome-ok"),
                )
                .unwrap();
        } // Store dropped — simulates full NexusBlob restart.

        // Session 2: Reopen exact same SQLite file on disk.
        {
            let reopened = ExperienceStore::open_file(&tmp_path).unwrap();
            // Chrome MUST select the learned strategy ("app_discovery"), not "direct_exe".
            let chrome_rule = reopened
                .select_preferred_method("open_app", "chrome")
                .unwrap()
                .expect("should retrieve persisted Chrome rule after restart");
            assert_eq!(chrome_rule.corrected_method, "app_discovery");
            assert_eq!(chrome_rule.previous_failure, "direct_exe");

            // Calculator MUST NOT receive Chrome's strategy.
            assert!(reopened
                .select_preferred_method("open_app", "calculator")
                .unwrap()
                .is_none());

            // Disabled rule must NOT be selected.
            assert!(reopened.set_rule_enabled(chrome_rule.id, false).unwrap());
            assert!(reopened
                .select_preferred_method("open_app", "chrome")
                .unwrap()
                .is_none());
        }

        let _ = std::fs::remove_file(&tmp_path);
    }

    #[test]
    fn confidence_threshold_and_ranking_filters_properly() {
        let store = ExperienceStore::open_in_memory().unwrap();
        let r_low = store
            .promote_verified_rule(
                "open_app",
                "chrome",
                "direct_exe",
                "method_low",
                "Verified once",
                true,
                Some("t1"),
            )
            .unwrap();
        // 0.49 MUST be rejected.
        store.force_rule_confidence_for_test(r_low.id, 0.49);
        assert!(store.select_preferred_method("open_app", "chrome").unwrap().is_none());

        // 0.50 MUST be accepted when all other requirements pass.
        store.force_rule_confidence_for_test(r_low.id, 0.50);
        let picked = store
            .select_preferred_method("open_app", "chrome")
            .unwrap()
            .expect("0.50 should be accepted");
        assert_eq!(picked.corrected_method, "method_low");

        // Higher-confidence eligible rule ranks first.
        let r_high = store
            .promote_verified_rule(
                "open_app",
                "chrome",
                "direct_exe",
                "method_high",
                "Verified twice",
                true,
                Some("t2"),
            )
            .unwrap();
        store.force_rule_confidence_for_test(r_high.id, 0.90);
        assert_eq!(
            store
                .select_preferred_method("open_app", "chrome")
                .unwrap()
                .unwrap()
                .corrected_method,
            "method_high"
        );
        // Wrong category / wrong app rejected.
        assert!(store.select_preferred_method("close_app", "chrome").unwrap().is_none());
        assert!(store.select_preferred_method("open_app", "notepad").unwrap().is_none());
    }

    #[test]
    fn cross_app_skill_transfer_requires_verified_success_and_preserves_safety() {
        let store = ExperienceStore::open_in_memory().unwrap();

        // 1. Unverified & verified-failure experiences MUST NOT transfer.
        store
            .record_experience(
                &NewExperienceInput {
                    task_id: "yt-unverified".into(),
                    user_request: "search flutter on youtube".into(),
                    interpreted_intent: "skill:search_and_select".into(),
                    app_name: "youtube".into(),
                    selected_method: "BrowserCdp".into(),
                    why_app: "test".into(),
                    why_method: "test".into(),
                    identified_element: String::new(),
                    verification_detail: "no".into(),
                    influenced_by_experience_id: None,
                    final_outcome: "succeeded".into(),
                    verified: false,
                    failure_category: None,
                    duration_ms: 10,
                },
                &[],
            )
            .unwrap();
        store
            .record_experience(
                &NewExperienceInput {
                    task_id: "yt-verified-fail".into(),
                    user_request: "search bad on youtube".into(),
                    interpreted_intent: "skill:search_and_select".into(),
                    app_name: "youtube".into(),
                    selected_method: "BrowserCdp".into(),
                    why_app: "test".into(),
                    why_method: "test".into(),
                    identified_element: String::new(),
                    verification_detail: "failed".into(),
                    influenced_by_experience_id: None,
                    final_outcome: "failed".into(),
                    verified: true,
                    failure_category: Some(FailureCategory::ElementUnavailable),
                    duration_ms: 10,
                },
                &[],
            )
            .unwrap();
        assert!(store
            .find_verified_skill_transfer("skill:search_and_select", "settings")
            .unwrap()
            .is_none());

        // 2. Verified successful experience from YouTube transfers to unseen Windows Settings.
        store
            .record_experience(
                &NewExperienceInput {
                    task_id: "yt-verified-ok".into(),
                    user_request: "search flutter on youtube".into(),
                    interpreted_intent: "skill:search_and_select".into(),
                    app_name: "youtube".into(),
                    selected_method: "BrowserCdp".into(),
                    why_app: "profile".into(),
                    why_method: "universal skill".into(),
                    identified_element: "Flutter Tutorial".into(),
                    verification_detail: "tab matched /watch?v=".into(),
                    influenced_by_experience_id: None,
                    final_outcome: "verified".into(),
                    verified: true,
                    failure_category: None,
                    duration_ms: 200,
                },
                &[],
            )
            .unwrap();
        assert!(!store
            .has_verified_skill_experience("skill:search_and_select", "settings")
            .unwrap());
        let tx = store
            .find_verified_skill_transfer("skill:search_and_select", "settings")
            .unwrap()
            .expect("should transfer verified YouTube skill to unseen Settings");
        assert_eq!(tx.task_id, "yt-verified-ok");
        assert_eq!(tx.app_name, "youtube");

        // 3. Transfer NEVER bypasses Safety Gateway for untrusted input_source.
        let eval = crate::safety_gateway::evaluate_action(
            &crate::safety_gateway::ActionEvaluationRequest {
                input_source: "untrusted_browser_dom".into(),
                user_task: "search Display in Windows Settings".into(),
                intended_operation: "search_and_select".into(),
                target_label: "Windows Settings".into(),
                target_object: "Display".into(),
                explicit_fresh_approval: false,
            },
        );
        assert_eq!(eval.decision, "block");
    }
}
