"""Migration 0015: Tailscale-Only Remote Access, Per-Device Tokens, Pairing, Approvals & Audit (Batch 10)."""
import sqlite3

VERSION = 15
DESCRIPTION = "Add remote_devices, remote_pairing_codes, remote_approvals, and remote_audit_log"


def upgrade(cursor: sqlite3.Cursor) -> None:
    cursor.execute("""
    CREATE TABLE IF NOT EXISTS remote_devices (
        id TEXT PRIMARY KEY,
        device_name TEXT NOT NULL,
        token_hash TEXT NOT NULL UNIQUE,
        token_prefix TEXT NOT NULL,
        revoked INTEGER NOT NULL DEFAULT 0 CHECK(revoked IN (0, 1)),
        last_seen_at TIMESTAMP,
        created_at TIMESTAMP DEFAULT CURRENT_TIMESTAMP
    );
    """)

    cursor.execute("""
    CREATE TABLE IF NOT EXISTS remote_pairing_codes (
        id TEXT PRIMARY KEY,
        code_hash TEXT NOT NULL UNIQUE,
        expires_at TIMESTAMP NOT NULL,
        used INTEGER NOT NULL DEFAULT 0 CHECK(used IN (0, 1)),
        created_at TIMESTAMP DEFAULT CURRENT_TIMESTAMP
    );
    """)

    cursor.execute("""
    CREATE TABLE IF NOT EXISTS remote_approvals (
        id TEXT PRIMARY KEY,
        action_kind TEXT NOT NULL,
        title TEXT NOT NULL,
        detail TEXT NOT NULL DEFAULT '',
        payload_json TEXT NOT NULL DEFAULT '{}',
        status TEXT NOT NULL DEFAULT 'pending' CHECK(status IN ('pending', 'approved', 'denied')),
        requested_by TEXT NOT NULL DEFAULT 'local',
        resolved_by TEXT,
        resolved_at TIMESTAMP,
        created_at TIMESTAMP DEFAULT CURRENT_TIMESTAMP
    );
    """)

    cursor.execute("""
    CREATE TABLE IF NOT EXISTS remote_audit_log (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        device_id TEXT,
        client_ip TEXT NOT NULL DEFAULT '',
        endpoint TEXT NOT NULL,
        outcome TEXT NOT NULL,
        detail TEXT NOT NULL DEFAULT '',
        created_at TIMESTAMP DEFAULT CURRENT_TIMESTAMP
    );
    """)

    cursor.execute(
        "CREATE INDEX IF NOT EXISTS idx_remote_audit_created ON remote_audit_log(created_at DESC);"
    )
    cursor.execute(
        "CREATE INDEX IF NOT EXISTS idx_remote_approvals_status ON remote_approvals(status);"
    )
