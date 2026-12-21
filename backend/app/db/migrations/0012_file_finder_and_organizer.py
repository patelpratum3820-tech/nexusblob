"""Migration 0012: Enabled Folders & Opt-In FTS5 File Content Index (Master Plan Batch 3)."""
import sqlite3

VERSION = 12
DESCRIPTION = "Add enabled_folders, file_content_index, and file_content_fts for local File Finder"


def upgrade(cursor: sqlite3.Cursor) -> None:
    cursor.execute("""
    CREATE TABLE IF NOT EXISTS enabled_folders (
        id TEXT PRIMARY KEY,
        folder_key TEXT NOT NULL UNIQUE,
        display_name TEXT NOT NULL,
        folder_path TEXT NOT NULL,
        is_preset INTEGER NOT NULL DEFAULT 0 CHECK(is_preset IN (0, 1)),
        enabled INTEGER NOT NULL DEFAULT 1 CHECK(enabled IN (0, 1)),
        content_index_enabled INTEGER NOT NULL DEFAULT 0 CHECK(content_index_enabled IN (0, 1)),
        last_indexed_at TIMESTAMP,
        created_at TIMESTAMP DEFAULT CURRENT_TIMESTAMP
    );
    """)

    cursor.execute("""
    CREATE TABLE IF NOT EXISTS file_content_index (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        folder_id TEXT NOT NULL,
        file_path TEXT NOT NULL UNIQUE,
        filename TEXT NOT NULL,
        extension TEXT NOT NULL DEFAULT '',
        file_size INTEGER NOT NULL DEFAULT 0,
        modified_at REAL NOT NULL DEFAULT 0.0,
        content_text TEXT NOT NULL DEFAULT '',
        indexed_at TIMESTAMP DEFAULT CURRENT_TIMESTAMP,
        FOREIGN KEY(folder_id) REFERENCES enabled_folders(id) ON DELETE CASCADE
    );
    """)

    cursor.execute("""
    CREATE VIRTUAL TABLE IF NOT EXISTS file_content_fts USING fts5(
        filename,
        content_text,
        content='file_content_index',
        content_rowid='id',
        tokenize='unicode61'
    );
    """)

    cursor.execute("""
    CREATE TRIGGER IF NOT EXISTS file_content_index_ai AFTER INSERT ON file_content_index BEGIN
        INSERT INTO file_content_fts(rowid, filename, content_text)
        VALUES (new.id, new.filename, new.content_text);
    END;
    """)

    cursor.execute("""
    CREATE TRIGGER IF NOT EXISTS file_content_index_ad AFTER DELETE ON file_content_index BEGIN
        INSERT INTO file_content_fts(file_content_fts, rowid, filename, content_text)
        VALUES ('delete', old.id, old.filename, old.content_text);
    END;
    """)

    cursor.execute("""
    CREATE TRIGGER IF NOT EXISTS file_content_index_au AFTER UPDATE ON file_content_index BEGIN
        INSERT INTO file_content_fts(file_content_fts, rowid, filename, content_text)
        VALUES ('delete', old.id, old.filename, old.content_text);
        INSERT INTO file_content_fts(rowid, filename, content_text)
        VALUES (new.id, new.filename, new.content_text);
    END;
    """)

    cursor.execute(
        "CREATE INDEX IF NOT EXISTS idx_file_content_folder ON file_content_index(folder_id);"
    )
