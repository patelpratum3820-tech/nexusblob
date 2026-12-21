"""Migration 0011: Unified Activity Timeline with per-action Undo tracking (Master Plan Batch 1)."""
import sqlite3

VERSION = 11
DESCRIPTION = "Add bounded activity_timeline table with undoable/can't-undo status and per-action undo metadata"


def upgrade(cursor: sqlite3.Cursor) -> None:
    cursor.execute("""
    CREATE TABLE IF NOT EXISTS activity_timeline (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        event_type TEXT NOT NULL,
        action TEXT NOT NULL,
        target TEXT NOT NULL,
        result TEXT NOT NULL,
        undoable INTEGER NOT NULL DEFAULT 0 CHECK(undoable IN (0, 1)),
        undo_kind TEXT,
        undo_ref TEXT,
        undo_status TEXT NOT NULL DEFAULT 'none' CHECK(undo_status IN ('none', 'undoable', 'undone', 'expired')),
        created_at TIMESTAMP DEFAULT CURRENT_TIMESTAMP
    );
    """)
    cursor.execute(
        "CREATE INDEX IF NOT EXISTS idx_activity_timeline_created "
        "ON activity_timeline(id DESC);"
    )
    cursor.execute(
        "CREATE INDEX IF NOT EXISTS idx_activity_timeline_undo_ref "
        "ON activity_timeline(undo_kind, undo_ref);"
    )
