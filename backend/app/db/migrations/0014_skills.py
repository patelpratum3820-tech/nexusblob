"""Migration 0014: Declarative Versioned Skills Table (Master Plan Batch 9)."""
import sqlite3

VERSION = 14
DESCRIPTION = "Add installed_skills table for declarative versioned skill manifests"


def upgrade(cursor: sqlite3.Cursor) -> None:
    cursor.execute("""
    CREATE TABLE IF NOT EXISTS installed_skills (
        id TEXT PRIMARY KEY,
        skill_name TEXT NOT NULL UNIQUE,
        version TEXT NOT NULL,
        schema_version INTEGER NOT NULL DEFAULT 1,
        display_name TEXT NOT NULL,
        description TEXT NOT NULL DEFAULT '',
        author TEXT NOT NULL DEFAULT 'local',
        permissions_json TEXT NOT NULL,
        manifest_json TEXT NOT NULL,
        enabled INTEGER NOT NULL DEFAULT 1 CHECK(enabled IN (0, 1)),
        trust_level TEXT NOT NULL DEFAULT 'declarative_verified',
        installed_at TIMESTAMP DEFAULT CURRENT_TIMESTAMP,
        updated_at TIMESTAMP DEFAULT CURRENT_TIMESTAMP
    );
    """)

    cursor.execute(
        "CREATE INDEX IF NOT EXISTS idx_installed_skills_enabled ON installed_skills(enabled);"
    )
