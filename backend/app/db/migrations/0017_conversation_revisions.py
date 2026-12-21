"""Migration 0017: Conversation Message Revisions, Branching, and Context Metadata (Batch 6B)."""
import sqlite3

VERSION = 17
DESCRIPTION = "Add conversation_branches table and revision/branch/invalidation columns on messages"


def _existing_columns(cursor: sqlite3.Cursor, table: str) -> set[str]:
    cursor.execute(f"PRAGMA table_info({table});")
    return {str(row[1]) for row in cursor.fetchall()}


def _add_column_if_missing(cursor: sqlite3.Cursor, table: str, column: str, ddl: str) -> None:
    if column not in _existing_columns(cursor, table):
        cursor.execute(f"ALTER TABLE {table} ADD COLUMN {ddl};")


def upgrade(cursor: sqlite3.Cursor) -> None:
    _add_column_if_missing(cursor, "conversations", "active_branch_id", "active_branch_id TEXT NOT NULL DEFAULT 'main'")

    _add_column_if_missing(cursor, "messages", "branch_id", "branch_id TEXT NOT NULL DEFAULT 'main'")
    _add_column_if_missing(cursor, "messages", "parent_message_id", "parent_message_id INTEGER")
    _add_column_if_missing(cursor, "messages", "revision_number", "revision_number INTEGER NOT NULL DEFAULT 1")
    _add_column_if_missing(cursor, "messages", "edited_from_message_id", "edited_from_message_id INTEGER")
    _add_column_if_missing(cursor, "messages", "superseded_by_branch_id", "superseded_by_branch_id TEXT")
    _add_column_if_missing(cursor, "messages", "is_active", "is_active INTEGER NOT NULL DEFAULT 1")
    _add_column_if_missing(cursor, "messages", "status", "status TEXT NOT NULL DEFAULT 'completed'")
    _add_column_if_missing(cursor, "messages", "context_meta_json", "context_meta_json TEXT")
    _add_column_if_missing(cursor, "messages", "updated_at", "updated_at TIMESTAMP")

    cursor.execute("""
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
    """)

    cursor.execute(
        "CREATE INDEX IF NOT EXISTS idx_messages_conv_branch_active "
        "ON messages(conversation_id, branch_id, is_active, id);"
    )
    cursor.execute(
        "CREATE INDEX IF NOT EXISTS idx_branches_conv_rev "
        "ON conversation_branches(conversation_id, revision_index, created_at);"
    )

    cursor.execute("""
    INSERT OR IGNORE INTO conversation_branches (id, conversation_id, label, revision_index)
    SELECT 'main', id, 'Main', 1 FROM conversations;
    """)
