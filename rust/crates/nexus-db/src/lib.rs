//! NexusBlob SQLite WAL persistence layer (Stage R2).
//!
//! Uses `rusqlite` with `bundled` + `backup` features behind a single-writer
//! mutex guard so all writes are strictly serialized while honoring WAL mode,
//! foreign keys, online backups, and `PRAGMA user_version`.

pub use rusqlite;
use rusqlite::{backup::Backup, params, Connection, OptionalExtension};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Integrity check summary returned by [`NexusDb::verify_integrity`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IntegrityReport {
    pub integrity_ok: bool,
    pub integrity_message: String,
    pub foreign_key_violations: usize,
}

/// Thread-safe single-writer SQLite WAL handle compatible with existing `nexus.db`.
#[derive(Clone)]
pub struct NexusDb {
    path: PathBuf,
    conn: Arc<Mutex<Connection>>,
}

impl NexusDb {
    /// Open (or create) a SQLite database with NEXUS WAL pragmas enabled.
    pub fn open(path: impl AsRef<Path>) -> Result<Self, rusqlite::Error> {
        let db_path = path.as_ref().to_path_buf();
        if let Some(parent) = db_path.parent() {
            if !parent.as_os_str().is_empty() {
                let _ = fs::create_dir_all(parent);
            }
        }
        let conn = Connection::open(&db_path)?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        conn.busy_timeout(Duration::from_millis(5000))?;

        Ok(Self {
            path: db_path,
            conn: Arc::new(Mutex::new(conn)),
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Ensure the minimal `system_settings` table exists (non-destructive).
    pub fn ensure_settings_table(&self) -> Result<(), rusqlite::Error> {
        let conn = self.conn.lock().expect("SQLite mutex poisoned");
        conn.execute(
            "CREATE TABLE IF NOT EXISTS system_settings (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL,
                updated_at TEXT DEFAULT CURRENT_TIMESTAMP
            )",
            [],
        )?;
        Ok(())
    }

    /// Read current `PRAGMA user_version` schema revision.
    pub fn user_version(&self) -> Result<i64, rusqlite::Error> {
        let conn = self.conn.lock().expect("SQLite mutex poisoned");
        conn.query_row("PRAGMA user_version;", [], |row| row.get(0))
    }

    /// Read a setting value from `system_settings`.
    pub fn get_setting(&self, key: &str) -> Result<Option<String>, rusqlite::Error> {
        let conn = self.conn.lock().expect("SQLite mutex poisoned");
        conn.query_row(
            "SELECT value FROM system_settings WHERE key = ?1",
            params![key],
            |row| row.get(0),
        )
        .optional()
    }

    /// Persist a setting value using an atomic upsert.
    pub fn set_setting(&self, key: &str, value: &str) -> Result<(), rusqlite::Error> {
        let conn = self.conn.lock().expect("SQLite mutex poisoned");
        conn.execute(
            "INSERT INTO system_settings (key, value, updated_at)
             VALUES (?1, ?2, CURRENT_TIMESTAMP)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = CURRENT_TIMESTAMP",
            params![key, value],
        )?;
        Ok(())
    }

    /// Verify SQLite structural integrity and foreign-key constraints.
    pub fn verify_integrity(&self) -> Result<IntegrityReport, rusqlite::Error> {
        let conn = self.conn.lock().expect("SQLite mutex poisoned");
        let integrity_message: String =
            conn.query_row("PRAGMA integrity_check;", [], |row| row.get(0))?;
        let mut stmt = conn.prepare("PRAGMA foreign_key_check;")?;
        let fk_rows = stmt.query_map([], |_row| Ok(()))?;
        let mut foreign_key_violations = 0usize;
        for row in fk_rows {
            row?;
            foreign_key_violations += 1;
        }
        Ok(IntegrityReport {
            integrity_ok: integrity_message == "ok" && foreign_key_violations == 0,
            integrity_message,
            foreign_key_violations,
        })
    }

    /// Create a WAL-consistent online backup copy of the active database.
    pub fn backup_to(&self, dest_path: impl AsRef<Path>) -> Result<(), rusqlite::Error> {
        let dest = dest_path.as_ref();
        if let Some(parent) = dest.parent() {
            if !parent.as_os_str().is_empty() {
                let _ = fs::create_dir_all(parent);
            }
        }
        let src_conn = self.conn.lock().expect("SQLite mutex poisoned");
        let mut dst_conn = Connection::open(dest)?;
        let backup = Backup::new(&src_conn, &mut dst_conn)?;
        backup.run_to_completion(64, Duration::from_millis(5), None)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_db_path(label: &str) -> PathBuf {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!("nexus-r2-{label}-{stamp}.db"))
    }

    #[test]
    fn wal_settings_integrity_and_online_backup_work_on_temp_db() {
        let src = temp_db_path("src");
        let bak = temp_db_path("bak");

        let db = NexusDb::open(&src).expect("open temp db");
        db.ensure_settings_table().expect("settings table");
        assert_eq!(db.get_setting("missing").unwrap(), None);

        db.set_setting("max_cpu_percent", "80").unwrap();
        db.set_setting("min_ram_limit_gb", "2.0").unwrap();
        db.set_setting("max_cpu_percent", "75").unwrap();

        assert_eq!(db.get_setting("max_cpu_percent").unwrap().as_deref(), Some("75"));
        assert_eq!(db.get_setting("min_ram_limit_gb").unwrap().as_deref(), Some("2.0"));
        assert_eq!(db.user_version().unwrap(), 0);

        let report = db.verify_integrity().unwrap();
        assert!(report.integrity_ok);
        assert_eq!(report.foreign_key_violations, 0);

        db.backup_to(&bak).expect("online backup");
        let bak_db = NexusDb::open(&bak).expect("open backup");
        assert_eq!(
            bak_db.get_setting("max_cpu_percent").unwrap().as_deref(),
            Some("75")
        );

        drop(bak_db);
        drop(db);
        for p in [&src, &bak] {
            let _ = fs::remove_file(p);
            let _ = fs::remove_file(format!("{}-wal", p.display()));
            let _ = fs::remove_file(format!("{}-shm", p.display()));
        }
    }
}
