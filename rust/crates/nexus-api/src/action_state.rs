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
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

pub type SharedActionStateStore = Arc<ActionStateStore>;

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
        let id = format!("act_{:x}", nanos & 0xFFFF_FFFF_FFFF);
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
}
