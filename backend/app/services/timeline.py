"""
Unified Activity Timeline & Per-Action Undo Service (Master Plan Batch 1).

Rules:
- Records safe, secret-redacted summary fields (time, action, target, result).
- Marks every event clearly as 'Undoable' or 'Can't undo' (plus 'Undone' / 'Expired').
- Dispatches Undo per action type (`file_batch`, `memory_create`, `allowlist_custom`).
- Enforces bounded retention (`MAX_TIMELINE_ROWS = 500`).
"""
from typing import Any, Dict, List, Optional

from app.core.scrubber import redact_secrets
from app.db.database import get_db_cursor

MAX_TIMELINE_ROWS = 500


def record_timeline_event(
    event_type: str,
    action: str,
    target: str,
    result: str,
    undoable: bool = False,
    undo_kind: Optional[str] = None,
    undo_ref: Optional[str] = None,
) -> Optional[Dict[str, Any]]:
    """Persist one redacted activity timeline entry and enforce bounded retention."""
    safe_event_type = (event_type or "action").strip()[:60]
    safe_action = (action or "action").strip()[:60]
    safe_target = redact_secrets(target).strip()[:220]
    safe_result = redact_secrets(result).strip()[:240]
    is_undoable = bool(undoable and undo_kind and undo_ref)
    status = "undoable" if is_undoable else "none"

    try:
        with get_db_cursor() as cursor:
            cursor.execute(
                """
                INSERT INTO activity_timeline
                (event_type, action, target, result, undoable, undo_kind, undo_ref, undo_status)
                VALUES (?, ?, ?, ?, ?, ?, ?, ?)
                """,
                (
                    safe_event_type,
                    safe_action,
                    safe_target,
                    safe_result,
                    1 if is_undoable else 0,
                    undo_kind[:60] if undo_kind else None,
                    str(undo_ref)[:160] if undo_ref is not None else None,
                    status,
                ),
            )
            new_id = cursor.lastrowid
            cursor.execute(
                "DELETE FROM activity_timeline WHERE id NOT IN "
                "(SELECT id FROM activity_timeline ORDER BY id DESC LIMIT ?)",
                (MAX_TIMELINE_ROWS,),
            )
            cursor.execute(
                """
                SELECT id, event_type, action, target, result, undoable, undo_kind, undo_ref, undo_status, created_at
                FROM activity_timeline WHERE id = ?
                """,
                (new_id,),
            )
            row = cursor.fetchone()
        return _format_timeline_row(dict(row)) if row else None
    except Exception:
        return None


def mark_timeline_undone(undo_kind: str, undo_ref: str) -> None:
    """Sync timeline row status when an underlying resource is undone via another path."""
    if not undo_kind or not undo_ref:
        return
    try:
        with get_db_cursor() as cursor:
            cursor.execute(
                """
                UPDATE activity_timeline
                SET undo_status = 'undone'
                WHERE undo_kind = ? AND undo_ref = ? AND undo_status = 'undoable'
                """,
                (undo_kind, str(undo_ref)),
            )
    except Exception:
        pass


def _format_timeline_row(row: Dict[str, Any], expired_batches: Optional[set[str]] = None) -> Dict[str, Any]:
    undo_status = row.get("undo_status") or "none"
    undoable_flag = bool(row.get("undoable"))
    undo_kind = row.get("undo_kind")
    undo_ref = row.get("undo_ref")

    if undo_kind == "file_batch" and undo_ref and expired_batches is not None:
        if undo_status == "undoable" and undo_ref in expired_batches:
            undo_status = "expired"

    can_undo = undoable_flag and undo_status == "undoable"
    if undo_status == "undone":
        undo_label = "Undone"
    elif undo_status == "expired":
        undo_label = "Expired"
    elif can_undo:
        undo_label = "Undoable"
    else:
        undo_label = "Can't undo"

    return {
        "id": row["id"],
        "event_type": row["event_type"],
        "action": row["action"],
        "target": row["target"],
        "result": row["result"],
        "undoable": can_undo,
        "undo_label": undo_label,
        "undo_kind": undo_kind,
        "undo_ref": undo_ref,
        "undo_status": undo_status,
        "created_at": row["created_at"],
    }


def list_timeline_events(limit: int = 100) -> List[Dict[str, Any]]:
    """Return recent unified activity timeline entries with live Undoable / Can't undo flags."""
    safe_limit = max(1, min(int(limit), MAX_TIMELINE_ROWS))
    with get_db_cursor() as cursor:
        cursor.execute(
            """
            SELECT id, event_type, action, target, result, undoable, undo_kind, undo_ref, undo_status, created_at
            FROM activity_timeline
            ORDER BY id DESC
            LIMIT ?
            """,
            (safe_limit,),
        )
        rows = [dict(r) for r in cursor.fetchall()]

        batch_refs = [
            r["undo_ref"]
            for r in rows
            if r.get("undo_kind") == "file_batch" and r.get("undo_ref") and r.get("undo_status") == "undoable"
        ]
        expired_batches: set[str] = set()
        if batch_refs:
            placeholders = ",".join("?" for _ in batch_refs)
            cursor.execute(
                f"""
                SELECT batch_id,
                       SUM(CASE WHEN status = 'committed' AND expires_at > datetime('now') THEN 1 ELSE 0 END) AS active_cnt,
                       SUM(CASE WHEN status = 'undone' THEN 1 ELSE 0 END) AS undone_cnt
                FROM action_undo_log
                WHERE batch_id IN ({placeholders})
                GROUP BY batch_id
                """,
                tuple(batch_refs),
            )
            batch_state = {r["batch_id"]: r for r in cursor.fetchall()}
            for b_id in batch_refs:
                st = batch_state.get(b_id)
                if not st or (st["active_cnt"] == 0 and st["undone_cnt"] == 0):
                    expired_batches.add(b_id)

    return [_format_timeline_row(r, expired_batches=expired_batches) for r in rows]


def undo_timeline_event(event_id: int) -> Dict[str, Any]:
    """Execute per-action Undo for a timeline entry if eligible, updating status cleanly."""
    with get_db_cursor() as cursor:
        cursor.execute(
            """
            SELECT id, event_type, action, target, result, undoable, undo_kind, undo_ref, undo_status, created_at
            FROM activity_timeline
            WHERE id = ?
            """,
            (int(event_id),),
        )
        row = cursor.fetchone()
        if not row:
            raise KeyError("Timeline event not found.")
        entry = dict(row)

    if not entry.get("undoable"):
        raise ValueError("This action is marked \"Can't undo\" and cannot be reverted automatically.")
    if entry.get("undo_status") == "undone":
        raise ValueError("This action has already been undone.")
    if entry.get("undo_status") == "expired":
        raise ValueError("The undo window for this action has expired.")

    undo_kind = entry.get("undo_kind")
    undo_ref = entry.get("undo_ref") or ""

    if undo_kind == "file_batch":
        from app.services.desktop_agent.organizer import undo_organize_batch

        res = undo_organize_batch(batch_id=undo_ref)
        with get_db_cursor() as cursor:
            cursor.execute(
                "UPDATE activity_timeline SET undo_status = 'undone' WHERE id = ?",
                (int(event_id),),
            )
        return {
            "undone": bool(res.get("undone")),
            "event_id": int(event_id),
            "undo_kind": undo_kind,
            "reply": res.get("reply") or "Restored organized files.",
            "detail": res,
        }

    if undo_kind == "memory_create":
        from app.services.memory import MemoryService

        deleted = MemoryService().delete_memory(undo_ref)
        with get_db_cursor() as cursor:
            cursor.execute(
                "UPDATE activity_timeline SET undo_status = 'undone' WHERE id = ?",
                (int(event_id),),
            )
        reply = (
            f"Undid saved memory '{entry['target']}'."
            if deleted
            else f"Memory '{entry['target']}' was already removed."
        )
        record_timeline_event(
            event_type="undo_action",
            action="undo_memory",
            target=entry["target"],
            result=reply,
            undoable=False,
        )
        return {
            "undone": True,
            "event_id": int(event_id),
            "undo_kind": undo_kind,
            "reply": reply,
        }

    if undo_kind == "allowlist_custom":
        from app.services.actions import delete_custom_allowlist_app

        removed = delete_custom_allowlist_app(undo_ref)
        with get_db_cursor() as cursor:
            cursor.execute(
                "UPDATE activity_timeline SET undo_status = 'undone' WHERE id = ?",
                (int(event_id),),
            )
        reply = (
            f"Removed custom app '{entry['target']}' from allowlist."
            if removed
            else f"Custom app '{entry['target']}' was already removed."
        )
        record_timeline_event(
            event_type="undo_action",
            action="undo_allowlist",
            target=entry["target"],
            result=reply,
            undoable=False,
        )
        return {
            "undone": True,
            "event_id": int(event_id),
            "undo_kind": undo_kind,
            "reply": reply,
        }

    raise ValueError(f"Unsupported undo type: {undo_kind}")
