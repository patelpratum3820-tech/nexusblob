"""
SQLite Database manager with WAL mode and transaction safety for NEXUS.
"""
import os
import sqlite3
from pathlib import Path
from typing import Any, Dict, Generator, Optional
from contextlib import contextmanager
from app.core.config import SQLITE_DB_PATH
from app.db.migrator import (
    create_db_backup,
    prune_resource_logs as _prune_resource_logs,
    run_migrations,
    verify_db_integrity as _verify_db_integrity,
)


def get_db_path() -> Path:
    """Resolve the active SQLite database path dynamically at connection time."""
    override = os.environ.get("NEXUS_DB_PATH", "").strip()
    if override:
        return Path(override)
    return SQLITE_DB_PATH


def get_db_connection() -> sqlite3.Connection:
    db_path = get_db_path()
    db_path.parent.mkdir(parents=True, exist_ok=True)
    conn = sqlite3.connect(str(db_path), check_same_thread=False)
    try:
        conn.row_factory = sqlite3.Row
        # Enable WAL mode for high concurrency and resilience on SSD
        conn.execute("PRAGMA journal_mode = WAL;")
        conn.execute("PRAGMA foreign_keys = ON;")
        conn.execute("PRAGMA synchronous = NORMAL;")
        return conn
    except Exception:
        conn.close()
        raise


@contextmanager
def get_db_cursor() -> Generator[sqlite3.Cursor, None, None]:
    conn = get_db_connection()
    cursor = conn.cursor()
    try:
        yield cursor
        conn.commit()
    except Exception:
        conn.rollback()
        raise
    finally:
        cursor.close()
        conn.close()


def init_db() -> Dict[str, Any]:
    """Initialize and upgrade SQLite schema via numbered PRAGMA user_version migrations."""
    return run_migrations(get_db_path())


def verify_db_integrity() -> Dict[str, Any]:
    """Verify integrity and foreign-key consistency of the active SQLite database."""
    return _verify_db_integrity(get_db_path())


def backup_active_db(tag: str = "manual") -> Optional[Path]:
    """Create a WAL-consistent backup copy of the active SQLite database."""
    return create_db_backup(get_db_path(), tag=tag)


def prune_resource_logs(max_rows: int = 2000) -> int:
    """Enforce bounded retention on resource_logs in the active database."""
    return _prune_resource_logs(get_db_path(), max_rows=max_rows)


def get_setting(key: str, default: str = None) -> str:
    """Retrieve a persistent setting by key."""
    try:
        with get_db_cursor() as cursor:
            cursor.execute("SELECT value FROM system_settings WHERE key = ?", (key,))
            row = cursor.fetchone()
            if row:
                return row["value"]
    except Exception:
        pass
    return default


def set_setting(key: str, value: str) -> bool:
    """Persist or update a setting by key."""
    try:
        with get_db_cursor() as cursor:
            cursor.execute("""
            INSERT INTO system_settings (key, value, updated_at)
            VALUES (?, ?, CURRENT_TIMESTAMP)
            ON CONFLICT(key) DO UPDATE SET
                value = excluded.value,
                updated_at = CURRENT_TIMESTAMP
            """, (key, str(value)))
            return True
    except Exception:
        return False


RECOVERY_UPSTREAM_SETTING_KEY = "coordinator_active_upstream_json"


def read_recovery_record_strict() -> Optional[Dict[str, Any]]:
    """
    Strictly read persisted upstream recovery marker without swallowing SQLite or JSON errors.
    Raises RuntimeError/sqlite3.Error on any failure so startup recovery can fail closed.
    """
    import json

    with get_db_cursor() as cursor:
        cursor.execute(
            "SELECT value FROM system_settings WHERE key = ?",
            (RECOVERY_UPSTREAM_SETTING_KEY,),
        )
        row = cursor.fetchone()
    if not row or row["value"] is None or str(row["value"]).strip() == "":
        return None
    parsed = json.loads(str(row["value"]))
    if not isinstance(parsed, dict):
        raise ValueError("Corrupt upstream recovery record: expected JSON object.")
    return parsed


def write_recovery_record_strict(record: Dict[str, Any]) -> None:
    """
    Durably persist upstream recovery state using synchronous WAL transaction commit.
    Raises on any SQLite failure so caller aborts before transmitting upstream inference.
    """
    import json

    payload = json.dumps(record, separators=(",", ":"))
    conn = get_db_connection()
    cursor = conn.cursor()
    try:
        conn.execute("PRAGMA synchronous = FULL;")
        cursor.execute(
            """
            INSERT INTO system_settings (key, value, updated_at)
            VALUES (?, ?, CURRENT_TIMESTAMP)
            ON CONFLICT(key) DO UPDATE SET
                value = excluded.value,
                updated_at = CURRENT_TIMESTAMP
            """,
            (RECOVERY_UPSTREAM_SETTING_KEY, payload),
        )
        conn.commit()
    except Exception:
        conn.rollback()
        raise
    finally:
        cursor.close()
        conn.close()


def clear_recovery_record_strict() -> None:
    """Durably remove upstream recovery state strictly after verified completion/cancellation."""
    conn = get_db_connection()
    cursor = conn.cursor()
    try:
        conn.execute("PRAGMA synchronous = FULL;")
        cursor.execute(
            "DELETE FROM system_settings WHERE key = ?",
            (RECOVERY_UPSTREAM_SETTING_KEY,),
        )
        conn.commit()
    except Exception:
        conn.rollback()
        raise
    finally:
        cursor.close()
        conn.close()
