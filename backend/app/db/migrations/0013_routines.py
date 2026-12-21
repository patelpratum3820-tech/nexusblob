"""Migration 0013: Saved One-Click Routines derived from Timeline (Master Plan Batch 8)."""
import sqlite3

VERSION = 13
DESCRIPTION = "Add saved_routines table for timeline-suggested, user-approved one-click routines"


def upgrade(cursor: sqlite3.Cursor) -> None:
    cursor.execute("""
    CREATE TABLE IF NOT EXISTS saved_routines (
        id TEXT PRIMARY KEY,
        name TEXT NOT NULL,
        pattern_key TEXT NOT NULL UNIQUE,
        time_bucket TEXT NOT NULL DEFAULT 'anytime',
        steps_json TEXT NOT NULL,
        status TEXT NOT NULL DEFAULT 'approved' CHECK(status IN ('suggested', 'approved', 'dismissed')),
        run_count INTEGER NOT NULL DEFAULT 0,
        last_run_at TIMESTAMP,
        created_at TIMESTAMP DEFAULT CURRENT_TIMESTAMP
    );
    """)

    cursor.execute(
        "CREATE INDEX IF NOT EXISTS idx_saved_routines_status ON saved_routines(status);"
    )
