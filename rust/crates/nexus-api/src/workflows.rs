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
            ",
        )
        .map_err(|e| format!("Failed to initialize workflow schema: {e}"))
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
}
