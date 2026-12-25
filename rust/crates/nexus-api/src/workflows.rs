//! Pure-Rust Adaptive Workflow Memory & Application/Website Registry.
//!
//! Uses SQLite (via `nexus-db` bundled `rusqlite`) so learned workflows and
//! user-registered apps/websites persist locally with ZERO Python dependency.
//!
//! Core invariants:
//! - Learning permission != execution permission.
//! - Sensitive steps (`delete`, `move`, `rename`, `edit`, `send`, `purchase`,
//!   `install`, `admin`) ALWAYS set `requires_fresh_approval = true` on reuse.
//! - Never store passwords, cookies, or private document contents.

use serde::{Deserialize, Serialize};
use std::path::Path;
use std::sync::{Arc, Mutex};

const SENSITIVE_ACTION_KEYWORDS: &[&str] = &[
    "delete",
    "remove",
    "move",
    "rename",
    "edit",
    "overwrite",
    "send",
    "email",
    "purchase",
    "buy",
    "pay",
    "checkout",
    "install",
    "uninstall",
    "admin",
];

pub fn step_requires_fresh_approval(action: &str, target: &str) -> bool {
    let combined = format!("{action} {target}").to_ascii_lowercase();
    SENSITIVE_ACTION_KEYWORDS
        .iter()
        .any(|kw| combined.contains(kw))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RegistryEntry {
    pub id: i64,
    pub name: String,
    pub kind: String, // "exe" | "url" | "protocol"
    pub target: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkflowStep {
    pub action: String,
    pub target: String,
    #[serde(default)]
    pub preferred_method: String, // "semantic" | "accessibility" | "visual" | "coordinates"
    #[serde(default)]
    pub fallback_method: String,
    #[serde(default)]
    pub requires_fresh_approval: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SavedWorkflow {
    pub id: i64,
    pub name: String,
    pub app_name: String,
    pub intent: String,
    pub version: i64,
    pub confidence: f64,
    pub verified_count: i64,
    pub failure_count: i64,
    pub steps: Vec<WorkflowStep>,
}

/// Normalize & validate recorded task steps into reusable `WorkflowStep`s.
/// Strictly maps known safe orchestrator actions onto `ALLOWED_PLAN_ACTIONS`,
/// rejects disallowed actions (e.g. raw shell), and enforces fresh approval on sensitive steps.
pub fn convert_recorded_steps(raw_steps: &[(String, String, String)]) -> Result<Vec<WorkflowStep>, String> {
    let mut out = Vec::new();
    for (action_raw, target_raw, method_raw) in raw_steps {
        let low = action_raw.trim().to_ascii_lowercase();
        let mapped = match low.as_str() {
            "open_app" | "launch_discovered_app" | "launch_app" | "open_exe" => "open_app",
            "open_url" | "open_https" | "navigate" | "open_website" => "open_url",
            "search_web" | "web_search" | "search" => "search_web",
            "search_song" | "play_song" | "play_media" => "search_song",
            "focus_search" => "focus_search",
            "type_text" | "type" => "type_text",
            "press_key" | "hotkey" => "press_key",
            "click_target" | "smart_click" | "click" => "click_target",
            "click_play" => "click_play",
            "wait_window" => "wait_window",
            "verify_state" | "verify_window" => "verify_state",
            "move_file" => "move_file",
            "rename_file" => "rename_file",
            "edit_file" => "edit_file",
            "delete_file" => "delete_file",
            "send_message" => "send_message",
            _ => continue,
        };
        let target = target_raw.trim().to_string();
        if target.is_empty() {
            continue;
        }
        if mapped == "open_url" && !target.starts_with("https://") {
            return Err(format!("Refusing to record non-HTTPS URL step: '{target}'"));
        }
        let method = method_raw.trim();
        let preferred_method = if method.is_empty() {
            "accessibility".to_string()
        } else {
            method.to_string()
        };
        let requires_fresh_approval = step_requires_fresh_approval(mapped, &target);
        out.push(WorkflowStep {
            action: mapped.to_string(),
            target,
            preferred_method,
            fallback_method: "visual".to_string(),
            requires_fresh_approval,
        });
    }
    if out.is_empty() {
        return Err("No recordable safe workflow steps found in this task.".to_string());
    }
    Ok(out)
}

/// Replaces `{param}` placeholders in step targets and re-enforces fresh-approval flags.
pub fn instantiate_steps(
    steps: &[WorkflowStep],
    params: &std::collections::HashMap<String, String>,
) -> Vec<WorkflowStep> {
    steps
        .iter()
        .map(|s| {
            let mut target = s.target.clone();
            for (k, v) in params {
                let token = format!("{{{k}}}");
                target = target.replace(&token, v);
            }
            let requires_fresh_approval =
                s.requires_fresh_approval || step_requires_fresh_approval(&s.action, &target);
            WorkflowStep {
                action: s.action.clone(),
                target,
                preferred_method: if s.preferred_method.is_empty() {
                    "accessibility".to_string()
                } else {
                    s.preferred_method.clone()
                },
                fallback_method: if s.fallback_method.is_empty() {
                    "visual".to_string()
                } else {
                    s.fallback_method.clone()
                },
                requires_fresh_approval,
            }
        })
        .collect()
}

pub struct WorkflowStore {
    conn: Mutex<nexus_db::rusqlite::Connection>,
}

impl WorkflowStore {
    pub fn open_file(path: &Path) -> Result<Self, String> {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let conn = nexus_db::rusqlite::Connection::open(path)
            .map_err(|e| format!("Failed to open workflow DB: {e}"))?;
        let store = Self {
            conn: Mutex::new(conn),
        };
        store.init_schema()?;
        Ok(store)
    }

    pub fn open_in_memory() -> Result<Self, String> {
        let conn = nexus_db::rusqlite::Connection::open_in_memory()
            .map_err(|e| format!("Failed to open in-memory workflow DB: {e}"))?;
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
            CREATE TABLE IF NOT EXISTS nexus_registry_apps (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                name TEXT NOT NULL UNIQUE,
                kind TEXT NOT NULL,
                target TEXT NOT NULL,
                updated_at TEXT DEFAULT CURRENT_TIMESTAMP
            );
            CREATE TABLE IF NOT EXISTS nexus_workflows (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                name TEXT NOT NULL UNIQUE,
                app_name TEXT NOT NULL,
                intent TEXT NOT NULL,
                version INTEGER NOT NULL DEFAULT 1,
                confidence REAL NOT NULL DEFAULT 0.6,
                verified_count INTEGER NOT NULL DEFAULT 1,
                failure_count INTEGER NOT NULL DEFAULT 0,
                steps_json TEXT NOT NULL,
                updated_at TEXT DEFAULT CURRENT_TIMESTAMP
            );
            CREATE TABLE IF NOT EXISTS nexus_user_corrections (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                kind TEXT NOT NULL,
                wrong_text TEXT NOT NULL,
                right_text TEXT NOT NULL,
                service TEXT NOT NULL DEFAULT 'any',
                use_count INTEGER NOT NULL DEFAULT 0,
                updated_at TEXT DEFAULT CURRENT_TIMESTAMP,
                UNIQUE(kind, wrong_text, service)
            );
            CREATE TABLE IF NOT EXISTS nexus_workflow_runs (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                workflow_id INTEGER NOT NULL,
                workflow_version INTEGER NOT NULL DEFAULT 1,
                idempotency_key TEXT UNIQUE,
                status TEXT NOT NULL,
                params_json TEXT NOT NULL DEFAULT '{}',
                snapshot_steps_json TEXT NOT NULL DEFAULT '[]',
                next_step_index INTEGER NOT NULL DEFAULT 0,
                steps_result_json TEXT NOT NULL DEFAULT '[]',
                error_summary TEXT,
                created_at TEXT DEFAULT CURRENT_TIMESTAMP,
                FOREIGN KEY (workflow_id) REFERENCES nexus_workflows(id) ON DELETE CASCADE
            );
            CREATE TABLE IF NOT EXISTS nexus_approval_challenges (
                token TEXT PRIMARY KEY,
                run_id INTEGER NOT NULL,
                step_number INTEGER NOT NULL,
                action TEXT NOT NULL,
                target TEXT NOT NULL,
                expires_at_epoch INTEGER NOT NULL,
                consumed INTEGER NOT NULL DEFAULT 0,
                FOREIGN KEY (run_id) REFERENCES nexus_workflow_runs(id) ON DELETE CASCADE
            );
            ",
        )
        .map_err(|e| format!("Failed to initialize workflow schema: {e}"))?;
        // Safe migrations for pre-Phase-3.1 databases.
        let _ = conn.execute("ALTER TABLE nexus_workflow_runs ADD COLUMN workflow_version INTEGER NOT NULL DEFAULT 1", []);
        let _ = conn.execute("ALTER TABLE nexus_workflow_runs ADD COLUMN idempotency_key TEXT", []);
        let _ = conn.execute("ALTER TABLE nexus_workflow_runs ADD COLUMN snapshot_steps_json TEXT NOT NULL DEFAULT '[]'", []);
        let _ = conn.execute("ALTER TABLE nexus_workflow_runs ADD COLUMN next_step_index INTEGER NOT NULL DEFAULT 0", []);
        Ok(())
    }

    pub fn upsert_registry(&self, name: &str, kind: &str, target: &str) -> Result<RegistryEntry, String> {
        let clean_name = name.trim();
        let clean_kind = kind.trim().to_ascii_lowercase();
        let clean_target = target.trim();
        if clean_name.is_empty() || clean_target.is_empty() {
            return Err("Name and target are required.".to_string());
        }
        if !matches!(clean_kind.as_str(), "exe" | "url" | "protocol") {
            return Err("kind must be 'exe', 'url', or 'protocol'.".to_string());
        }
        if clean_kind == "url" && !clean_target.starts_with("https://") {
            return Err("Registered website URLs must start with https://.".to_string());
        }
        let conn = self.conn.lock().map_err(|_| "DB lock poisoned".to_string())?;
        conn.execute(
            "INSERT INTO nexus_registry_apps (name, kind, target) VALUES (?1, ?2, ?3)
             ON CONFLICT(name) DO UPDATE SET kind = excluded.kind, target = excluded.target, updated_at = CURRENT_TIMESTAMP",
            nexus_db::rusqlite::params![clean_name, clean_kind, clean_target],
        )
        .map_err(|e| format!("Failed to save registry entry: {e}"))?;
        let id: i64 = conn
            .query_row(
                "SELECT id FROM nexus_registry_apps WHERE name = ?1",
                [clean_name],
                |r| r.get(0),
            )
            .map_err(|e| format!("Failed to fetch registry id: {e}"))?;
        Ok(RegistryEntry {
            id,
            name: clean_name.to_string(),
            kind: clean_kind,
            target: clean_target.to_string(),
        })
    }

    pub fn list_registry(&self) -> Result<Vec<RegistryEntry>, String> {
        let conn = self.conn.lock().map_err(|_| "DB lock poisoned".to_string())?;
        let mut stmt = conn
            .prepare("SELECT id, name, kind, target FROM nexus_registry_apps ORDER BY name ASC")
            .map_err(|e| format!("Query failed: {e}"))?;
        let rows = stmt
            .query_map([], |r| {
                Ok(RegistryEntry {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    kind: r.get(2)?,
                    target: r.get(3)?,
                })
            })
            .map_err(|e| format!("Map failed: {e}"))?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|e| format!("Row read failed: {e}"))
    }

    pub fn delete_registry(&self, id: i64) -> Result<bool, String> {
        let conn = self.conn.lock().map_err(|_| "DB lock poisoned".to_string())?;
        let n = conn
            .execute("DELETE FROM nexus_registry_apps WHERE id = ?1", [id])
            .map_err(|e| format!("Delete failed: {e}"))?;
        Ok(n > 0)
    }

    pub fn save_workflow(
        &self,
        name: &str,
        app_name: &str,
        intent: &str,
        steps: Vec<WorkflowStep>,
    ) -> Result<SavedWorkflow, String> {
        let clean_name = name.trim();
        if clean_name.is_empty() || steps.is_empty() {
            return Err("Workflow name and at least one step are required.".to_string());
        }
        let enforced_steps: Vec<WorkflowStep> = steps
            .into_iter()
            .map(|mut s| {
                s.requires_fresh_approval =
                    s.requires_fresh_approval || step_requires_fresh_approval(&s.action, &s.target);
                if s.preferred_method.is_empty() {
                    s.preferred_method = "accessibility".to_string();
                }
                if s.fallback_method.is_empty() {
                    s.fallback_method = "visual".to_string();
                }
                s
            })
            .collect();
        let steps_json =
            serde_json::to_string(&enforced_steps).map_err(|e| format!("JSON encode error: {e}"))?;
        let conn = self.conn.lock().map_err(|_| "DB lock poisoned".to_string())?;
        conn.execute(
            "INSERT INTO nexus_workflows (name, app_name, intent, version, confidence, verified_count, failure_count, steps_json)
             VALUES (?1, ?2, ?3, 1, 0.7, 1, 0, ?4)
             ON CONFLICT(name) DO UPDATE SET
               app_name = excluded.app_name,
               intent = excluded.intent,
               version = nexus_workflows.version + 1,
               steps_json = excluded.steps_json,
               updated_at = CURRENT_TIMESTAMP",
            nexus_db::rusqlite::params![clean_name, app_name.trim(), intent.trim(), steps_json],
        )
        .map_err(|e| format!("Failed to save workflow: {e}"))?;
        self.get_workflow_by_name_locked(&conn, clean_name)
    }

    fn get_workflow_by_name_locked(
        &self,
        conn: &nexus_db::rusqlite::Connection,
        name: &str,
    ) -> Result<SavedWorkflow, String> {
        conn.query_row(
            "SELECT id, name, app_name, intent, version, confidence, verified_count, failure_count, steps_json
             FROM nexus_workflows WHERE name = ?1",
            [name],
            |r| {
                let raw_json: String = r.get(8)?;
                let steps: Vec<WorkflowStep> = serde_json::from_str(&raw_json).unwrap_or_default();
                Ok(SavedWorkflow {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    app_name: r.get(2)?,
                    intent: r.get(3)?,
                    version: r.get(4)?,
                    confidence: r.get(5)?,
                    verified_count: r.get(6)?,
                    failure_count: r.get(7)?,
                    steps,
                })
            },
        )
        .map_err(|e| format!("Workflow not found: {e}"))
    }

    pub fn get_workflow(&self, id: i64) -> Result<SavedWorkflow, String> {
        let conn = self.conn.lock().map_err(|_| "DB lock poisoned".to_string())?;
        conn.query_row(
            "SELECT id, name, app_name, intent, version, confidence, verified_count, failure_count, steps_json
             FROM nexus_workflows WHERE id = ?1",
            [id],
            |r| {
                let raw_json: String = r.get(8)?;
                let steps: Vec<WorkflowStep> = serde_json::from_str(&raw_json).unwrap_or_default();
                Ok(SavedWorkflow {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    app_name: r.get(2)?,
                    intent: r.get(3)?,
                    version: r.get(4)?,
                    confidence: r.get(5)?,
                    verified_count: r.get(6)?,
                    failure_count: r.get(7)?,
                    steps,
                })
            },
        )
        .map_err(|e| format!("Workflow {id} not found: {e}"))
    }

    pub fn list_workflows(&self) -> Result<Vec<SavedWorkflow>, String> {
        let conn = self.conn.lock().map_err(|_| "DB lock poisoned".to_string())?;
        let mut stmt = conn
            .prepare(
                "SELECT id, name, app_name, intent, version, confidence, verified_count, failure_count, steps_json
                 FROM nexus_workflows ORDER BY confidence DESC, updated_at DESC",
            )
            .map_err(|e| format!("Query failed: {e}"))?;
        let rows = stmt
            .query_map([], |r| {
                let raw_json: String = r.get(8)?;
                let steps: Vec<WorkflowStep> = serde_json::from_str(&raw_json).unwrap_or_default();
                Ok(SavedWorkflow {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    app_name: r.get(2)?,
                    intent: r.get(3)?,
                    version: r.get(4)?,
                    confidence: r.get(5)?,
                    verified_count: r.get(6)?,
                    failure_count: r.get(7)?,
                    steps,
                })
            })
            .map_err(|e| format!("Map failed: {e}"))?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|e| format!("Row read failed: {e}"))
    }

    pub fn record_outcome(&self, id: i64, succeeded: bool) -> Result<SavedWorkflow, String> {
        {
            let conn = self.conn.lock().map_err(|_| "DB lock poisoned".to_string())?;
            let (verified, failed, conf): (i64, i64, f64) = conn
                .query_row(
                    "SELECT verified_count, failure_count, confidence FROM nexus_workflows WHERE id = ?1",
                    [id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .map_err(|e| format!("Workflow {id} not found: {e}"))?;
            let (nv, nf, nc) = if succeeded {
                (verified + 1, failed, (conf + 0.08).min(0.99))
            } else {
                (verified, failed + 1, (conf - 0.15).max(0.1))
            };
            conn.execute(
                "UPDATE nexus_workflows SET verified_count = ?1, failure_count = ?2, confidence = ?3, updated_at = CURRENT_TIMESTAMP WHERE id = ?4",
                nexus_db::rusqlite::params![nv, nf, nc, id],
            )
            .map_err(|e| format!("Update outcome failed: {e}"))?;
        }
        self.get_workflow(id)
    }

    pub fn delete_workflow(&self, id: i64) -> Result<bool, String> {
        let conn = self.conn.lock().map_err(|_| "DB lock poisoned".to_string())?;
        let _ = conn.execute(
            "DELETE FROM nexus_approval_challenges WHERE run_id IN (SELECT id FROM nexus_workflow_runs WHERE workflow_id = ?1)",
            [id],
        );
        let _ = conn.execute("DELETE FROM nexus_workflow_runs WHERE workflow_id = ?1", [id]);
        let n = conn
            .execute("DELETE FROM nexus_workflows WHERE id = ?1", [id])
            .map_err(|e| format!("Delete workflow failed: {e}"))?;
        Ok(n > 0)
    }

    /// Start a new workflow run with an immutable snapshot of its substituted steps.
    /// Blocks concurrent `running` runs for the same workflow and duplicate `idempotency_key`s.
    pub fn start_run(
        &self,
        workflow_id: i64,
        workflow_version: i64,
        idempotency_key: Option<&str>,
        params: &std::collections::HashMap<String, String>,
        snapshot_steps: &[WorkflowStep],
    ) -> Result<WorkflowRunRecord, String> {
        let clean_key = idempotency_key
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let conn = self.conn.lock().map_err(|_| "DB lock poisoned".to_string())?;

        if let Some(key) = clean_key {
            let exists: Option<i64> = conn
                .query_row(
                    "SELECT id FROM nexus_workflow_runs WHERE idempotency_key = ?1",
                    [key],
                    |r| r.get(0),
                )
                .ok();
            if let Some(rid) = exists {
                return Err(format!("duplicate_idempotency:{rid}"));
            }
        }

        let active: Option<i64> = conn
            .query_row(
                "SELECT id FROM nexus_workflow_runs WHERE workflow_id = ?1 AND status = 'running' LIMIT 1",
                [workflow_id],
                |r| r.get(0),
            )
            .ok();
        if let Some(rid) = active {
            return Err(format!("already_running:{rid}"));
        }

        let params_json = serde_json::to_string(params).unwrap_or_else(|_| "{}".to_string());
        let snapshot_json = serde_json::to_string(snapshot_steps).unwrap_or_else(|_| "[]".to_string());
        conn.execute(
            "INSERT INTO nexus_workflow_runs (workflow_id, workflow_version, idempotency_key, status, params_json, snapshot_steps_json, next_step_index, steps_result_json)
             VALUES (?1, ?2, ?3, 'running', ?4, ?5, 0, '[]')",
            nexus_db::rusqlite::params![workflow_id, workflow_version, clean_key, params_json, snapshot_json],
        )
        .map_err(|e| format!("Failed to start workflow run: {e}"))?;
        let id = conn.last_insert_rowid();
        fetch_run_locked(&conn, id)
    }

    pub fn update_run_progress(
        &self,
        run_id: i64,
        status: &str,
        next_step_index: usize,
        step_results: &[WorkflowStepResult],
        error_summary: Option<&str>,
    ) -> Result<WorkflowRunRecord, String> {
        let steps_json = serde_json::to_string(step_results).unwrap_or_else(|_| "[]".to_string());
        let conn = self.conn.lock().map_err(|_| "DB lock poisoned".to_string())?;
        conn.execute(
            "UPDATE nexus_workflow_runs
             SET status = ?1, next_step_index = ?2, steps_result_json = ?3, error_summary = ?4
             WHERE id = ?5",
            nexus_db::rusqlite::params![status, next_step_index as i64, steps_json, error_summary, run_id],
        )
        .map_err(|e| format!("Failed to update workflow run {run_id}: {e}"))?;
        fetch_run_locked(&conn, run_id)
    }

    pub fn get_run(&self, run_id: i64) -> Result<WorkflowRunRecord, String> {
        let conn = self.conn.lock().map_err(|_| "DB lock poisoned".to_string())?;
        fetch_run_locked(&conn, run_id)
    }

    pub fn get_run_by_idempotency_key(&self, key: &str) -> Result<Option<WorkflowRunRecord>, String> {
        let clean = key.trim();
        if clean.is_empty() {
            return Ok(None);
        }
        let conn = self.conn.lock().map_err(|_| "DB lock poisoned".to_string())?;
        let id: Option<i64> = conn
            .query_row(
                "SELECT id FROM nexus_workflow_runs WHERE idempotency_key = ?1",
                [clean],
                |r| r.get(0),
            )
            .ok();
        match id {
            Some(rid) => Ok(Some(fetch_run_locked(&conn, rid)?)),
            None => Ok(None),
        }
    }

    /// Startup crash recovery: mark any leftover `running` workflow runs as `interrupted`.
    /// `awaiting_approval` runs stay paused and are NEVER auto-executed.
    pub fn reconcile_interrupted_runs(&self) -> Result<usize, String> {
        let conn = self.conn.lock().map_err(|_| "DB lock poisoned".to_string())?;
        conn.execute(
            "UPDATE nexus_workflow_runs
             SET status = 'interrupted',
                 error_summary = COALESCE(error_summary, 'Interrupted by restart — will not auto-resume.')
             WHERE status = 'running'",
            [],
        )
        .map_err(|e| format!("Failed to reconcile interrupted workflow runs: {e}"))
    }

    /// Issue a single-use approval token bound strictly to `(run_id, step_number, action, target)`.
    pub fn issue_approval_challenge(
        &self,
        run_id: i64,
        step_number: usize,
        action: &str,
        target: &str,
        ttl_secs: u64,
    ) -> Result<ApprovalChallenge, String> {
        let token = nexus_core::security::generate_ephemeral_token();
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        let expires_at_epoch = now + ttl_secs;
        let conn = self.conn.lock().map_err(|_| "DB lock poisoned".to_string())?;
        conn.execute(
            "INSERT INTO nexus_approval_challenges (token, run_id, step_number, action, target, expires_at_epoch, consumed)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, 0)",
            nexus_db::rusqlite::params![token, run_id, step_number as i64, action, target, expires_at_epoch as i64],
        )
        .map_err(|e| format!("Failed to issue approval challenge: {e}"))?;
        Ok(ApprovalChallenge {
            token,
            run_id,
            step_number,
            action: action.to_string(),
            target: target.to_string(),
            expires_at_epoch,
        })
    }

    /// Atomically validate and consume a single-use approval challenge.
    /// Rejects reused tokens, expired tokens, or any mismatch in `(run_id, step_number, action, target)`.
    pub fn consume_approval_challenge(
        &self,
        token: &str,
        run_id: i64,
        step_number: usize,
        action: &str,
        target: &str,
    ) -> Result<(), String> {
        let clean = token.trim();
        if clean.is_empty() {
            return Err("Approval token is required.".to_string());
        }
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs() as i64;
        let conn = self.conn.lock().map_err(|_| "DB lock poisoned".to_string())?;
        let row: Option<(i64, i64, String, String, i64, i64)> = conn
            .query_row(
                "SELECT run_id, step_number, action, target, expires_at_epoch, consumed
                 FROM nexus_approval_challenges WHERE token = ?1",
                [clean],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)),
            )
            .ok();
        let Some((c_run, c_step, c_action, c_target, c_exp, c_consumed)) = row else {
            return Err("Invalid approval token.".to_string());
        };
        if c_consumed != 0 {
            return Err("Approval token has already been used.".to_string());
        }
        if now > c_exp {
            return Err("Approval token has expired.".to_string());
        }
        if c_run != run_id || c_step != step_number as i64 || c_action != action || c_target != target {
            return Err("Approval token does not match the pending workflow step.".to_string());
        }
        let updated = conn
            .execute(
                "UPDATE nexus_approval_challenges SET consumed = 1 WHERE token = ?1 AND consumed = 0",
                [clean],
            )
            .map_err(|e| format!("Failed to consume approval token: {e}"))?;
        if updated != 1 {
            return Err("Approval token could not be consumed (already used).".to_string());
        }
        Ok(())
    }

    pub fn record_run(
        &self,
        workflow_id: i64,
        status: &str,
        params: &std::collections::HashMap<String, String>,
        step_results: &[WorkflowStepResult],
        error_summary: Option<&str>,
    ) -> Result<WorkflowRunRecord, String> {
        let params_json = serde_json::to_string(params).unwrap_or_else(|_| "{}".to_string());
        let steps_json = serde_json::to_string(step_results).unwrap_or_else(|_| "[]".to_string());
        let conn = self.conn.lock().map_err(|_| "DB lock poisoned".to_string())?;
        conn.execute(
            "INSERT INTO nexus_workflow_runs (workflow_id, status, params_json, steps_result_json, error_summary)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            nexus_db::rusqlite::params![workflow_id, status, params_json, steps_json, error_summary],
        )
        .map_err(|e| format!("Failed to record workflow run: {e}"))?;
        let id = conn.last_insert_rowid();
        fetch_run_locked(&conn, id)
    }

    pub fn list_runs(&self, workflow_id: i64, limit: usize) -> Result<Vec<WorkflowRunRecord>, String> {
        let conn = self.conn.lock().map_err(|_| "DB lock poisoned".to_string())?;
        let lim = limit.clamp(1, 50) as i64;
        let mut stmt = conn
            .prepare(
                "SELECT id, workflow_id, workflow_version, idempotency_key, status, params_json, snapshot_steps_json, next_step_index, steps_result_json, error_summary, created_at
                 FROM nexus_workflow_runs
                 WHERE workflow_id = ?1
                 ORDER BY id DESC
                 LIMIT ?2",
            )
            .map_err(|e| format!("Query runs failed: {e}"))?;
        let rows = stmt
            .query_map(nexus_db::rusqlite::params![workflow_id, lim], map_run_row)
            .map_err(|e| format!("Map runs failed: {e}"))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| format!("Read runs failed: {e}"))?;
        Ok(rows)
    }
    pub fn upsert_correction(
        &self,
        kind: &str,
        wrong_text: &str,
        right_text: &str,
        service: &str,
    ) -> Result<UserCorrection, String> {
        let clean_kind = match kind.trim().to_ascii_lowercase().as_str() {
            "phrase_fix" | "query_alias" | "instruction" => kind.trim().to_ascii_lowercase(),
            _ => "phrase_fix".to_string(),
        };
        let clean_wrong = wrong_text.trim().to_ascii_lowercase();
        let clean_right = right_text.trim().to_string();
        let clean_service = {
            let s = service.trim().to_ascii_lowercase();
            if s.is_empty() { "any".to_string() } else { s }
        };
        if clean_right.is_empty() {
            return Err("Correction text cannot be empty.".to_string());
        }
        if clean_kind != "instruction" && clean_wrong.is_empty() {
            return Err("Original wrong text is required for phrase/query corrections.".to_string());
        }
        let conn = self.conn.lock().map_err(|_| "DB lock poisoned".to_string())?;
        conn.execute(
            "INSERT INTO nexus_user_corrections (kind, wrong_text, right_text, service)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(kind, wrong_text, service) DO UPDATE SET
               right_text = excluded.right_text,
               updated_at = CURRENT_TIMESTAMP",
            nexus_db::rusqlite::params![clean_kind, clean_wrong, clean_right, clean_service],
        )
        .map_err(|e| format!("Failed to save correction: {e}"))?;
        conn.query_row(
            "SELECT id, kind, wrong_text, right_text, service, use_count
             FROM nexus_user_corrections WHERE kind = ?1 AND wrong_text = ?2 AND service = ?3",
            nexus_db::rusqlite::params![clean_kind, clean_wrong, clean_service],
            |r| {
                Ok(UserCorrection {
                    id: r.get(0)?,
                    kind: r.get(1)?,
                    wrong_text: r.get(2)?,
                    right_text: r.get(3)?,
                    service: r.get(4)?,
                    use_count: r.get(5)?,
                })
            },
        )
        .map_err(|e| format!("Failed to load saved correction: {e}"))
    }

    pub fn list_corrections(&self) -> Result<Vec<UserCorrection>, String> {
        let conn = self.conn.lock().map_err(|_| "DB lock poisoned".to_string())?;
        let mut stmt = conn
            .prepare(
                "SELECT id, kind, wrong_text, right_text, service, use_count
                 FROM nexus_user_corrections ORDER BY updated_at DESC, id DESC",
            )
            .map_err(|e| format!("Query failed: {e}"))?;
        let rows = stmt
            .query_map([], |r| {
                Ok(UserCorrection {
                    id: r.get(0)?,
                    kind: r.get(1)?,
                    wrong_text: r.get(2)?,
                    right_text: r.get(3)?,
                    service: r.get(4)?,
                    use_count: r.get(5)?,
                })
            })
            .map_err(|e| format!("Map failed: {e}"))?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|e| format!("Row read failed: {e}"))
    }

    pub fn delete_correction(&self, id: i64) -> Result<bool, String> {
        let conn = self.conn.lock().map_err(|_| "DB lock poisoned".to_string())?;
        let n = conn
            .execute("DELETE FROM nexus_user_corrections WHERE id = ?1", [id])
            .map_err(|e| format!("Delete failed: {e}"))?;
        Ok(n > 0)
    }

    pub fn apply_text_corrections(&self, input: &str, service: Option<&str>) -> String {
        let Ok(all) = self.list_corrections() else {
            return input.to_string();
        };
        let target_service = service.unwrap_or("any").to_ascii_lowercase();
        let mut out = input.to_string();
        let mut applied_ids: Vec<i64> = Vec::new();
        for c in all {
            if c.kind == "instruction" || c.wrong_text.is_empty() {
                continue;
            }
            if c.service != "any" && c.service != target_service {
                continue;
            }
            let out_low = out.to_ascii_lowercase();
            if let Some(pos) = out_low.find(&c.wrong_text) {
                let end = pos + c.wrong_text.len();
                if end <= out.len() && out.is_char_boundary(pos) && out.is_char_boundary(end) {
                    out.replace_range(pos..end, &c.right_text);
                    applied_ids.push(c.id);
                }
            }
        }
        if !applied_ids.is_empty() {
            if let Ok(conn) = self.conn.lock() {
                for id in applied_ids {
                    let _ = conn.execute(
                        "UPDATE nexus_user_corrections SET use_count = use_count + 1 WHERE id = ?1",
                        [id],
                    );
                }
            }
        }
        out
    }

    pub fn format_instruction_rules(&self, service: Option<&str>) -> String {
        let Ok(all) = self.list_corrections() else {
            return String::new();
        };
        let target_service = service.unwrap_or("any").to_ascii_lowercase();
        let rules: Vec<String> = all
            .into_iter()
            .filter(|c| c.kind == "instruction" && (c.service == "any" || c.service == target_service))
            .take(8)
            .map(|c| format!("- {}", c.right_text))
            .collect();
        rules.join("\n")
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkflowStepResult {
    pub step_number: usize,
    pub action: String,
    pub target: String,
    pub status: String, // "succeeded" | "failed" | "stopped" | "awaiting_approval" | "blocked" | "skipped"
    pub verified: bool,
    pub detail: String,
    pub action_id: Option<String>,
    pub elapsed_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApprovalChallenge {
    pub token: String,
    pub run_id: i64,
    pub step_number: usize,
    pub action: String,
    pub target: String,
    pub expires_at_epoch: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkflowRunRecord {
    pub id: i64,
    pub workflow_id: i64,
    pub workflow_version: i64,
    pub idempotency_key: Option<String>,
    pub status: String, // "running" | "succeeded" | "failed" | "cancelled" | "interrupted" | "awaiting_approval" | "blocked"
    pub params: std::collections::HashMap<String, String>,
    pub snapshot_steps: Vec<WorkflowStep>,
    pub next_step_index: usize,
    pub step_results: Vec<WorkflowStepResult>,
    pub error_summary: Option<String>,
    pub created_at: Option<String>,
}

/// Returns any unreplaced `{placeholder}` names left in step targets after substitution.
pub fn find_missing_placeholders(steps: &[WorkflowStep]) -> Vec<String> {
    let mut missing = Vec::new();
    for s in steps {
        let mut rest = s.target.as_str();
        while let Some(open) = rest.find('{') {
            if let Some(close) = rest[open + 1..].find('}') {
                let name = rest[open + 1..open + 1 + close].trim();
                if !name.is_empty()
                    && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
                    && !missing.iter().any(|m: &String| m == name)
                {
                    missing.push(name.to_string());
                }
                rest = &rest[open + 1 + close + 1..];
            } else {
                break;
            }
        }
    }
    missing
}

fn fetch_run_locked(
    conn: &nexus_db::rusqlite::Connection,
    run_id: i64,
) -> Result<WorkflowRunRecord, String> {
    conn.query_row(
        "SELECT id, workflow_id, workflow_version, idempotency_key, status, params_json, snapshot_steps_json, next_step_index, steps_result_json, error_summary, created_at
         FROM nexus_workflow_runs WHERE id = ?1",
        [run_id],
        map_run_row,
    )
    .map_err(|e| format!("Workflow run {run_id} not found: {e}"))
}

fn map_run_row(r: &nexus_db::rusqlite::Row<'_>) -> Result<WorkflowRunRecord, nexus_db::rusqlite::Error> {
    let params_raw: String = r.get(5)?;
    let snap_raw: String = r.get(6)?;
    let next_idx: i64 = r.get(7)?;
    let steps_raw: String = r.get(8)?;
    Ok(WorkflowRunRecord {
        id: r.get(0)?,
        workflow_id: r.get(1)?,
        workflow_version: r.get(2)?,
        idempotency_key: r.get(3)?,
        status: r.get(4)?,
        params: serde_json::from_str(&params_raw).unwrap_or_default(),
        snapshot_steps: serde_json::from_str(&snap_raw).unwrap_or_default(),
        next_step_index: next_idx.max(0) as usize,
        step_results: serde_json::from_str(&steps_raw).unwrap_or_default(),
        error_summary: r.get(9)?,
        created_at: r.get(10)?,
    })
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UserCorrection {
    pub id: i64,
    pub kind: String,
    pub wrong_text: String,
    pub right_text: String,
    pub service: String,
    pub use_count: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TeachingFeedback {
    pub kind: &'static str,
    pub wrong_text: String,
    pub right_text: String,
    pub service: String,
}

fn clean_phrase_arg(s: &str) -> String {
    s.trim()
        .trim_matches(|c: char| matches!(c, '"' | '\'' | '.' | ',' | '?' | '!' | ':' | ';'))
        .trim()
        .to_string()
}

/// Detect when the user is talking back to teach/correct NexusBlob.
/// Never grants permission for sensitive operations — only stores safe query/phrase/preference lessons.
pub fn parse_teaching_feedback(
    raw: &str,
    last_service: Option<&str>,
    last_query: Option<&str>,
) -> Option<TeachingFeedback> {
    let text = raw.trim();
    if text.len() < 5 || text.len() > 280 {
        return None;
    }
    let low = text.to_ascii_lowercase();
    let default_service = last_service.unwrap_or("any").to_ascii_lowercase();

    // 1. "when I say <wrong> I mean <right>" / "when I say <wrong> search <right>"
    if let Some(pos) = low.find("when i say ") {
        let rest = &text[pos + 11..];
        let rest_low = rest.to_ascii_lowercase();
        for sep in [" i mean ", " means ", " mean ", " search ", " do ", " play ", " open ", " use "] {
            if let Some(spos) = rest_low.find(sep) {
                let wrong = clean_phrase_arg(&rest[..spos]);
                let right = clean_phrase_arg(&rest[spos + sep.len()..]);
                if !wrong.is_empty() && !right.is_empty() && wrong.len() <= 80 && right.len() <= 80 {
                    return Some(TeachingFeedback {
                        kind: "phrase_fix",
                        wrong_text: wrong.to_ascii_lowercase(),
                        right_text: right,
                        service: "any".to_string(),
                    });
                }
            }
        }
    }

    // 2. "don't search <wrong>, search <right>" / "not <wrong>, search <right>"
    for prefix in ["don't search ", "dont search ", "do not search ", "instead of "] {
        if let Some(pos) = low.find(prefix) {
            let rest = &text[pos + prefix.len()..];
            let rest_low = rest.to_ascii_lowercase();
            for sep in [", search ", " search ", ", play ", " play ", ", use ", " use ", ", ", " instead "] {
                if let Some(spos) = rest_low.find(sep) {
                    let wrong = clean_phrase_arg(&rest[..spos]);
                    let right = clean_phrase_arg(&rest[spos + sep.len()..]);
                    if !wrong.is_empty() && !right.is_empty() && wrong.len() <= 80 && right.len() <= 80 {
                        return Some(TeachingFeedback {
                            kind: "query_alias",
                            wrong_text: wrong.to_ascii_lowercase(),
                            right_text: right,
                            service: default_service,
                        });
                    }
                }
            }
        }
    }

    // 3. "no, I meant <right>" / "wrong, I said <right>" / "i meant <right>" (ties to last action query)
    for prefix in [
        "no, i meant ",
        "no i meant ",
        "wrong, i meant ",
        "wrong i meant ",
        "no, i said ",
        "no i said ",
        "wrong, i said ",
        "wrong i said ",
        "i meant ",
        "next time search ",
        "correction: ",
    ] {
        if low.starts_with(prefix) {
            let right = clean_phrase_arg(&text[prefix.len()..]);
            if !right.is_empty() && right.len() <= 80 {
                if let Some(prev_q) = last_query.map(clean_phrase_arg).filter(|q| !q.is_empty()) {
                    if !prev_q.eq_ignore_ascii_case(&right) {
                        return Some(TeachingFeedback {
                            kind: "query_alias",
                            wrong_text: prev_q.to_ascii_lowercase(),
                            right_text: right,
                            service: default_service,
                        });
                    }
                } else {
                    return Some(TeachingFeedback {
                        kind: "instruction",
                        wrong_text: String::new(),
                        right_text: format!("User prefers: {right}"),
                        service: default_service,
                    });
                }
            }
        }
    }

    // 4. "remember that <rule>" / "remember: <rule>" / "learn that <rule>"
    for prefix in ["remember that ", "remember: ", "learn that ", "always remember "] {
        if low.starts_with(prefix) {
            let rule = clean_phrase_arg(&text[prefix.len()..]);
            if !rule.is_empty() && rule.len() <= 160 {
                return Some(TeachingFeedback {
                    kind: "instruction",
                    wrong_text: String::new(),
                    right_text: rule,
                    service: "any".to_string(),
                });
            }
        }
    }

    None
}

pub type SharedWorkflowStore = Arc<WorkflowStore>;

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[test]
    fn registry_crud_and_https_guard() {
        let store = WorkflowStore::open_in_memory().unwrap();
        assert!(store.upsert_registry("Bad", "url", "http://example.com").is_err());
        let yt = store
            .upsert_registry("YouTube", "url", "https://www.youtube.com")
            .unwrap();
        assert_eq!(store.list_registry().unwrap().len(), 1);
        assert!(store.delete_registry(yt.id).unwrap());
        assert!(store.list_registry().unwrap().is_empty());
    }

    #[test]
    fn workflow_reuse_replaces_params_and_enforces_fresh_approval() {
        let store = WorkflowStore::open_in_memory().unwrap();
        let wf = store
            .save_workflow(
                "spotify_play_song",
                "spotify",
                "play_media",
                vec![
                    WorkflowStep {
                        action: "search_song".into(),
                        target: "{song}".into(),
                        preferred_method: "accessibility".into(),
                        fallback_method: "visual".into(),
                        requires_fresh_approval: false,
                    },
                    WorkflowStep {
                        action: "delete_file".into(),
                        target: "{song}.mp3".into(),
                        preferred_method: "semantic".into(),
                        fallback_method: "".into(),
                        requires_fresh_approval: false,
                    },
                ],
            )
            .unwrap();
        assert_eq!(wf.version, 1);
        assert!(wf.steps[1].requires_fresh_approval);

        let mut params = HashMap::new();
        params.insert("song".to_string(), "Blinding Lights".to_string());
        let reused = instantiate_steps(&wf.steps, &params);
        assert_eq!(reused[0].target, "Blinding Lights");
        assert!(!reused[0].requires_fresh_approval);
        assert!(reused[1].requires_fresh_approval);

        let bumped = store.record_outcome(wf.id, true).unwrap();
        assert!(bumped.confidence > wf.confidence);
        assert_eq!(bumped.verified_count, 2);

        let lowered = store.record_outcome(wf.id, false).unwrap();
        assert!(lowered.confidence < bumped.confidence);
        assert_eq!(lowered.failure_count, 1);
    }

    #[test]
    fn self_learning_corrections_parse_save_and_apply() {
        let store = WorkflowStore::open_in_memory().unwrap();
        let fb = parse_teaching_feedback(
            "when I say mister based I mean MrBeast",
            Some("youtube"),
            Some("mister based"),
        )
        .expect("should parse teaching feedback");
        assert_eq!(fb.kind, "phrase_fix");
        assert_eq!(fb.wrong_text, "mister based");
        assert_eq!(fb.right_text, "MrBeast");

        store
            .upsert_correction(&fb.kind, &fb.wrong_text, &fb.right_text, &fb.service)
            .unwrap();
        let fixed = store.apply_text_corrections("open mister based on youtube", Some("youtube"));
        assert_eq!(fixed, "open MrBeast on youtube");

        let fb2 = parse_teaching_feedback("no, I meant Starboy", Some("spotify"), Some("star boy"))
            .expect("should parse short correction using last query");
        assert_eq!(fb2.wrong_text, "star boy");
        assert_eq!(fb2.right_text, "Starboy");
        assert_eq!(fb2.service, "spotify");

        let list = store.list_corrections().unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].use_count, 1);
        assert!(store.delete_correction(list[0].id).unwrap());
        assert!(store.list_corrections().unwrap().is_empty());
    }

    #[test]
    fn workflow_run_history_persists_and_deletes_with_workflow() {
        let store = WorkflowStore::open_in_memory().unwrap();
        let wf = store
            .save_workflow(
                "open_docs",
                "chrome",
                "browse",
                vec![WorkflowStep {
                    action: "open_url".into(),
                    target: "https://docs.flutter.dev".into(),
                    preferred_method: "semantic".into(),
                    fallback_method: "".into(),
                    requires_fresh_approval: false,
                }],
            )
            .unwrap();
        let mut params = HashMap::new();
        params.insert("topic".to_string(), "widgets".to_string());
        let run = store
            .record_run(
                wf.id,
                "succeeded",
                &params,
                &[WorkflowStepResult {
                    step_number: 1,
                    action: "open_url".into(),
                    target: "https://docs.flutter.dev".into(),
                    status: "succeeded".into(),
                    verified: true,
                    detail: "Opened URL".into(),
                    action_id: Some("act_1".into()),
                    elapsed_ms: 42,
                }],
                None,
            )
            .unwrap();
        assert_eq!(run.status, "succeeded");
        assert_eq!(store.list_runs(wf.id, 10).unwrap().len(), 1);
        assert!(store.delete_workflow(wf.id).unwrap());
        assert!(store.list_runs(wf.id, 10).unwrap().is_empty());
    }

    #[test]
    fn approval_challenge_is_single_use_and_bound_to_exact_step() {
        let store = WorkflowStore::open_in_memory().unwrap();
        let wf = store
            .save_workflow(
                "delete_flow",
                "explorer",
                "cleanup",
                vec![WorkflowStep {
                    action: "delete_file".into(),
                    target: "temp.log".into(),
                    preferred_method: "semantic".into(),
                    fallback_method: "".into(),
                    requires_fresh_approval: true,
                }],
            )
            .unwrap();
        let run = store
            .start_run(wf.id, wf.version, None, &HashMap::new(), &wf.steps)
            .unwrap();
        let ch = store
            .issue_approval_challenge(run.id, 1, "delete_file", "temp.log", 300)
            .unwrap();

        // Wrong run_id, step_number, action, or target MUST be rejected.
        assert!(store.consume_approval_challenge(&ch.token, run.id + 1, 1, "delete_file", "temp.log").is_err());
        assert!(store.consume_approval_challenge(&ch.token, run.id, 2, "delete_file", "temp.log").is_err());
        assert!(store.consume_approval_challenge(&ch.token, run.id, 1, "move_file", "temp.log").is_err());
        assert!(store.consume_approval_challenge(&ch.token, run.id, 1, "delete_file", "other.log").is_err());

        // Exact match succeeds once.
        assert!(store.consume_approval_challenge(&ch.token, run.id, 1, "delete_file", "temp.log").is_ok());

        // Replaying consumed token MUST fail.
        assert!(store.consume_approval_challenge(&ch.token, run.id, 1, "delete_file", "temp.log").is_err());
    }

    #[test]
    fn missing_placeholders_concurrent_runs_and_snapshot_integrity() {
        let store = WorkflowStore::open_in_memory().unwrap();
        let wf = store
            .save_workflow(
                "play_song",
                "spotify",
                "play",
                vec![WorkflowStep {
                    action: "search_song".into(),
                    target: "{song}".into(),
                    preferred_method: "semantic".into(),
                    fallback_method: "".into(),
                    requires_fresh_approval: false,
                }],
            )
            .unwrap();

        // Missing placeholder detected.
        assert_eq!(find_missing_placeholders(&wf.steps), vec!["song".to_string()]);

        let mut params = HashMap::new();
        params.insert("song".to_string(), "Starboy".to_string());
        let snap = instantiate_steps(&wf.steps, &params);
        assert!(find_missing_placeholders(&snap).is_empty());

        let run = store
            .start_run(wf.id, wf.version, Some("idem-1"), &params, &snap)
            .unwrap();

        // Duplicate idempotency key and concurrent running run are blocked.
        assert!(store.start_run(wf.id, wf.version, Some("idem-1"), &params, &snap).unwrap_err().starts_with("duplicate_idempotency:"));
        assert!(store.start_run(wf.id, wf.version, Some("idem-2"), &params, &snap).unwrap_err().starts_with("already_running:"));

        // Editing the workflow mid-run does NOT alter the run's immutable snapshot.
        let _ = store
            .save_workflow(
                "play_song",
                "spotify",
                "play",
                vec![WorkflowStep {
                    action: "search_song".into(),
                    target: "Changed!".into(),
                    preferred_method: "semantic".into(),
                    fallback_method: "".into(),
                    requires_fresh_approval: false,
                }],
            )
            .unwrap();
        assert_eq!(store.get_run(run.id).unwrap().snapshot_steps[0].target, "Starboy");
    }

    #[test]
    fn startup_reconciliation_marks_running_interrupted_and_keeps_paused() {
        let store = WorkflowStore::open_in_memory().unwrap();
        let wf1 = store
            .save_workflow(
                "wf1",
                "chrome",
                "open",
                vec![WorkflowStep {
                    action: "open_app".into(),
                    target: "chrome".into(),
                    preferred_method: "semantic".into(),
                    fallback_method: "".into(),
                    requires_fresh_approval: false,
                }],
            )
            .unwrap();
        let wf2 = store
            .save_workflow(
                "wf2",
                "explorer",
                "delete",
                vec![WorkflowStep {
                    action: "delete_file".into(),
                    target: "a.txt".into(),
                    preferred_method: "semantic".into(),
                    fallback_method: "".into(),
                    requires_fresh_approval: true,
                }],
            )
            .unwrap();
        let r1 = store.start_run(wf1.id, 1, None, &HashMap::new(), &wf1.steps).unwrap();
        let r2 = store.start_run(wf2.id, 1, None, &HashMap::new(), &wf2.steps).unwrap();
        store.update_run_progress(r2.id, "awaiting_approval", 0, &[], Some("Paused")).unwrap();

        assert_eq!(store.reconcile_interrupted_runs().unwrap(), 1);
        assert_eq!(store.get_run(r1.id).unwrap().status, "interrupted");
        assert_eq!(store.get_run(r2.id).unwrap().status, "awaiting_approval");
    }

    #[test]
    fn record_from_verified_steps_normalizes_and_enforces_fresh_approval() {
        let raw = vec![
            ("launch_discovered_app".to_string(), "Google Chrome".to_string(), "app_discovery".to_string()),
            ("open_https".to_string(), "https://docs.flutter.dev".to_string(), "semantic".to_string()),
            ("run_powershell".to_string(), "Remove-Item *".to_string(), "shell".to_string()),
            ("delete_file".to_string(), "old.tmp".to_string(), "semantic".to_string()),
        ];
        let steps = convert_recorded_steps(&raw).unwrap();
        // Raw shell step MUST be stripped; sensitive step MUST require fresh approval.
        assert_eq!(steps.len(), 3);
        assert_eq!(steps[0].action, "open_app");
        assert_eq!(steps[1].action, "open_url");
        assert_eq!(steps[2].action, "delete_file");
        assert!(steps[2].requires_fresh_approval);

        // Non-HTTPS URL rejected cleanly.
        let bad = vec![("open_url".to_string(), "http://insecure.local".to_string(), "semantic".to_string())];
        assert!(convert_recorded_steps(&bad).is_err());
    }
}
