//! Pure-Rust SQLite Conversations, Revision Branching & FTS5 Search Store (Step 6.1).
//!
//! Schema-compatible with Python migrations `0002_chat_history_fts5.py` and
//! `0017_conversation_revisions.py`, reading/writing the existing `nexus.db`.

use nexus_db::rusqlite::{params, Connection, OptionalExtension, Row};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

pub type SharedConversationStore = Arc<ConversationStore>;

const ALLOWED_CONTEXT_META_KEYS: &[&str] = &[
    "capture_id",
    "generation_seq",
    "capture_mode",
    "source_label",
    "captured_at",
    "normalized_dimensions",
    "model",
];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConversationSummary {
    pub id: String,
    pub title: String,
    pub project_id: Option<String>,
    pub model_name: Option<String>,
    pub archived: bool,
    pub active_branch_id: String,
    pub created_at: Option<String>,
    pub updated_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message_count: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_message_preview: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConversationBranch {
    pub id: String,
    pub conversation_id: String,
    pub parent_branch_id: Option<String>,
    pub fork_point_message_id: Option<i64>,
    pub edit_root_message_id: Option<i64>,
    pub label: String,
    pub revision_index: i64,
    pub created_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MessageRecord {
    pub id: i64,
    pub conversation_id: String,
    pub role: String,
    pub content: String,
    pub model_name: Option<String>,
    pub provider: Option<String>,
    pub tokens_per_second: Option<f64>,
    pub eval_count: Option<i64>,
    pub branch_id: String,
    pub parent_message_id: Option<i64>,
    pub revision_number: i64,
    pub edited_from_message_id: Option<i64>,
    pub superseded_by_branch_id: Option<String>,
    pub is_active: bool,
    pub status: String,
    pub context_meta: Option<Value>,
    pub created_at: Option<String>,
    pub updated_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConversationDetail {
    pub id: String,
    pub title: String,
    pub project_id: Option<String>,
    pub model_name: Option<String>,
    pub archived: bool,
    pub active_branch_id: String,
    pub created_at: Option<String>,
    pub updated_at: Option<String>,
    pub messages: Vec<MessageRecord>,
    pub branches: Vec<ConversationBranch>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchHit {
    pub conversation_id: String,
    pub title: String,
    pub snippet: String,
    pub updated_at: Option<String>,
    pub match_source: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CreateConversationRequest {
    #[serde(default = "default_title")]
    pub title: String,
    pub project_id: Option<String>,
    pub model_name: Option<String>,
}

fn default_title() -> String {
    "New Chat".to_string()
}

#[derive(Debug, Clone, Deserialize)]
pub struct AppendMessageRequest {
    pub role: String,
    pub content: String,
    pub model_name: Option<String>,
    pub provider: Option<String>,
    pub tokens_per_second: Option<f64>,
    pub eval_count: Option<i64>,
    pub branch_id: Option<String>,
    pub parent_message_id: Option<i64>,
    #[serde(default = "default_status")]
    pub status: String,
    pub context_meta: Option<Value>,
}

fn default_status() -> String {
    "completed".to_string()
}

#[derive(Debug, Clone, Deserialize)]
pub struct EditMessageRequest {
    pub content: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct UpdateConversationRequest {
    pub title: Option<String>,
    pub archived: Option<bool>,
}

#[derive(Debug)]
pub enum ConversationError {
    BadRequest(String),
    NotFound(String),
    Db(String),
}

impl From<nexus_db::rusqlite::Error> for ConversationError {
    fn from(err: nexus_db::rusqlite::Error) -> Self {
        Self::Db(err.to_string())
    }
}

pub struct ConversationStore {
    conn: Mutex<Connection>,
}

impl ConversationStore {
    pub fn open_file(path: &Path) -> Result<Self, nexus_db::rusqlite::Error> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                let _ = std::fs::create_dir_all(parent);
            }
        }
        let conn = Connection::open(path)?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        conn.busy_timeout(std::time::Duration::from_millis(5000))?;
        let store = Self {
            conn: Mutex::new(conn),
        };
        store.init_schema()?;
        Ok(store)
    }

    pub fn open_in_memory() -> Result<Self, nexus_db::rusqlite::Error> {
        let conn = Connection::open_in_memory()?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        let store = Self {
            conn: Mutex::new(conn),
        };
        store.init_schema()?;
        Ok(store)
    }

    fn init_schema(&self) -> Result<(), nexus_db::rusqlite::Error> {
        let conn = self.conn.lock().expect("conversations mutex poisoned");
        conn.execute_batch(
            "
            CREATE TABLE IF NOT EXISTS projects (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL DEFAULT ''
            );
            CREATE TABLE IF NOT EXISTS conversations (
                id TEXT PRIMARY KEY,
                title TEXT NOT NULL,
                project_id TEXT,
                model_name TEXT,
                archived INTEGER NOT NULL DEFAULT 0,
                active_branch_id TEXT NOT NULL DEFAULT 'main',
                created_at TIMESTAMP DEFAULT CURRENT_TIMESTAMP,
                updated_at TIMESTAMP DEFAULT CURRENT_TIMESTAMP
            );
            CREATE TABLE IF NOT EXISTS messages (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                conversation_id TEXT NOT NULL,
                role TEXT NOT NULL CHECK(role IN ('user', 'assistant', 'system')),
                content TEXT NOT NULL,
                model_name TEXT,
                provider TEXT,
                tokens_per_second REAL,
                eval_count INTEGER,
                branch_id TEXT NOT NULL DEFAULT 'main',
                parent_message_id INTEGER,
                revision_number INTEGER NOT NULL DEFAULT 1,
                edited_from_message_id INTEGER,
                superseded_by_branch_id TEXT,
                is_active INTEGER NOT NULL DEFAULT 1,
                status TEXT NOT NULL DEFAULT 'completed',
                context_meta_json TEXT,
                created_at TIMESTAMP DEFAULT CURRENT_TIMESTAMP,
                updated_at TIMESTAMP,
                FOREIGN KEY(conversation_id) REFERENCES conversations(id) ON DELETE CASCADE
            );
            CREATE TABLE IF NOT EXISTS conversation_branches (
                id TEXT NOT NULL,
                conversation_id TEXT NOT NULL,
                parent_branch_id TEXT,
                fork_point_message_id INTEGER,
                edit_root_message_id INTEGER,
                label TEXT NOT NULL DEFAULT 'Main',
                revision_index INTEGER NOT NULL DEFAULT 1,
                created_at TIMESTAMP DEFAULT CURRENT_TIMESTAMP,
                PRIMARY KEY (conversation_id, id),
                FOREIGN KEY(conversation_id) REFERENCES conversations(id) ON DELETE CASCADE
            );
            CREATE VIRTUAL TABLE IF NOT EXISTS messages_fts USING fts5(
                content,
                conversation_id UNINDEXED,
                content='messages',
                content_rowid='id',
                tokenize='unicode61'
            );
            CREATE TRIGGER IF NOT EXISTS trg_messages_ai AFTER INSERT ON messages BEGIN
                INSERT INTO messages_fts(rowid, content, conversation_id)
                VALUES (new.id, new.content, new.conversation_id);
            END;
            CREATE TRIGGER IF NOT EXISTS trg_messages_ad AFTER DELETE ON messages BEGIN
                INSERT INTO messages_fts(messages_fts, rowid, content, conversation_id)
                VALUES ('delete', old.id, old.content, old.conversation_id);
            END;
            CREATE TRIGGER IF NOT EXISTS trg_messages_au AFTER UPDATE ON messages BEGIN
                INSERT INTO messages_fts(messages_fts, rowid, content, conversation_id)
                VALUES ('delete', old.id, old.content, old.conversation_id);
                INSERT INTO messages_fts(rowid, content, conversation_id)
                VALUES (new.id, new.content, new.conversation_id);
            END;
            ",
        )?;
        Ok(())
    }

    pub fn create_conversation(
        &self,
        title: &str,
        project_id: Option<&str>,
        model_name: Option<&str>,
    ) -> Result<ConversationSummary, ConversationError> {
        let conn = self.conn.lock().expect("conversations mutex poisoned");
        let conv_id = generate_id("conv");
        let clean_title = {
            let trimmed = title.trim();
            if trimmed.is_empty() {
                "New Chat".to_string()
            } else {
                trimmed.to_string()
            }
        };
        let resolved_project_id = match project_id {
            Some(pid) if !pid.trim().is_empty() => {
                let exists: Option<String> = conn
                    .query_row(
                        "SELECT id FROM projects WHERE id = ?1",
                        params![pid],
                        |r| r.get(0),
                    )
                    .optional()?;
                exists
            }
            _ => None,
        };
        conn.execute(
            "INSERT INTO conversations (id, title, project_id, model_name, active_branch_id)
             VALUES (?1, ?2, ?3, ?4, 'main')",
            params![conv_id, clean_title, resolved_project_id, model_name],
        )?;
        ensure_main_branch(&conn, &conv_id)?;
        let row = conn.query_row(
            "SELECT id, title, project_id, model_name, archived, active_branch_id, created_at, updated_at
             FROM conversations WHERE id = ?1",
            params![conv_id],
            map_conversation_summary,
        )?;
        Ok(row)
    }

    pub fn list_conversations(
        &self,
        limit: usize,
        include_archived: bool,
        project_id: Option<&str>,
    ) -> Result<Vec<ConversationSummary>, ConversationError> {
        let conn = self.conn.lock().expect("conversations mutex poisoned");
        let lim = limit.clamp(1, 200) as i64;

        let mut sql = String::from(
            "SELECT c.id, c.title, c.project_id, c.model_name, c.archived,
                    COALESCE(c.active_branch_id, 'main') AS active_branch_id,
                    c.created_at, c.updated_at,
                    (SELECT COUNT(*) FROM messages m
                     WHERE m.conversation_id = c.id
                       AND COALESCE(m.branch_id, 'main') = COALESCE(c.active_branch_id, 'main')
                       AND COALESCE(m.is_active, 1) = 1) AS message_count,
                    (SELECT SUBSTR(m.content, 1, 120) FROM messages m
                     WHERE m.conversation_id = c.id
                       AND COALESCE(m.branch_id, 'main') = COALESCE(c.active_branch_id, 'main')
                       AND COALESCE(m.is_active, 1) = 1
                     ORDER BY m.id DESC LIMIT 1) AS last_message_preview
             FROM conversations c WHERE 1=1",
        );
        if !include_archived {
            sql.push_str(" AND COALESCE(c.archived, 0) = 0");
        }
        if project_id.is_some() {
            sql.push_str(" AND c.project_id = ?1 ORDER BY c.updated_at DESC LIMIT ?2");
            let mut stmt = conn.prepare(&sql)?;
            let rows = stmt
                .query_map(params![project_id.unwrap(), lim], map_conversation_list_row)?
                .collect::<Result<Vec<_>, _>>()?;
            return Ok(rows);
        }
        sql.push_str(" ORDER BY c.updated_at DESC LIMIT ?1");
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt
            .query_map(params![lim], map_conversation_list_row)?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn get_conversation(
        &self,
        conversation_id: &str,
        branch_id: Option<&str>,
    ) -> Result<Option<ConversationDetail>, ConversationError> {
        let conn = self.conn.lock().expect("conversations mutex poisoned");
        fetch_conversation_detail(&conn, conversation_id, branch_id)
    }

    pub fn append_message(
        &self,
        conversation_id: &str,
        req: &AppendMessageRequest,
    ) -> Result<Option<MessageRecord>, ConversationError> {
        let role = req.role.trim().to_lowercase();
        if role != "user" && role != "assistant" && role != "system" {
            return Err(ConversationError::BadRequest(
                "role must be 'user', 'assistant', or 'system'".into(),
            ));
        }
        let content = req.content.trim();
        if content.is_empty() {
            return Err(ConversationError::BadRequest(
                "Message content cannot be empty".into(),
            ));
        }
        let status = if req.status.trim().is_empty() {
            "completed"
        } else {
            req.status.trim()
        };
        let meta_json = sanitize_context_meta(req.context_meta.as_ref());

        let conn = self.conn.lock().expect("conversations mutex poisoned");
        let conv_meta: Option<(String, String)> = conn
            .query_row(
                "SELECT title, COALESCE(active_branch_id, 'main') FROM conversations WHERE id = ?1",
                params![conversation_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let Some((current_title, active_branch)) = conv_meta else {
            return Ok(None);
        };
        let target_branch = req
            .branch_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&active_branch)
            .to_string();
        ensure_main_branch(&conn, conversation_id)?;

        let parent_id = match req.parent_message_id {
            Some(pid) => Some(pid),
            None => conn
                .query_row(
                    "SELECT id FROM messages
                     WHERE conversation_id = ?1 AND COALESCE(branch_id, 'main') = ?2 AND COALESCE(is_active, 1) = 1
                     ORDER BY id DESC LIMIT 1",
                    params![conversation_id, target_branch],
                    |r| r.get(0),
                )
                .optional()?,
        };

        conn.execute(
            "INSERT INTO messages (
                conversation_id, role, content, model_name, provider,
                tokens_per_second, eval_count, branch_id, parent_message_id,
                revision_number, is_active, status, context_meta_json
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 1, 1, ?10, ?11)",
            params![
                conversation_id,
                role,
                content,
                req.model_name,
                req.provider,
                req.tokens_per_second,
                req.eval_count,
                target_branch,
                parent_id,
                status,
                meta_json
            ],
        )?;
        let msg_id = conn.last_insert_rowid();

        if role == "user" && current_title == "New Chat" {
            let new_title = derive_auto_title(content, 48);
            conn.execute(
                "UPDATE conversations SET title = ?1, updated_at = CURRENT_TIMESTAMP WHERE id = ?2",
                params![new_title, conversation_id],
            )?;
        } else {
            conn.execute(
                "UPDATE conversations SET updated_at = CURRENT_TIMESTAMP WHERE id = ?1",
                params![conversation_id],
            )?;
        }

        let msg = conn.query_row(
            "SELECT id, conversation_id, role, content, model_name, provider,
                    tokens_per_second, eval_count, branch_id, parent_message_id,
                    revision_number, edited_from_message_id, superseded_by_branch_id,
                    is_active, status, context_meta_json, created_at, updated_at
             FROM messages WHERE id = ?1",
            params![msg_id],
            map_message_row,
        )?;
        Ok(Some(msg))
    }

    pub fn edit_user_message(
        &self,
        conversation_id: &str,
        message_id: i64,
        new_content: &str,
    ) -> Result<Option<Value>, ConversationError> {
        let content = new_content.trim();
        if content.is_empty() {
            return Err(ConversationError::BadRequest(
                "Edited message content cannot be empty".into(),
            ));
        }
        let conn = self.conn.lock().expect("conversations mutex poisoned");
        let orig: Option<(String, String, Option<i64>)> = conn
            .query_row(
                "SELECT role, COALESCE(branch_id, 'main'), parent_message_id
                 FROM messages WHERE id = ?1 AND conversation_id = ?2",
                params![message_id, conversation_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        let Some((role, orig_branch, parent_id)) = orig else {
            return Ok(None);
        };
        if role != "user" {
            return Err(ConversationError::BadRequest(
                "Only user messages can be edited".into(),
            ));
        }
        ensure_main_branch(&conn, conversation_id)?;

        let next_rev: i64 = conn.query_row(
            "SELECT COALESCE(MAX(revision_index), 1) + 1 FROM conversation_branches WHERE conversation_id = ?1",
            params![conversation_id],
            |r| r.get(0),
        )?;
        let new_branch_id = generate_id("br");
        let label = format!("Rev {next_rev}");

        conn.execute(
            "INSERT INTO conversation_branches (
                id, conversation_id, parent_branch_id, fork_point_message_id,
                edit_root_message_id, label, revision_index
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                new_branch_id,
                conversation_id,
                orig_branch,
                parent_id,
                message_id,
                label,
                next_rev
            ],
        )?;

        // Mark original and subsequent messages on old branch as superseded.
        conn.execute(
            "UPDATE messages
             SET is_active = 0, superseded_by_branch_id = ?1, updated_at = CURRENT_TIMESTAMP
             WHERE conversation_id = ?2 AND COALESCE(branch_id, 'main') = ?3 AND id >= ?4",
            params![new_branch_id, conversation_id, orig_branch, message_id],
        )?;

        // Insert the revised user message on the new branch.
        conn.execute(
            "INSERT INTO messages (
                conversation_id, role, content, branch_id, parent_message_id,
                revision_number, edited_from_message_id, is_active, status
             ) VALUES (?1, 'user', ?2, ?3, ?4, ?5, ?6, 1, 'completed')",
            params![
                conversation_id,
                content,
                new_branch_id,
                parent_id,
                next_rev,
                message_id
            ],
        )?;
        let edited_msg_id = conn.last_insert_rowid();

        conn.execute(
            "UPDATE conversations SET active_branch_id = ?1, updated_at = CURRENT_TIMESTAMP WHERE id = ?2",
            params![new_branch_id, conversation_id],
        )?;

        let detail = fetch_conversation_detail(&conn, conversation_id, Some(&new_branch_id))?;
        Ok(Some(serde_json::json!({
            "branch_id": new_branch_id,
            "edited_message_id": edited_msg_id,
            "conversation": detail,
        })))
    }

    pub fn prepare_regenerate(
        &self,
        conversation_id: &str,
        message_id: i64,
    ) -> Result<Option<Value>, ConversationError> {
        let conn = self.conn.lock().expect("conversations mutex poisoned");
        let target: Option<(String, String)> = conn
            .query_row(
                "SELECT role, COALESCE(branch_id, 'main') FROM messages
                 WHERE id = ?1 AND conversation_id = ?2",
                params![message_id, conversation_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let Some((_role, branch_id)) = target else {
            return Ok(None);
        };
        conn.execute(
            "UPDATE messages
             SET is_active = 0, updated_at = CURRENT_TIMESTAMP
             WHERE conversation_id = ?1 AND COALESCE(branch_id, 'main') = ?2 AND id >= ?3",
            params![conversation_id, branch_id, message_id],
        )?;
        conn.execute(
            "UPDATE conversations SET updated_at = CURRENT_TIMESTAMP WHERE id = ?1",
            params![conversation_id],
        )?;
        let detail = fetch_conversation_detail(&conn, conversation_id, Some(&branch_id))?;
        Ok(Some(serde_json::json!({
            "invalidated_from_message_id": message_id,
            "branch_id": branch_id,
            "conversation": detail,
        })))
    }

    pub fn delete_message(
        &self,
        conversation_id: &str,
        message_id: i64,
    ) -> Result<Option<ConversationDetail>, ConversationError> {
        let conn = self.conn.lock().expect("conversations mutex poisoned");
        let deleted = conn.execute(
            "DELETE FROM messages WHERE id = ?1 AND conversation_id = ?2",
            params![message_id, conversation_id],
        )?;
        if deleted == 0 {
            return Ok(None);
        }
        conn.execute(
            "UPDATE conversations SET updated_at = CURRENT_TIMESTAMP WHERE id = ?1",
            params![conversation_id],
        )?;
        fetch_conversation_detail(&conn, conversation_id, None)
    }

    pub fn switch_branch(
        &self,
        conversation_id: &str,
        branch_id: &str,
    ) -> Result<Option<ConversationDetail>, ConversationError> {
        let conn = self.conn.lock().expect("conversations mutex poisoned");
        ensure_main_branch(&conn, conversation_id)?;
        let exists: Option<String> = conn
            .query_row(
                "SELECT id FROM conversation_branches WHERE conversation_id = ?1 AND id = ?2",
                params![conversation_id, branch_id],
                |r| r.get(0),
            )
            .optional()?;
        if exists.is_none() {
            return Ok(None);
        }
        conn.execute(
            "UPDATE conversations SET active_branch_id = ?1, updated_at = CURRENT_TIMESTAMP WHERE id = ?2",
            params![branch_id, conversation_id],
        )?;
        fetch_conversation_detail(&conn, conversation_id, Some(branch_id))
    }

    pub fn update_conversation(
        &self,
        conversation_id: &str,
        req: &UpdateConversationRequest,
    ) -> Result<Option<ConversationSummary>, ConversationError> {
        let conn = self.conn.lock().expect("conversations mutex poisoned");
        let exists: Option<String> = conn
            .query_row(
                "SELECT id FROM conversations WHERE id = ?1",
                params![conversation_id],
                |r| r.get(0),
            )
            .optional()?;
        if exists.is_none() {
            return Ok(None);
        }
        if let Some(ref title) = req.title {
            let trimmed = title.trim();
            if !trimmed.is_empty() {
                conn.execute(
                    "UPDATE conversations SET title = ?1, updated_at = CURRENT_TIMESTAMP WHERE id = ?2",
                    params![trimmed, conversation_id],
                )?;
            }
        }
        if let Some(archived) = req.archived {
            conn.execute(
                "UPDATE conversations SET archived = ?1, updated_at = CURRENT_TIMESTAMP WHERE id = ?2",
                params![if archived { 1 } else { 0 }, conversation_id],
            )?;
        }
        let row = conn.query_row(
            "SELECT id, title, project_id, model_name, archived,
                    COALESCE(active_branch_id, 'main') AS active_branch_id,
                    created_at, updated_at
             FROM conversations WHERE id = ?1",
            params![conversation_id],
            map_conversation_summary,
        )?;
        Ok(Some(row))
    }

    pub fn delete_conversation(&self, conversation_id: &str) -> Result<bool, ConversationError> {
        let conn = self.conn.lock().expect("conversations mutex poisoned");
        let deleted = conn.execute(
            "DELETE FROM conversations WHERE id = ?1",
            params![conversation_id],
        )?;
        Ok(deleted > 0)
    }

    pub fn search_conversations(
        &self,
        query: &str,
        limit: usize,
    ) -> Result<Vec<SearchHit>, ConversationError> {
        let conn = self.conn.lock().expect("conversations mutex poisoned");
        let lim = limit.clamp(1, 100) as i64;
        let Some(fts_q) = build_fts_match_query(query) else {
            return Ok(vec![]);
        };
        let mut results: Vec<SearchHit> = Vec::new();
        let mut seen = std::collections::HashSet::new();

        let like_pattern = format!("%{}%", query.trim());
        {
            let mut stmt = conn.prepare(
                "SELECT id, title, updated_at FROM conversations
                 WHERE COALESCE(archived, 0) = 0 AND title LIKE ?1
                 ORDER BY updated_at DESC LIMIT ?2",
            )?;
            let rows = stmt.query_map(params![like_pattern, lim], |r| {
                let id: String = r.get(0)?;
                let title: String = r.get(1)?;
                let updated_at: Option<String> = r.get(2)?;
                Ok(SearchHit {
                    conversation_id: id,
                    snippet: title.clone(),
                    title,
                    updated_at,
                    match_source: "title".into(),
                })
            })?;
            for row in rows {
                let hit = row?;
                seen.insert(hit.conversation_id.clone());
                results.push(hit);
            }
        }

        if results.len() < lim as usize {
            let mut stmt = conn.prepare(
                "SELECT m.conversation_id, c.title, SUBSTR(m.content, 1, 140), c.updated_at
                 FROM messages_fts f
                 JOIN messages m ON m.id = f.rowid
                 JOIN conversations c ON c.id = m.conversation_id
                 WHERE messages_fts MATCH ?1
                   AND COALESCE(c.archived, 0) = 0
                   AND COALESCE(m.is_active, 1) = 1
                 ORDER BY bm25(messages_fts), c.updated_at DESC
                 LIMIT ?2",
            )?;
            let rows = stmt.query_map(params![fts_q, lim], |r| {
                Ok(SearchHit {
                    conversation_id: r.get(0)?,
                    title: r.get(1)?,
                    snippet: r.get(2)?,
                    updated_at: r.get(3)?,
                    match_source: "message".into(),
                })
            })?;
            for row in rows {
                let hit = row?;
                if seen.insert(hit.conversation_id.clone()) {
                    results.push(hit);
                    if results.len() >= lim as usize {
                        break;
                    }
                }
            }
        }

        Ok(results)
    }
}

fn ensure_main_branch(conn: &Connection, conversation_id: &str) -> Result<(), nexus_db::rusqlite::Error> {
    conn.execute(
        "INSERT OR IGNORE INTO conversation_branches (id, conversation_id, label, revision_index)
         VALUES ('main', ?1, 'Main', 1)",
        params![conversation_id],
    )?;
    Ok(())
}

fn fetch_conversation_detail(
    conn: &Connection,
    conversation_id: &str,
    branch_override: Option<&str>,
) -> Result<Option<ConversationDetail>, ConversationError> {
    let header: Option<ConversationSummary> = conn
        .query_row(
            "SELECT id, title, project_id, model_name, archived,
                    COALESCE(active_branch_id, 'main') AS active_branch_id,
                    created_at, updated_at
             FROM conversations WHERE id = ?1",
            params![conversation_id],
            map_conversation_summary,
        )
        .optional()?;
    let Some(conv) = header else {
        return Ok(None);
    };
    let branch_id = branch_override
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&conv.active_branch_id)
        .to_string();

    let mut msg_stmt = conn.prepare(
        "SELECT id, conversation_id, role, content, model_name, provider,
                tokens_per_second, eval_count, branch_id, parent_message_id,
                revision_number, edited_from_message_id, superseded_by_branch_id,
                is_active, status, context_meta_json, created_at, updated_at
         FROM messages
         WHERE conversation_id = ?1
           AND COALESCE(branch_id, 'main') = ?2
           AND COALESCE(is_active, 1) = 1
         ORDER BY id ASC",
    )?;
    let messages = msg_stmt
        .query_map(params![conversation_id, branch_id], map_message_row)?
        .collect::<Result<Vec<_>, _>>()?;

    let mut br_stmt = conn.prepare(
        "SELECT id, conversation_id, parent_branch_id, fork_point_message_id,
                edit_root_message_id, label, revision_index, created_at
         FROM conversation_branches
         WHERE conversation_id = ?1
         ORDER BY revision_index ASC, created_at ASC",
    )?;
    let branches = br_stmt
        .query_map(params![conversation_id], |r| {
            Ok(ConversationBranch {
                id: r.get(0)?,
                conversation_id: r.get(1)?,
                parent_branch_id: r.get(2)?,
                fork_point_message_id: r.get(3)?,
                edit_root_message_id: r.get(4)?,
                label: r.get(5)?,
                revision_index: r.get(6)?,
                created_at: r.get(7)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;

    Ok(Some(ConversationDetail {
        id: conv.id,
        title: conv.title,
        project_id: conv.project_id,
        model_name: conv.model_name,
        archived: conv.archived,
        active_branch_id: branch_id,
        created_at: conv.created_at,
        updated_at: conv.updated_at,
        messages,
        branches,
    }))
}

fn map_conversation_summary(r: &Row<'_>) -> Result<ConversationSummary, nexus_db::rusqlite::Error> {
    let archived_int: i64 = r.get(4)?;
    Ok(ConversationSummary {
        id: r.get(0)?,
        title: r.get(1)?,
        project_id: r.get(2)?,
        model_name: r.get(3)?,
        archived: archived_int != 0,
        active_branch_id: r.get(5)?,
        created_at: r.get(6)?,
        updated_at: r.get(7)?,
        message_count: None,
        last_message_preview: None,
    })
}

fn map_conversation_list_row(r: &Row<'_>) -> Result<ConversationSummary, nexus_db::rusqlite::Error> {
    let archived_int: i64 = r.get(4)?;
    Ok(ConversationSummary {
        id: r.get(0)?,
        title: r.get(1)?,
        project_id: r.get(2)?,
        model_name: r.get(3)?,
        archived: archived_int != 0,
        active_branch_id: r.get(5)?,
        created_at: r.get(6)?,
        updated_at: r.get(7)?,
        message_count: r.get(8)?,
        last_message_preview: r.get(9)?,
    })
}

fn map_message_row(r: &Row<'_>) -> Result<MessageRecord, nexus_db::rusqlite::Error> {
    let raw_meta: Option<String> = r.get(15)?;
    let parsed_meta = raw_meta
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .and_then(|s| serde_json::from_str::<Value>(s).ok());
    let is_active_int: i64 = r.get::<_, Option<i64>>(13)?.unwrap_or(1);
    Ok(MessageRecord {
        id: r.get(0)?,
        conversation_id: r.get(1)?,
        role: r.get(2)?,
        content: r.get(3)?,
        model_name: r.get(4)?,
        provider: r.get(5)?,
        tokens_per_second: r.get(6)?,
        eval_count: r.get(7)?,
        branch_id: r.get::<_, Option<String>>(8)?.unwrap_or_else(|| "main".into()),
        parent_message_id: r.get(9)?,
        revision_number: r.get::<_, Option<i64>>(10)?.unwrap_or(1),
        edited_from_message_id: r.get(11)?,
        superseded_by_branch_id: r.get(12)?,
        is_active: is_active_int != 0,
        status: r
            .get::<_, Option<String>>(14)?
            .unwrap_or_else(|| "completed".into()),
        context_meta: parsed_meta,
        created_at: r.get(16)?,
        updated_at: r.get(17)?,
    })
}

fn sanitize_context_meta(meta: Option<&Value>) -> Option<String> {
    let obj = meta?.as_object()?;
    let mut cleaned = serde_json::Map::new();
    for key in ALLOWED_CONTEXT_META_KEYS {
        if let Some(val) = obj.get(*key) {
            match val {
                Value::String(s) => {
                    let clipped: String = s.chars().take(160).collect();
                    cleaned.insert((*key).to_string(), Value::String(clipped));
                }
                Value::Number(_) | Value::Bool(_) => {
                    cleaned.insert((*key).to_string(), val.clone());
                }
                _ => {}
            }
        }
    }
    if cleaned.is_empty() {
        None
    } else {
        serde_json::to_string(&Value::Object(cleaned)).ok()
    }
}

fn derive_auto_title(content: &str, max_len: usize) -> String {
    let clean = content.split_whitespace().collect::<Vec<_>>().join(" ");
    if clean.is_empty() {
        return "New Chat".into();
    }
    if clean.chars().count() <= max_len {
        return clean;
    }
    let truncated: String = clean.chars().take(max_len - 1).collect();
    format!("{}…", truncated.trim_end())
}

fn build_fts_match_query(raw: &str) -> Option<String> {
    let mut tokens = Vec::new();
    for tok in raw.split(|c: char| !c.is_alphanumeric() && c != '_') {
        if !tok.is_empty() {
            tokens.push(format!("\"{tok}\"*"));
            if tokens.len() >= 8 {
                break;
            }
        }
    }
    if tokens.is_empty() {
        None
    } else {
        Some(tokens.join(" "))
    }
}

fn generate_id(prefix: &str) -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    format!("{prefix}_{:x}", nanos & 0xFFFF_FFFF_FFFF)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conversation_crud_auto_title_and_fts_search() {
        let store = ConversationStore::open_in_memory().unwrap();
        let conv = store.create_conversation("New Chat", None, Some("qwen2.5:3b")).unwrap();
        assert_eq!(conv.title, "New Chat");

        let msg = store
            .append_message(
                &conv.id,
                &AppendMessageRequest {
                    role: "user".into(),
                    content: "Explain Rust ownership rules".into(),
                    model_name: Some("qwen2.5:3b".into()),
                    provider: Some("ollama".into()),
                    tokens_per_second: None,
                    eval_count: None,
                    branch_id: None,
                    parent_message_id: None,
                    status: "completed".into(),
                    context_meta: None,
                },
            )
            .unwrap()
            .unwrap();
        assert_eq!(msg.role, "user");

        let list = store.list_conversations(20, false, None).unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].title, "Explain Rust ownership rules");
        assert_eq!(list[0].message_count, Some(1));

        let hits = store.search_conversations("ownership", 10).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].conversation_id, conv.id);

        assert!(store.delete_conversation(&conv.id).unwrap());
        assert!(store.list_conversations(20, false, None).unwrap().is_empty());
    }

    #[test]
    fn edit_creates_revision_branch_and_switch_restores_main() {
        let store = ConversationStore::open_in_memory().unwrap();
        let conv = store.create_conversation("Branch Test", None, None).unwrap();
        let m1 = store
            .append_message(
                &conv.id,
                &AppendMessageRequest {
                    role: "user".into(),
                    content: "Original question".into(),
                    model_name: None,
                    provider: None,
                    tokens_per_second: None,
                    eval_count: None,
                    branch_id: None,
                    parent_message_id: None,
                    status: "completed".into(),
                    context_meta: None,
                },
            )
            .unwrap()
            .unwrap();

        let edited = store
            .edit_user_message(&conv.id, m1.id, "Updated question")
            .unwrap()
            .unwrap();
        let new_branch = edited["branch_id"].as_str().unwrap().to_string();
        assert_ne!(new_branch, "main");

        let detail = store.get_conversation(&conv.id, None).unwrap().unwrap();
        assert_eq!(detail.active_branch_id, new_branch);
        assert_eq!(detail.messages.len(), 1);
        assert_eq!(detail.messages[0].content, "Updated question");
        assert_eq!(detail.branches.len(), 2);

        let switched = store.switch_branch(&conv.id, "main").unwrap().unwrap();
        assert_eq!(switched.active_branch_id, "main");
    }
}
