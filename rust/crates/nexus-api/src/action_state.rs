//! Phase 3.1: Persistent Action Execution State Machine & Idempotency Store.
//!
//! Strictly separates AI response regeneration from computer action execution:
//!   CREATED -> APPROVAL_REQUIRED -> APPROVED -> RUNNING -> SUCCEEDED | FAILED | CANCELLED | UNKNOWN
//!
//! Key safety invariants:
//! - `SUCCEEDED` is terminal: an action that already succeeded MUST NOT be re-run.
//! - `UNKNOWN` MUST NOT be auto-retried blindly (e.g., if the AI response failed after an action ran).
//! - Explicit retries are allowed ONLY from `FAILED` or `CANCELLED`.

use nexus_db::rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

static ACTION_ID_SEQ: AtomicU64 = AtomicU64::new(1);

pub type SharedActionStateStore = Arc<ActionStateStore>;

/// Result of inspecting real external state for an `UNKNOWN` action.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", content = "detail", rename_all = "snake_case")]
pub enum ReconciliationOutcome {
    ConfirmedSucceeded(String),
    ConfirmedFailed(String),
    StillUnknown(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ActionExecStatus {
    Created,
    ApprovalRequired,
    Approved,
    Running,
    Succeeded,
    Failed,
    Cancelled,
    Unknown,
}

impl ActionExecStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Created => "CREATED",
            Self::ApprovalRequired => "APPROVAL_REQUIRED",
            Self::Approved => "APPROVED",
            Self::Running => "RUNNING",
            Self::Succeeded => "SUCCEEDED",
            Self::Failed => "FAILED",
            Self::Cancelled => "CANCELLED",
            Self::Unknown => "UNKNOWN",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_uppercase().as_str() {
            "CREATED" => Some(Self::Created),
            "APPROVAL_REQUIRED" => Some(Self::ApprovalRequired),
            "APPROVED" => Some(Self::Approved),
            "RUNNING" => Some(Self::Running),
            "SUCCEEDED" => Some(Self::Succeeded),
            "FAILED" => Some(Self::Failed),
            "CANCELLED" => Some(Self::Cancelled),
            "UNKNOWN" => Some(Self::Unknown),
            _ => None,
        }
    }

    pub fn can_transition_to(&self, next: Self) -> bool {
        use ActionExecStatus::*;
        matches!(
            (self, next),
            (Created, ApprovalRequired)
                | (Created, Approved)
                | (Created, Running)
                | (Created, Cancelled)
                | (ApprovalRequired, Approved)
                | (ApprovalRequired, Cancelled)
                | (Approved, Running)
                | (Approved, Cancelled)
                | (Running, Succeeded)
                | (Running, Failed)
                | (Running, Cancelled)
                | (Running, Unknown)
        )
    }

    pub fn can_explicit_retry(&self) -> bool {
        matches!(self, Self::Failed | Self::Cancelled)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActionExecutionRecord {
    pub id: String,
    pub idempotency_key: Option<String>,
    pub action_kind: String,
    pub target: String,
    pub status: ActionExecStatus,
    pub result_summary: Option<String>,
    pub attempt_count: i64,
    pub created_at: Option<String>,
    pub updated_at: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CreateActionExecRequest {
    pub idempotency_key: Option<String>,
    pub action_kind: String,
    pub target: String,
    #[serde(default)]
    pub requires_approval: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct TransitionActionExecRequest {
    pub status: ActionExecStatus,
    pub result_summary: Option<String>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum ActionStateError {
    NotFound(String),
    Conflict(String),
    BadRequest(String),
    Db(String),
}

pub struct ActionStateStore {
    conn: Mutex<Connection>,
}

impl ActionStateStore {
    pub fn open_file(path: &Path) -> Result<Self, nexus_db::rusqlite::Error> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                let _ = std::fs::create_dir_all(parent);
            }
        }
        let conn = Connection::open(path)?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.busy_timeout(std::time::Duration::from_millis(5000))?;
        let store = Self {
            conn: Mutex::new(conn),
        };
        store.init_schema()?;
        Ok(store)
    }

    pub fn open_in_memory() -> Result<Self, nexus_db::rusqlite::Error> {
        let conn = Connection::open_in_memory()?;
        let store = Self {
            conn: Mutex::new(conn),
        };
        store.init_schema()?;
        Ok(store)
    }

    fn init_schema(&self) -> Result<(), nexus_db::rusqlite::Error> {
        let conn = self.conn.lock().expect("action_state mutex poisoned");
        conn.execute(
            "CREATE TABLE IF NOT EXISTS nexus_action_executions (
                id TEXT PRIMARY KEY,
                idempotency_key TEXT UNIQUE,
                action_kind TEXT NOT NULL,
                target TEXT NOT NULL,
                status TEXT NOT NULL,
                result_summary TEXT,
                attempt_count INTEGER NOT NULL DEFAULT 1,
                created_at TIMESTAMP DEFAULT CURRENT_TIMESTAMP,
                updated_at TIMESTAMP DEFAULT CURRENT_TIMESTAMP
            )",
            [],
        )?;
        Ok(())
    }

    pub fn create(&self, req: &CreateActionExecRequest) -> Result<ActionExecutionRecord, ActionStateError> {
        let kind = req.action_kind.trim();
        if kind.is_empty() {
            return Err(ActionStateError::BadRequest("action_kind cannot be empty".into()));
        }
        let clean_key = req
            .idempotency_key
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);

        let conn = self.conn.lock().expect("action_state mutex poisoned");
        if let Some(ref key) = clean_key {
            if let Some(existing) = fetch_by_idempotency(&conn, key)? {
                return Err(ActionStateError::Conflict(format!(
                    "Duplicate idempotency_key '{key}' already recorded as {} ({})",
                    existing.id,
                    existing.status.as_str()
                )));
            }
        }

        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let seq = ACTION_ID_SEQ.fetch_add(1, Ordering::Relaxed);
        let id = format!("act_{:x}_{seq}", nanos & 0xFFFF_FFFF_FFFF);
        let initial = if req.requires_approval {
            ActionExecStatus::ApprovalRequired
        } else {
            ActionExecStatus::Created
        };

        conn.execute(
            "INSERT INTO nexus_action_executions (id, idempotency_key, action_kind, target, status, attempt_count)
             VALUES (?1, ?2, ?3, ?4, ?5, 1)",
            params![id, clean_key, kind, req.target, initial.as_str()],
        )
        .map_err(|e| ActionStateError::Db(e.to_string()))?;

        fetch_by_id(&conn, &id)?.ok_or_else(|| ActionStateError::Db("Insert failed".into()))
    }

    pub fn list(&self, limit: usize) -> Result<Vec<ActionExecutionRecord>, ActionStateError> {
        let conn = self.conn.lock().expect("action_state mutex poisoned");
        let lim = limit.clamp(1, 200) as i64;
        let mut stmt = conn
            .prepare(
                "SELECT id, idempotency_key, action_kind, target, status, result_summary,
                        attempt_count, created_at, updated_at
                 FROM nexus_action_executions
                 ORDER BY updated_at DESC, rowid DESC
                 LIMIT ?1",
            )
            .map_err(|e| ActionStateError::Db(e.to_string()))?;
        let rows = stmt
            .query_map(params![lim], map_row)
            .map_err(|e| ActionStateError::Db(e.to_string()))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| ActionStateError::Db(e.to_string()))?;
        Ok(rows)
    }

    pub fn transition(
        &self,
        id: &str,
        req: &TransitionActionExecRequest,
    ) -> Result<ActionExecutionRecord, ActionStateError> {
        let conn = self.conn.lock().expect("action_state mutex poisoned");
        let current = fetch_by_id(&conn, id)?
            .ok_or_else(|| ActionStateError::NotFound(format!("Action '{id}' not found")))?;
        if !current.status.can_transition_to(req.status) {
            return Err(ActionStateError::Conflict(format!(
                "Invalid state transition {} -> {} for action '{id}'",
                current.status.as_str(),
                req.status.as_str()
            )));
        }
        conn.execute(
            "UPDATE nexus_action_executions
             SET status = ?1, result_summary = COALESCE(?2, result_summary), updated_at = CURRENT_TIMESTAMP
             WHERE id = ?3",
            params![req.status.as_str(), req.result_summary, id],
        )
        .map_err(|e| ActionStateError::Db(e.to_string()))?;
        fetch_by_id(&conn, id)?.ok_or_else(|| ActionStateError::Db("Readback failed".into()))
    }

    /// Explicitly retry a `FAILED` or `CANCELLED` action.
    /// Rejects `SUCCEEDED` (never repeat!) and `UNKNOWN` (inspect first!).
    pub fn retry(&self, id: &str) -> Result<ActionExecutionRecord, ActionStateError> {
        let conn = self.conn.lock().expect("action_state mutex poisoned");
        let current = fetch_by_id(&conn, id)?
            .ok_or_else(|| ActionStateError::NotFound(format!("Action '{id}' not found")))?;
        if !current.status.can_explicit_retry() {
            return Err(ActionStateError::Conflict(format!(
                "Cannot retry action '{id}' in state {}. Only FAILED or CANCELLED actions may be retried.",
                current.status.as_str()
            )));
        }
        conn.execute(
            "UPDATE nexus_action_executions
             SET status = 'RUNNING', attempt_count = attempt_count + 1, updated_at = CURRENT_TIMESTAMP
             WHERE id = ?1",
            params![id],
        )
        .map_err(|e| ActionStateError::Db(e.to_string()))?;
        fetch_by_id(&conn, id)?.ok_or_else(|| ActionStateError::Db("Readback failed".into()))
    }

    pub fn get(&self, id: &str) -> Result<Option<ActionExecutionRecord>, ActionStateError> {
        let conn = self.conn.lock().expect("action_state mutex poisoned");
        fetch_by_id(&conn, id)
    }

    pub fn get_by_idempotency_key(
        &self,
        key: &str,
    ) -> Result<Option<ActionExecutionRecord>, ActionStateError> {
        let clean = key.trim();
        if clean.is_empty() {
            return Ok(None);
        }
        let conn = self.conn.lock().expect("action_state mutex poisoned");
        fetch_by_idempotency(&conn, clean)
    }

    /// Resolve an `UNKNOWN` action ONLY after inspecting real external state.
    /// Never blindly converts `UNKNOWN` to `RUNNING` or retries it.
    pub fn resolve_unknown(
        &self,
        id: &str,
        outcome: &ReconciliationOutcome,
    ) -> Result<ActionExecutionRecord, ActionStateError> {
        let conn = self.conn.lock().expect("action_state mutex poisoned");
        let current = fetch_by_id(&conn, id)?
            .ok_or_else(|| ActionStateError::NotFound(format!("Action '{id}' not found")))?;
        if current.status != ActionExecStatus::Unknown {
            return Err(ActionStateError::Conflict(format!(
                "Cannot reconcile action '{id}' in state {}. Only UNKNOWN actions may be reconciled.",
                current.status.as_str()
            )));
        }
        let (next_status, detail) = match outcome {
            ReconciliationOutcome::ConfirmedSucceeded(d) => (ActionExecStatus::Succeeded, d.as_str()),
            ReconciliationOutcome::ConfirmedFailed(d) => (ActionExecStatus::Failed, d.as_str()),
            ReconciliationOutcome::StillUnknown(d) => (ActionExecStatus::Unknown, d.as_str()),
        };
        conn.execute(
            "UPDATE nexus_action_executions
             SET status = ?1, result_summary = ?2, updated_at = CURRENT_TIMESTAMP
             WHERE id = ?3",
            params![next_status.as_str(), detail, id],
        )
        .map_err(|e| ActionStateError::Db(e.to_string()))?;
        fetch_by_id(&conn, id)?.ok_or_else(|| ActionStateError::Db("Readback failed".into()))
    }

    /// Remove a pre-committed `RUNNING` placeholder when the router confirmed
    /// NO external side effect was started (e.g. routed to chat or needs approval).
    pub fn discard_unstarted(&self, id: &str) -> Result<(), ActionStateError> {
        let conn = self.conn.lock().expect("action_state mutex poisoned");
        conn.execute(
            "DELETE FROM nexus_action_executions WHERE id = ?1 AND status = 'RUNNING'",
            params![id],
        )
        .map_err(|e| ActionStateError::Db(e.to_string()))?;
        Ok(())
    }

    /// Update metadata (`action_kind`, `target`) after the router identifies the concrete step.
    pub fn update_target_metadata(
        &self,
        id: &str,
        action_kind: &str,
        target: &str,
    ) -> Result<(), ActionStateError> {
        let conn = self.conn.lock().expect("action_state mutex poisoned");
        conn.execute(
            "UPDATE nexus_action_executions
             SET action_kind = ?1, target = ?2, updated_at = CURRENT_TIMESTAMP
             WHERE id = ?3",
            params![action_kind, target, id],
        )
        .map_err(|e| ActionStateError::Db(e.to_string()))?;
        Ok(())
    }

    /// Crash/restart reconciliation: any action left in `RUNNING` from a previous
    /// process is moved to `UNKNOWN` so it is NEVER blindly repeated on restart.
    pub fn reconcile_interrupted_running(&self) -> Result<usize, ActionStateError> {
        let conn = self.conn.lock().expect("action_state mutex poisoned");
        let updated = conn
            .execute(
                "UPDATE nexus_action_executions
                 SET status = 'UNKNOWN',
                     result_summary = COALESCE(result_summary, 'Interrupted by restart — inspect state before retrying.'),
                     updated_at = CURRENT_TIMESTAMP
                 WHERE status = 'RUNNING'",
                [],
            )
            .map_err(|e| ActionStateError::Db(e.to_string()))?;
        Ok(updated)
    }
}

/// Operation-specific reconciliation for `file_move`:
/// inspects both source and destination paths instead of guessing.
pub fn reconcile_file_move(src: &Path, dst: &Path) -> ReconciliationOutcome {
    let src_exists = src.exists();
    let dst_exists = dst.exists();
    match (src_exists, dst_exists) {
        (false, true) => ReconciliationOutcome::ConfirmedSucceeded(format!(
            "File move confirmed: source '{}' is gone and destination '{}' exists.",
            src.display(),
            dst.display()
        )),
        (true, false) => ReconciliationOutcome::ConfirmedFailed(format!(
            "File move did not complete: source '{}' still exists and destination '{}' is absent.",
            src.display(),
            dst.display()
        )),
        (true, true) => ReconciliationOutcome::StillUnknown(format!(
            "Ambiguous file move: both source '{}' and destination '{}' exist. Manual check required.",
            src.display(),
            dst.display()
        )),
        (false, false) => ReconciliationOutcome::StillUnknown(format!(
            "Inconclusive file move: neither source '{}' nor destination '{}' exists.",
            src.display(),
            dst.display()
        )),
    }
}

/// Operation-specific reconciliation for `open_app` / `open_app_learned`:
/// inspects live window titles and/or running process names.
pub fn reconcile_app_launch(
    target: &str,
    window_titles: Option<&[String]>,
    process_names: Option<&[String]>,
) -> ReconciliationOutcome {
    let needle = target.trim().to_ascii_lowercase();
    if needle.is_empty() {
        return ReconciliationOutcome::StillUnknown("Empty target app name.".into());
    }
    if window_titles.is_none() && process_names.is_none() {
        return ReconciliationOutcome::StillUnknown(format!(
            "Could not inspect windows or processes for '{target}'."
        ));
    }
    if let Some(titles) = window_titles {
        if let Some(hit) = titles.iter().find(|t| t.to_ascii_lowercase().contains(&needle)) {
            return ReconciliationOutcome::ConfirmedSucceeded(format!(
                "Application launch confirmed: window '{hit}' is open."
            ));
        }
    }
    if let Some(procs) = process_names {
        if let Some(hit) = procs.iter().find(|p| p.to_ascii_lowercase().contains(&needle)) {
            return ReconciliationOutcome::ConfirmedSucceeded(format!(
                "Application launch confirmed: process '{hit}' is running."
            ));
        }
    }
    ReconciliationOutcome::ConfirmedFailed(format!(
        "Application '{target}' was not found in open windows or running processes."
    ))
}

fn normalize_url_for_compare(raw: &str) -> String {
    raw.trim()
        .trim_end_matches('/')
        .to_ascii_lowercase()
}

/// Operation-specific reconciliation for browser navigation:
/// inspects open tab URLs rather than assuming navigation succeeded.
pub fn reconcile_browser_navigation(
    expected_url: &str,
    open_tab_urls: Option<&[String]>,
) -> ReconciliationOutcome {
    let needle = normalize_url_for_compare(expected_url);
    if needle.is_empty() {
        return ReconciliationOutcome::StillUnknown("Empty expected URL.".into());
    }
    let Some(urls) = open_tab_urls else {
        return ReconciliationOutcome::StillUnknown(format!(
            "Browser tab state unavailable to verify '{expected_url}'."
        ));
    };
    if let Some(hit) = urls.iter().find(|u| {
        let norm = normalize_url_for_compare(u);
        norm == needle || norm.starts_with(&needle)
    }) {
        return ReconciliationOutcome::ConfirmedSucceeded(format!(
            "Browser navigation confirmed: tab URL '{hit}' matches '{expected_url}'."
        ));
    }
    ReconciliationOutcome::ConfirmedFailed(format!(
        "Expected URL '{expected_url}' was not found among {} open tab(s).",
        urls.len()
    ))
}

/// Parse a `file_move` target formatted as `"<src> -> <dst>"` (or JSON `{"source":"...","destination":"..."}`).
pub fn parse_move_target(target: &str) -> Option<(std::path::PathBuf, std::path::PathBuf)> {
    let trimmed = target.trim();
    if trimmed.starts_with('{') {
        let v: serde_json::Value = serde_json::from_str(trimmed).ok()?;
        let src = v.get("source")?.as_str()?;
        let dst = v.get("destination")?.as_str()?;
        return Some((src.into(), dst.into()));
    }
    let (src, dst) = trimmed.split_once("->")?;
    let s = src.trim();
    let d = dst.trim();
    if s.is_empty() || d.is_empty() {
        return None;
    }
    Some((s.into(), d.into()))
}

fn fetch_by_id(conn: &Connection, id: &str) -> Result<Option<ActionExecutionRecord>, ActionStateError> {
    conn.query_row(
        "SELECT id, idempotency_key, action_kind, target, status, result_summary,
                attempt_count, created_at, updated_at
         FROM nexus_action_executions WHERE id = ?1",
        params![id],
        map_row,
    )
    .optional()
    .map_err(|e| ActionStateError::Db(e.to_string()))
}

fn fetch_by_idempotency(
    conn: &Connection,
    key: &str,
) -> Result<Option<ActionExecutionRecord>, ActionStateError> {
    conn.query_row(
        "SELECT id, idempotency_key, action_kind, target, status, result_summary,
                attempt_count, created_at, updated_at
         FROM nexus_action_executions WHERE idempotency_key = ?1",
        params![key],
        map_row,
    )
    .optional()
    .map_err(|e| ActionStateError::Db(e.to_string()))
}

fn map_row(r: &nexus_db::rusqlite::Row<'_>) -> Result<ActionExecutionRecord, nexus_db::rusqlite::Error> {
    let status_raw: String = r.get(4)?;
    Ok(ActionExecutionRecord {
        id: r.get(0)?,
        idempotency_key: r.get(1)?,
        action_kind: r.get(2)?,
        target: r.get(3)?,
        status: ActionExecStatus::parse(&status_raw).unwrap_or(ActionExecStatus::Unknown),
        result_summary: r.get(5)?,
        attempt_count: r.get(6)?,
        created_at: r.get(7)?,
        updated_at: r.get(8)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn succeeded_is_terminal_and_duplicate_idempotency_key_blocked() {
        let store = ActionStateStore::open_in_memory().unwrap();
        let a = store
            .create(&CreateActionExecRequest {
                idempotency_key: Some("email-send-1".into()),
                action_kind: "send_email".into(),
                target: "teacher@example.com".into(),
                requires_approval: true,
            })
            .unwrap();
        assert_eq!(a.status, ActionExecStatus::ApprovalRequired);

        // Duplicate key rejected
        assert!(matches!(
            store.create(&CreateActionExecRequest {
                idempotency_key: Some("email-send-1".into()),
                action_kind: "send_email".into(),
                target: "teacher@example.com".into(),
                requires_approval: true,
            }),
            Err(ActionStateError::Conflict(_))
        ));

        let a = store
            .transition(
                &a.id,
                &TransitionActionExecRequest {
                    status: ActionExecStatus::Approved,
                    result_summary: None,
                },
            )
            .unwrap();
        let a = store
            .transition(
                &a.id,
                &TransitionActionExecRequest {
                    status: ActionExecStatus::Running,
                    result_summary: None,
                },
            )
            .unwrap();
        let a = store
            .transition(
                &a.id,
                &TransitionActionExecRequest {
                    status: ActionExecStatus::Succeeded,
                    result_summary: Some("Sent OK".into()),
                },
            )
            .unwrap();
        assert_eq!(a.status, ActionExecStatus::Succeeded);

        // Regenerate / accidental retry on SUCCEEDED MUST be refused!
        assert!(matches!(store.retry(&a.id), Err(ActionStateError::Conflict(_))));
        assert!(matches!(
            store.transition(
                &a.id,
                &TransitionActionExecRequest {
                    status: ActionExecStatus::Running,
                    result_summary: None,
                },
            ),
            Err(ActionStateError::Conflict(_))
        ));
    }

    #[test]
    fn failed_allows_explicit_retry_but_unknown_refuses_blind_retry() {
        let store = ActionStateStore::open_in_memory().unwrap();
        let f = store
            .create(&CreateActionExecRequest {
                idempotency_key: None,
                action_kind: "open_app".into(),
                target: "spotify".into(),
                requires_approval: false,
            })
            .unwrap();
        store
            .transition(
                &f.id,
                &TransitionActionExecRequest {
                    status: ActionExecStatus::Running,
                    result_summary: None,
                },
            )
            .unwrap();
        store
            .transition(
                &f.id,
                &TransitionActionExecRequest {
                    status: ActionExecStatus::Failed,
                    result_summary: Some("Timed out".into()),
                },
            )
            .unwrap();
        let retried = store.retry(&f.id).unwrap();
        assert_eq!(retried.status, ActionExecStatus::Running);
        assert_eq!(retried.attempt_count, 2);

        let u = store
            .create(&CreateActionExecRequest {
                idempotency_key: None,
                action_kind: "file_move".into(),
                target: "report.pdf".into(),
                requires_approval: false,
            })
            .unwrap();
        store
            .transition(
                &u.id,
                &TransitionActionExecRequest {
                    status: ActionExecStatus::Running,
                    result_summary: None,
                },
            )
            .unwrap();
        store
            .transition(
                &u.id,
                &TransitionActionExecRequest {
                    status: ActionExecStatus::Unknown,
                    result_summary: Some("Crash during response".into()),
                },
            )
            .unwrap();
        assert!(matches!(store.retry(&u.id), Err(ActionStateError::Conflict(_))));
    }

    #[test]
    fn startup_reconciliation_marks_interrupted_running_as_unknown() {
        let store = ActionStateStore::open_in_memory().unwrap();
        let rec = store
            .create(&CreateActionExecRequest {
                idempotency_key: Some("crash-step-4".into()),
                action_kind: "open_app".into(),
                target: "Chrome".into(),
                requires_approval: false,
            })
            .unwrap();
        store
            .transition(
                &rec.id,
                &TransitionActionExecRequest {
                    status: ActionExecStatus::Running,
                    result_summary: None,
                },
            )
            .unwrap();

        let reconciled = store.reconcile_interrupted_running().unwrap();
        assert_eq!(reconciled, 1);

        let rows = store.list(10).unwrap();
        assert_eq!(rows[0].status, ActionExecStatus::Unknown);
        assert!(matches!(store.retry(&rec.id), Err(ActionStateError::Conflict(_))));
    }

    #[test]
    fn crash_after_action_succeeds_before_db_update_reconciles_from_unknown() {
        let dir = std::env::temp_dir().join(format!(
            "nexus_crash_rec_{}",
            SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let db_path = dir.join("actions.db");
        let src = dir.join("draft.txt");
        let dst = dir.join("final.txt");
        std::fs::write(&src, "hello").unwrap();

        // 1. Process A commits RUNNING before side effect, performs move, then "crashes" before DB update.
        let action_id = {
            let store = ActionStateStore::open_file(&db_path).unwrap();
            let rec = store
                .create(&CreateActionExecRequest {
                    idempotency_key: Some("move-draft-1".into()),
                    action_kind: "file_move".into(),
                    target: format!("{} -> {}", src.display(), dst.display()),
                    requires_approval: false,
                })
                .unwrap();
            store
                .transition(
                    &rec.id,
                    &TransitionActionExecRequest {
                        status: ActionExecStatus::Running,
                        result_summary: None,
                    },
                )
                .unwrap();
            // External side effect succeeds BEFORE DB update:
            std::fs::rename(&src, &dst).unwrap();
            // Simulated crash: drop store without marking SUCCEEDED.
            rec.id
        };

        // 2. Process B restarts: RUNNING -> UNKNOWN, never blindly retried.
        let store = ActionStateStore::open_file(&db_path).unwrap();
        assert_eq!(store.reconcile_interrupted_running().unwrap(), 1);
        assert_eq!(store.get(&action_id).unwrap().unwrap().status, ActionExecStatus::Unknown);
        assert!(matches!(store.retry(&action_id), Err(ActionStateError::Conflict(_))));

        // 3. Operation-specific reconciliation inspects source & destination -> ConfirmedSucceeded.
        let (parsed_src, parsed_dst) = parse_move_target(&store.get(&action_id).unwrap().unwrap().target).unwrap();
        let outcome = reconcile_file_move(&parsed_src, &parsed_dst);
        let resolved = store.resolve_unknown(&action_id, &outcome).unwrap();
        assert_eq!(resolved.status, ActionExecStatus::Succeeded);
        // Terminal: still cannot retry!
        assert!(matches!(store.retry(&action_id), Err(ActionStateError::Conflict(_))));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn duplicate_request_after_success_prevents_second_execution() {
        let store = ActionStateStore::open_in_memory().unwrap();
        let mut executions = 0usize;

        let mut run_once = |key: &str| {
            if let Some(existing) = store.get_by_idempotency_key(key).unwrap() {
                if existing.status == ActionExecStatus::Succeeded {
                    return existing;
                }
            }
            let rec = store
                .create(&CreateActionExecRequest {
                    idempotency_key: Some(key.into()),
                    action_kind: "open_url".into(),
                    target: "https://example.com".into(),
                    requires_approval: false,
                })
                .unwrap();
            store
                .transition(
                    &rec.id,
                    &TransitionActionExecRequest {
                        status: ActionExecStatus::Running,
                        result_summary: None,
                    },
                )
                .unwrap();
            executions += 1;
            store
                .transition(
                    &rec.id,
                    &TransitionActionExecRequest {
                        status: ActionExecStatus::Succeeded,
                        result_summary: Some("Opened".into()),
                    },
                )
                .unwrap()
        };

        let first = run_once("dup-req-42");
        let second = run_once("dup-req-42");
        assert_eq!(executions, 1);
        assert_eq!(first.id, second.id);
        assert_eq!(second.status, ActionExecStatus::Succeeded);
    }

    #[test]
    fn crash_during_file_move_inspects_source_and_destination() {
        let dir = std::env::temp_dir().join(format!(
            "nexus_fm_rec_{}",
            SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("a.txt");
        let dst = dir.join("b.txt");

        // Neither exists -> StillUnknown
        assert!(matches!(reconcile_file_move(&src, &dst), ReconciliationOutcome::StillUnknown(_)));

        // Source only -> ConfirmedFailed
        std::fs::write(&src, "data").unwrap();
        assert!(matches!(reconcile_file_move(&src, &dst), ReconciliationOutcome::ConfirmedFailed(_)));

        // Both exist (partial copy / conflict) -> StillUnknown
        std::fs::write(&dst, "data").unwrap();
        assert!(matches!(reconcile_file_move(&src, &dst), ReconciliationOutcome::StillUnknown(_)));

        // Destination only (moved) -> ConfirmedSucceeded
        std::fs::remove_file(&src).unwrap();
        assert!(matches!(reconcile_file_move(&src, &dst), ReconciliationOutcome::ConfirmedSucceeded(_)));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn crash_during_app_launch_inspects_process_and_window() {
        let windows = vec!["Google Chrome - New Tab".to_string()];
        let procs = vec!["spotify.exe".to_string()];

        assert!(matches!(
            reconcile_app_launch("Chrome", Some(&windows), None),
            ReconciliationOutcome::ConfirmedSucceeded(_)
        ));
        assert!(matches!(
            reconcile_app_launch("Spotify", Some(&windows), Some(&procs)),
            ReconciliationOutcome::ConfirmedSucceeded(_)
        ));
        assert!(matches!(
            reconcile_app_launch("Calculator", Some(&windows), Some(&procs)),
            ReconciliationOutcome::ConfirmedFailed(_)
        ));
        assert!(matches!(
            reconcile_app_launch("Chrome", None, None),
            ReconciliationOutcome::StillUnknown(_)
        ));
    }

    #[test]
    fn crash_during_browser_navigation_inspects_tab_and_url() {
        let tabs = vec![
            "https://docs.flutter.dev/".to_string(),
            "https://github.com/trending".to_string(),
        ];

        assert!(matches!(
            reconcile_browser_navigation("https://docs.flutter.dev", Some(&tabs)),
            ReconciliationOutcome::ConfirmedSucceeded(_)
        ));
        assert!(matches!(
            reconcile_browser_navigation("https://example.org", Some(&tabs)),
            ReconciliationOutcome::ConfirmedFailed(_)
        ));
        assert!(matches!(
            reconcile_browser_navigation("https://docs.flutter.dev", None),
            ReconciliationOutcome::StillUnknown(_)
        ));
    }
}
