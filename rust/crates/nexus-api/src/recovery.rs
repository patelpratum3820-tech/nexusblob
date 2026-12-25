//! Step 2: Crash-Safe, Conflict-Aware Pure-Rust Recovery Journal.
//!
//! Uses SQLite (via `nexus-db` bundled `rusqlite`) so every approved file change
//! is recorded *before* execution with file identity metadata.
//!
//! Safety invariants:
//! - Explicit state machine: PREPARED -> EXECUTING -> COMPLETED -> UNDO_REQUESTED
//!   -> UNDONE | FAILED | NOT_RECOVERABLE.
//! - NEVER overwrites an existing file during undo/restore (returns Conflict).
//! - Honestly marks operations with no backup/recycle-bin method as NOT_RECOVERABLE.

use serde::{Deserialize, Serialize};
use std::fs;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::UNIX_EPOCH;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecoveryEntry {
    pub id: i64,
    pub operation: String, // "move" | "rename" | "edit" | "delete"
    pub original_path: String,
    pub dest_path: String,
    pub file_size: i64,
    pub modified_epoch_ms: i64,
    pub fingerprint: String,
    pub recovery_method: String, // "journal_move" | "backup_copy" | "recycle_bin" | "none"
    pub backup_path: String,
    pub status: String, // PREPARED | EXECUTING | COMPLETED | UNDO_REQUESTED | UNDONE | FAILED | NOT_RECOVERABLE
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UndoError {
    NotFound(String),
    NotRecoverable(String),
    Conflict(String),
    Io(String),
}

/// Fast deterministic 64-bit FNV-1a hex fingerprint of file bytes (zero extra crates).
pub fn fingerprint_file(path: &Path) -> Option<(i64, i64, String)> {
    let meta = fs::metadata(path).ok()?;
    let size = meta.len() as i64;
    let mtime_ms = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    let data = fs::read(path).ok()?;
    let mut hash: u64 = 0xcbf29ce484222325;
    for byte in data {
        hash ^= byte as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    Some((size, mtime_ms, format!("{hash:016x}")))
}

fn is_valid_status(s: &str) -> bool {
    matches!(
        s,
        "PREPARED"
            | "EXECUTING"
            | "COMPLETED"
            | "UNDO_REQUESTED"
            | "UNDONE"
            | "FAILED"
            | "NOT_RECOVERABLE"
    )
}

pub struct RecoveryStore {
    conn: Mutex<nexus_db::rusqlite::Connection>,
}

impl RecoveryStore {
    pub fn open_file(path: &Path) -> Result<Self, String> {
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let conn = nexus_db::rusqlite::Connection::open(path)
            .map_err(|e| format!("Failed to open recovery DB: {e}"))?;
        let store = Self {
            conn: Mutex::new(conn),
        };
        store.init_schema()?;
        Ok(store)
    }

    pub fn open_in_memory() -> Result<Self, String> {
        let conn = nexus_db::rusqlite::Connection::open_in_memory()
            .map_err(|e| format!("Failed to open in-memory recovery DB: {e}"))?;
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
            CREATE TABLE IF NOT EXISTS nexus_recovery_journal (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                operation TEXT NOT NULL,
                original_path TEXT NOT NULL,
                dest_path TEXT NOT NULL DEFAULT '',
                file_size INTEGER NOT NULL DEFAULT 0,
                modified_epoch_ms INTEGER NOT NULL DEFAULT 0,
                fingerprint TEXT NOT NULL DEFAULT '',
                recovery_method TEXT NOT NULL,
                backup_path TEXT NOT NULL DEFAULT '',
                status TEXT NOT NULL DEFAULT 'PREPARED',
                detail TEXT NOT NULL DEFAULT '',
                updated_at TEXT DEFAULT CURRENT_TIMESTAMP
            );
            ",
        )
        .map_err(|e| format!("Failed to initialize recovery schema: {e}"))
    }

    pub fn prepare_entry(
        &self,
        operation: &str,
        original_path: &str,
        dest_path: &str,
        recovery_method: &str,
        backup_path: &str,
        detail: &str,
    ) -> Result<RecoveryEntry, String> {
        let op = operation.trim().to_ascii_lowercase();
        let method = recovery_method.trim().to_ascii_lowercase();
        if !matches!(op.as_str(), "move" | "rename" | "edit" | "delete") {
            return Err("operation must be move, rename, edit, or delete.".to_string());
        }
        if !matches!(
            method.as_str(),
            "journal_move" | "backup_copy" | "recycle_bin" | "none"
        ) {
            return Err("Invalid recovery_method.".to_string());
        }
        if original_path.trim().is_empty() {
            return Err("original_path is required.".to_string());
        }

        let (size, mtime_ms, fp) =
            fingerprint_file(Path::new(original_path)).unwrap_or((0, 0, String::new()));

        let initial_status = if op == "delete" && method == "none" {
            "NOT_RECOVERABLE"
        } else {
            "PREPARED"
        };

        let conn = self.conn.lock().map_err(|_| "DB lock poisoned".to_string())?;
        conn.execute(
            "INSERT INTO nexus_recovery_journal
             (operation, original_path, dest_path, file_size, modified_epoch_ms, fingerprint, recovery_method, backup_path, status, detail)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            nexus_db::rusqlite::params![
                op,
                original_path.trim(),
                dest_path.trim(),
                size,
                mtime_ms,
                fp,
                method,
                backup_path.trim(),
                initial_status,
                detail.trim(),
            ],
        )
        .map_err(|e| format!("Failed to insert recovery entry: {e}"))?;
        let id = conn.last_insert_rowid();
        drop(conn);
        self.get_entry(id)
    }

    pub fn update_status(&self, id: i64, status: &str, detail: &str) -> Result<RecoveryEntry, String> {
        let up = status.trim().to_ascii_uppercase();
        if !is_valid_status(&up) {
            return Err(format!("Invalid recovery status: {status}"));
        }
        let conn = self.conn.lock().map_err(|_| "DB lock poisoned".to_string())?;
        let n = conn
            .execute(
                "UPDATE nexus_recovery_journal SET status = ?1, detail = ?2, updated_at = CURRENT_TIMESTAMP WHERE id = ?3",
                nexus_db::rusqlite::params![up, detail.trim(), id],
            )
            .map_err(|e| format!("Failed to update status: {e}"))?;
        if n == 0 {
            return Err(format!("Recovery entry {id} not found."));
        }
        drop(conn);
        self.get_entry(id)
    }

    pub fn get_entry(&self, id: i64) -> Result<RecoveryEntry, String> {
        let conn = self.conn.lock().map_err(|_| "DB lock poisoned".to_string())?;
        conn.query_row(
            "SELECT id, operation, original_path, dest_path, file_size, modified_epoch_ms, fingerprint, recovery_method, backup_path, status, detail
             FROM nexus_recovery_journal WHERE id = ?1",
            [id],
            |r| {
                Ok(RecoveryEntry {
                    id: r.get(0)?,
                    operation: r.get(1)?,
                    original_path: r.get(2)?,
                    dest_path: r.get(3)?,
                    file_size: r.get(4)?,
                    modified_epoch_ms: r.get(5)?,
                    fingerprint: r.get(6)?,
                    recovery_method: r.get(7)?,
                    backup_path: r.get(8)?,
                    status: r.get(9)?,
                    detail: r.get(10)?,
                })
            },
        )
        .map_err(|e| format!("Recovery entry {id} not found: {e}"))
    }

    pub fn list_entries(&self, limit: i64) -> Result<Vec<RecoveryEntry>, String> {
        let cap = limit.clamp(1, 200);
        let conn = self.conn.lock().map_err(|_| "DB lock poisoned".to_string())?;
        let mut stmt = conn
            .prepare(
                "SELECT id, operation, original_path, dest_path, file_size, modified_epoch_ms, fingerprint, recovery_method, backup_path, status, detail
                 FROM nexus_recovery_journal ORDER BY id DESC LIMIT ?1",
            )
            .map_err(|e| format!("Query failed: {e}"))?;
        let rows = stmt
            .query_map([cap], |r| {
                Ok(RecoveryEntry {
                    id: r.get(0)?,
                    operation: r.get(1)?,
                    original_path: r.get(2)?,
                    dest_path: r.get(3)?,
                    file_size: r.get(4)?,
                    modified_epoch_ms: r.get(5)?,
                    fingerprint: r.get(6)?,
                    recovery_method: r.get(7)?,
                    backup_path: r.get(8)?,
                    status: r.get(9)?,
                    detail: r.get(10)?,
                })
            })
            .map_err(|e| format!("Map failed: {e}"))?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|e| format!("Row read failed: {e}"))
    }

    /// Safely reverse a journaled file move/rename or restore from a backup copy.
    /// NEVER overwrites an existing file at `original_path`.
    /// Crash-recovery reconciliation for `journal_move` entries:
    /// inspects the actual filesystem instead of trusting the stored journal status alone.
    pub fn reconcile_journal_entry(&self, id: i64) -> Result<RecoveryEntry, String> {
        let entry = self.get_entry(id)?;
        if entry.recovery_method != "journal_move" {
            return Ok(entry);
        }
        let orig = Path::new(&entry.original_path);
        let dest = Path::new(&entry.dest_path);
        let orig_exists = orig.exists();
        let dest_exists = dest.exists();

        let (next_status, detail) = match (orig_exists, dest_exists) {
            (false, true) => (
                "COMPLETED",
                "Reconciled from disk: source absent and destination exists.",
            ),
            (true, false) => {
                if entry.status == "UNDO_REQUESTED" {
                    ("UNDONE", "Reconciled from disk: undo restored original file.")
                } else {
                    ("FAILED", "Reconciled from disk: move never happened (source still present).")
                }
            }
            (true, true) => (
                "FAILED",
                "Conflict on disk: both source and destination exist. Refusing to overwrite.",
            ),
            (false, false) => (
                "NOT_RECOVERABLE",
                "Inconclusive on disk: neither source nor destination exists.",
            ),
        };
        self.update_status(id, next_status, detail)
    }

    pub fn undo_entry(&self, id: i64) -> Result<RecoveryEntry, UndoError> {
        let entry = self.get_entry(id).map_err(UndoError::NotFound)?;
        if entry.status == "UNDONE" {
            return Err(UndoError::Conflict("Entry has already been undone.".to_string()));
        }
        if entry.status == "UNDO_REQUESTED" {
            return Err(UndoError::Conflict("Undo is already in progress for this entry.".to_string()));
        }
        if entry.status == "NOT_RECOVERABLE" || entry.recovery_method == "none" {
            return Err(UndoError::NotRecoverable(
                "No recoverable backup or journal method exists for this entry.".to_string(),
            ));
        }

        // Atomically claim the undo slot so simultaneous undo requests cannot both run.
        {
            let conn = self.conn.lock().map_err(|_| UndoError::Io("DB lock poisoned".to_string()))?;
            let claimed = conn
                .execute(
                    "UPDATE nexus_recovery_journal
                     SET status = 'UNDO_REQUESTED',
                         detail = 'Attempting conflict-aware undo.',
                         updated_at = CURRENT_TIMESTAMP
                     WHERE id = ?1 AND status NOT IN ('UNDO_REQUESTED', 'UNDONE', 'NOT_RECOVERABLE')",
                    nexus_db::rusqlite::params![id],
                )
                .map_err(|e| UndoError::Io(format!("Failed to claim undo lock: {e}")))?;
            if claimed != 1 {
                return Err(UndoError::Conflict(
                    "Undo already claimed or entry is no longer undoable.".to_string(),
                ));
            }
        }
        let orig = Path::new(&entry.original_path);

        match entry.recovery_method.as_str() {
            "journal_move" => {
                let dest = Path::new(&entry.dest_path);
                if orig.exists() {
                    let msg = format!(
                        "Conflict: '{}' already exists. Refusing to overwrite.",
                        entry.original_path
                    );
                    let _ = self.update_status(id, "FAILED", &msg);
                    return Err(UndoError::Conflict(msg));
                }
                if !dest.exists() {
                    let msg = format!("Destination file '{}' no longer exists.", entry.dest_path);
                    let _ = self.update_status(id, "NOT_RECOVERABLE", &msg);
                    return Err(UndoError::NotRecoverable(msg));
                }
                if let Some(parent) = orig.parent() {
                    let _ = fs::create_dir_all(parent);
                }
                if let Err(err) = fs::rename(dest, orig) {
                    let msg = format!("Move undo failed: {err}");
                    let _ = self.update_status(id, "FAILED", &msg);
                    return Err(UndoError::Io(msg));
                }
                self.update_status(id, "UNDONE", "File restored to original path.")
                    .map_err(UndoError::Io)
            }
            "backup_copy" => {
                let backup = Path::new(&entry.backup_path);
                if !backup.exists() {
                    let msg = format!("Backup '{}' is missing.", entry.backup_path);
                    let _ = self.update_status(id, "NOT_RECOVERABLE", &msg);
                    return Err(UndoError::NotRecoverable(msg));
                }
                if orig.exists() {
                    let msg = format!(
                        "Conflict: '{}' already exists. Refusing to overwrite during restore.",
                        entry.original_path
                    );
                    let _ = self.update_status(id, "FAILED", &msg);
                    return Err(UndoError::Conflict(msg));
                }
                if let Some(parent) = orig.parent() {
                    let _ = fs::create_dir_all(parent);
                }
                if let Err(err) = fs::copy(backup, orig) {
                    let msg = format!("Backup restore failed: {err}");
                    let _ = self.update_status(id, "FAILED", &msg);
                    return Err(UndoError::Io(msg));
                }
                self.update_status(id, "UNDONE", "File restored from verified backup copy.")
                    .map_err(UndoError::Io)
            }
            other => {
                let msg = format!("Recovery method '{other}' requires manual OS restore.");
                let _ = self.update_status(id, "NOT_RECOVERABLE", &msg);
                Err(UndoError::NotRecoverable(msg))
            }
        }
    }
}

pub type SharedRecoveryStore = Arc<RecoveryStore>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn move_undo_restores_file_and_refuses_overwrite_conflict() {
        let dir = std::env::temp_dir().join(format!("nexus_rec_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let orig = dir.join("report.txt");
        let dest = dir.join("moved_report.txt");
        fs::write(&orig, b"important data").unwrap();

        let store = RecoveryStore::open_in_memory().unwrap();
        let entry = store
            .prepare_entry(
                "move",
                orig.to_str().unwrap(),
                dest.to_str().unwrap(),
                "journal_move",
                "",
                "Organize move",
            )
            .unwrap();
        assert_eq!(entry.status, "PREPARED");
        assert!(!entry.fingerprint.is_empty());

        store.update_status(entry.id, "EXECUTING", "").unwrap();
        fs::rename(&orig, &dest).unwrap();
        store.update_status(entry.id, "COMPLETED", "Moved ok").unwrap();

        // Simulate conflict: a NEW file appears at `orig`
        fs::write(&orig, b"newer unrelated file").unwrap();
        let err = store.undo_entry(entry.id).unwrap_err();
        assert!(matches!(err, UndoError::Conflict(_)));
        assert_eq!(fs::read_to_string(&orig).unwrap(), "newer unrelated file");

        // Remove conflict and undo cleanly
        fs::remove_file(&orig).unwrap();
        let undone = store.undo_entry(entry.id).unwrap();
        assert_eq!(undone.status, "UNDONE");
        assert_eq!(fs::read_to_string(&orig).unwrap(), "important data");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn permanent_delete_is_honestly_marked_not_recoverable() {
        let store = RecoveryStore::open_in_memory().unwrap();
        let entry = store
            .prepare_entry("delete", "C:\\temp\\gone.txt", "", "none", "", "Permanent delete")
            .unwrap();
        assert_eq!(entry.status, "NOT_RECOVERABLE");
        assert!(matches!(
            store.undo_entry(entry.id),
            Err(UndoError::NotRecoverable(_))
        ));
    }
}
