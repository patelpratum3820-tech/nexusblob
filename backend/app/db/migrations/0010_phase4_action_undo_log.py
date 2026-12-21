"""Migration 0010: Safe transactional File Organizer 24h Undo Log (Phase 4A)."""
import sqlite3

VERSION = 10
DESCRIPTION = "Add action_undo_log table for transactional Preview->Stage->Commit->Undo file operations"


def upgrade(cursor: sqlite3.Cursor) -> None:
    cursor.execute("""
    CREATE TABLE IF NOT EXISTS action_undo_log (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        batch_id TEXT NOT NULL,
        batch_label TEXT NOT NULL,
        folder_key TEXT NOT NULL,
        source_path TEXT NOT NULL,
        dest_path TEXT NOT NULL,
        file_size INTEGER NOT NULL,
        file_mtime REAL NOT NULL,
        status TEXT NOT NULL DEFAULT 'committed' CHECK(status IN ('committed', 'undone', 'expired')),
        created_at TIMESTAMP DEFAULT CURRENT_TIMESTAMP,
        expires_at TIMESTAMP NOT NULL
    );
    """)

    cursor.execute(
        "CREATE INDEX IF NOT EXISTS idx_action_undo_batch "
        "ON action_undo_log(batch_id, id DESC);"
    )
    cursor.execute(
        "CREATE INDEX IF NOT EXISTS idx_action_undo_status "
        "ON action_undo_log(status, expires_at);"
    )
