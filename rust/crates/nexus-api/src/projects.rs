//! Pure-Rust SQLite Projects store & routes (Step 6.5).
//!
//! Reads/writes the exact `projects` table in `nexus.db` (preserving all existing
//! project records and specs).

use nexus_db::rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

pub type SharedProjectStore = Arc<ProjectStore>;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectRecord {
    pub id: String,
    pub name: String,
    pub description: String,
    pub status: String,
    pub spec: Value,
    pub created_at: Option<String>,
    pub updated_at: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ProjectCreateRequest {
    pub name: String,
    #[serde(default)]
    pub description: String,
    pub initial_spec: Option<Value>,
}

pub struct ProjectStore {
    conn: Mutex<Connection>,
}

impl ProjectStore {
    pub fn open_file(path: &Path) -> Result<Self, nexus_db::rusqlite::Error> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                let _ = std::fs::create_dir_all(parent);
            }
        }
        let conn = Connection::open(path)?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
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
        let conn = self.conn.lock().expect("projects mutex poisoned");
        conn.execute(
            "CREATE TABLE IF NOT EXISTS projects (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                description TEXT DEFAULT '',
                status TEXT DEFAULT 'planning',
                spec_json TEXT DEFAULT '{}',
                created_at TIMESTAMP DEFAULT CURRENT_TIMESTAMP,
                updated_at TIMESTAMP DEFAULT CURRENT_TIMESTAMP
            )",
            [],
        )?;
        Ok(())
    }

    pub fn list(&self) -> Result<Vec<ProjectRecord>, String> {
        let conn = self.conn.lock().expect("projects mutex poisoned");
        let mut stmt = conn
            .prepare(
                "SELECT id, name, COALESCE(description, ''), COALESCE(status, 'planning'),
                        COALESCE(spec_json, '{}'), created_at, updated_at
                 FROM projects ORDER BY updated_at DESC",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| {
                let spec_str: String = r.get(4)?;
                let spec: Value = serde_json::from_str(&spec_str).unwrap_or_else(|_| serde_json::json!({}));
                Ok(ProjectRecord {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    description: r.get(2)?,
                    status: r.get(3)?,
                    spec,
                    created_at: r.get(5)?,
                    updated_at: r.get(6)?,
                })
            })
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        Ok(rows)
    }

    pub fn create(&self, req: &ProjectCreateRequest) -> Result<ProjectRecord, String> {
        let name = req.name.trim();
        if name.is_empty() {
            return Err("Project name cannot be empty".into());
        }
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let id = format!("proj_{:x}", nanos & 0xFFFF_FFFF);
        let spec = req.initial_spec.clone().unwrap_or_else(|| serde_json::json!({}));
        let spec_json = serde_json::to_string(&spec).unwrap_or_else(|_| "{}".into());

        let conn = self.conn.lock().expect("projects mutex poisoned");
        conn.execute(
            "INSERT INTO projects (id, name, description, status, spec_json)
             VALUES (?1, ?2, ?3, 'planning', ?4)",
            params![id, name, req.description, spec_json],
        )
        .map_err(|e| e.to_string())?;

        Ok(ProjectRecord {
            id,
            name: name.to_string(),
            description: req.description.clone(),
            status: "planning".into(),
            spec,
            created_at: None,
            updated_at: None,
        })
    }

    pub fn get(&self, project_id: &str) -> Result<Option<ProjectRecord>, String> {
        let conn = self.conn.lock().expect("projects mutex poisoned");
        conn.query_row(
            "SELECT id, name, COALESCE(description, ''), COALESCE(status, 'planning'),
                    COALESCE(spec_json, '{}'), created_at, updated_at
             FROM projects WHERE id = ?1",
            params![project_id],
            |r| {
                let spec_str: String = r.get(4)?;
                let spec: Value = serde_json::from_str(&spec_str).unwrap_or_else(|_| serde_json::json!({}));
                Ok(ProjectRecord {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    description: r.get(2)?,
                    status: r.get(3)?,
                    spec,
                    created_at: r.get(5)?,
                    updated_at: r.get(6)?,
                })
            },
        )
        .optional()
        .map_err(|e| e.to_string())
    }

    pub fn approve(&self, project_id: &str) -> Result<bool, String> {
        let conn = self.conn.lock().expect("projects mutex poisoned");
        let changed = conn
            .execute(
                "UPDATE projects SET status = 'active', updated_at = CURRENT_TIMESTAMP WHERE id = ?1",
                params![project_id],
            )
            .map_err(|e| e.to_string())?;
        Ok(changed > 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn project_crud_and_approve() {
        let store = ProjectStore::open_in_memory().unwrap();
        let created = store
            .create(&ProjectCreateRequest {
                name: "Nexus Test".into(),
                description: "Pure Rust".into(),
                initial_spec: Some(serde_json::json!({ "tier": "local" })),
            })
            .unwrap();
        assert_eq!(created.status, "planning");
        assert_eq!(store.list().unwrap().len(), 1);
        assert!(store.approve(&created.id).unwrap());
        let fetched = store.get(&created.id).unwrap().unwrap();
        assert_eq!(fetched.status, "active");
        assert_eq!(fetched.spec["tier"], "local");
    }
}
