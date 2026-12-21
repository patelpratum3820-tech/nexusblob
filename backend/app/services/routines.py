"""
One-Click Routines Service (Master Plan Batch 8).

Guarantees:
- Pattern suggestions are derived STRICTLY from NEXUS's own `activity_timeline` table
  (never browser history, emails, or external telemetry).
- Every routine step is validated against the allowlisted Level 2 actions (`open_app`,
  `open_folder`, `open_url`) at both save time and run time.
- Zero automatic scheduled execution: routines run ONLY when explicitly clicked and approved.
"""
from __future__ import annotations

from collections import defaultdict
from datetime import datetime
import json
from typing import Any, Dict, List, Optional, Tuple
import uuid

from app.db.database import get_db_cursor
from app.services.actions import (
    ALLOWED_FOLDERS,
    _execute_validated_steps,
    _get_effective_app_catalog,
    _validate_open_url,
)
from app.services.timeline import record_timeline_event

ALLOWED_TIME_BUCKETS = ("morning", "afternoon", "evening", "night", "anytime")


def time_bucket_for_timestamp(ts_str: str) -> Tuple[str, str]:
    """Return `(calendar_date, time_bucket)` from SQLite CURRENT_TIMESTAMP/ISO string."""
    raw = (ts_str or "").strip()
    dt: Optional[datetime] = None
    for fmt in ("%Y-%m-%d %H:%M:%S", "%Y-%m-%dT%H:%M:%SZ", "%Y-%m-%dT%H:%M:%S"):
        try:
            dt = datetime.strptime(raw[:19], fmt)
            break
        except ValueError:
            continue
    if dt is None:
        return ("unknown", "anytime")

    day = dt.strftime("%Y-%m-%d")
    hr = dt.hour
    if 5 <= hr <= 11:
        bucket = "morning"
    elif 12 <= hr <= 16:
        bucket = "afternoon"
    elif 17 <= hr <= 21:
        bucket = "evening"
    else:
        bucket = "night"
    return day, bucket


def validate_routine_steps(raw_steps: List[Dict[str, Any]]) -> List[Dict[str, str]]:
    """Validate and canonicalize routine steps against the Level 2 allowlist."""
    if not isinstance(raw_steps, list) or not raw_steps:
        raise ValueError("Routine must include at least one allowlisted step.")
    if len(raw_steps) > 8:
        raise ValueError("Routines are capped at 8 steps for safety.")

    merged_apps, _ = _get_effective_app_catalog()
    validated: List[Dict[str, str]] = []
    seen_pairs: set[Tuple[str, str]] = set()

    for step in raw_steps:
        if not isinstance(step, dict):
            raise ValueError("Invalid routine step payload.")
        act = str(step.get("action") or "").strip()
        tgt = str(step.get("target") or "").strip()
        if not act or not tgt:
            raise ValueError("Routine step missing action or target.")

        if act == "open_app":
            low = tgt.lower()
            if low not in merged_apps:
                raise ValueError(f"App '{tgt}' is not in the Level 2 allowlist.")
            disp = str(merged_apps[low].get("display") or low)
            norm_tgt = low
        elif act == "open_folder":
            low = tgt.lower()
            if low not in ALLOWED_FOLDERS:
                raise ValueError(f"Folder '{tgt}' is not in the Level 2 allowlist.")
            disp = f"{ALLOWED_FOLDERS[low][0]} folder"
            norm_tgt = low
        elif act == "open_url":
            norm_tgt = _validate_open_url(tgt)
            disp = norm_tgt
        else:
            raise ValueError(f"Routine action '{act}' is not permitted; only Level 2 open actions are allowed.")

        if (act, norm_tgt) in seen_pairs:
            continue
        seen_pairs.add((act, norm_tgt))
        validated.append({"action": act, "target": norm_tgt, "display": disp})

    if not validated:
        raise ValueError("No valid routine steps remained after allowlist validation.")
    return validated


def _row_to_routine(row: Any) -> Dict[str, Any]:
    d = dict(row)
    try:
        d["steps"] = json.loads(d.pop("steps_json", "[]") or "[]")
    except Exception:
        d["steps"] = []
    return d


def list_saved_routines() -> List[Dict[str, Any]]:
    with get_db_cursor() as cursor:
        cursor.execute(
            """
            SELECT id, name, pattern_key, time_bucket, steps_json, status, run_count, last_run_at, created_at
            FROM saved_routines
            ORDER BY CASE WHEN status = 'approved' THEN 0 ELSE 1 END, datetime(created_at) DESC
            """
        )
        return [_row_to_routine(r) for r in cursor.fetchall()]


def detect_timeline_routine_suggestions(min_days: int = 2) -> List[Dict[str, Any]]:
    """
    Scan ONLY NEXUS's `activity_timeline` for repeated Level 2 open actions across >= `min_days`
    distinct calendar dates in the same time-of-day bucket.
    """
    with get_db_cursor() as cursor:
        cursor.execute(
            """
            SELECT action, target, result, created_at
            FROM activity_timeline
            WHERE action IN ('open_app', 'open_folder', 'open_url')
              AND (result LIKE 'success%' OR result LIKE 'Opened%')
            ORDER BY id DESC
            LIMIT 250
            """
        )
        events = [dict(r) for r in cursor.fetchall()]

        cursor.execute("SELECT pattern_key, status FROM saved_routines")
        known_patterns = {r["pattern_key"]: r["status"] for r in cursor.fetchall()}

    if not events:
        return []

    merged_apps, _ = _get_effective_app_catalog()
    bucket_sessions: Dict[Tuple[str, str], Dict[Tuple[str, str], str]] = defaultdict(dict)

    for ev in events:
        day, bucket = time_bucket_for_timestamp(str(ev.get("created_at") or ""))
        if day == "unknown":
            continue
        act = str(ev["action"]).strip()
        raw_tgt = str(ev["target"]).strip()
        if act == "open_app":
            norm_tgt = raw_tgt.lower()
            if norm_tgt not in merged_apps:
                continue
            disp = str(merged_apps[norm_tgt].get("display") or norm_tgt)
        elif act == "open_folder":
            norm_tgt = raw_tgt.lower()
            if norm_tgt not in ALLOWED_FOLDERS:
                continue
            disp = f"{ALLOWED_FOLDERS[norm_tgt][0]} folder"
        elif act == "open_url":
            try:
                norm_tgt = _validate_open_url(raw_tgt)
                disp = norm_tgt
            except ValueError:
                continue
        else:
            continue

        bucket_sessions[(day, bucket)][(act, norm_tgt)] = disp

    # Count distinct days on which each bucket combination of >= 2 steps (or single repeated action) occurred
    combo_days: Dict[Tuple[str, Tuple[Tuple[str, str], ...]], Dict[str, Any]] = {}
    by_bucket: Dict[str, List[Dict[Tuple[str, str], str]]] = defaultdict(list)
    for (_day, bucket), step_map in bucket_sessions.items():
        if step_map:
            by_bucket[bucket].append(step_map)

    for bucket, day_maps in by_bucket.items():
        # Count multi-step co-occurrences across distinct days
        pair_counts: Dict[Tuple[Tuple[str, str], ...], set[int]] = defaultdict(set)
        disp_lookup: Dict[Tuple[str, str], str] = {}
        for idx, step_map in enumerate(day_maps):
            for k, v in step_map.items():
                disp_lookup[k] = v
            keys = tuple(sorted(step_map.keys()))
            if len(keys) >= 2:
                pair_counts[keys].add(idx)

        for keys, day_indices in pair_counts.items():
            if len(day_indices) < min_days:
                continue
            pattern_key = f"{bucket}::" + "|".join(f"{a}:{t}" for a, t in keys)
            if known_patterns.get(pattern_key) in ("approved", "dismissed"):
                continue
            steps = [{"action": a, "target": t, "display": disp_lookup[(a, t)]} for a, t in keys]
            step_names = ", ".join(s["display"] for s in steps[:4])
            combo_days[(bucket, keys)] = {
                "pattern_key": pattern_key,
                "name": f"{bucket.capitalize()} Routine: {step_names}",
                "time_bucket": bucket,
                "days_observed": len(day_indices),
                "steps": steps,
                "source": "activity_timeline",
            }

    suggestions = list(combo_days.values())
    suggestions.sort(key=lambda item: (-item["days_observed"], item["pattern_key"]))
    return suggestions[:10]


def approve_and_save_routine(
    name: str,
    steps: List[Dict[str, Any]],
    time_bucket: str = "anytime",
    pattern_key: Optional[str] = None,
) -> Dict[str, Any]:
    clean_name = " ".join((name or "").strip().split())[:100]
    if not clean_name:
        raise ValueError("Routine name is required.")
    bucket = (time_bucket or "anytime").strip().lower()
    if bucket not in ALLOWED_TIME_BUCKETS:
        bucket = "anytime"

    validated_steps = validate_routine_steps(steps)
    pkey = (
        (pattern_key or "").strip()
        or f"{bucket}::" + "|".join(f"{s['action']}:{s['target']}" for s in validated_steps)
    )[:240]
    steps_json = json.dumps(validated_steps)

    with get_db_cursor() as cursor:
        cursor.execute("SELECT id FROM saved_routines WHERE pattern_key = ?", (pkey,))
        existing = cursor.fetchone()
        if existing:
            routine_id = existing["id"]
            cursor.execute(
                """
                UPDATE saved_routines
                SET name = ?, time_bucket = ?, steps_json = ?, status = 'approved'
                WHERE id = ?
                """,
                (clean_name, bucket, steps_json, routine_id),
            )
        else:
            routine_id = f"rtn_{uuid.uuid4().hex[:10]}"
            cursor.execute(
                """
                INSERT INTO saved_routines (id, name, pattern_key, time_bucket, steps_json, status)
                VALUES (?, ?, ?, ?, ?, 'approved')
                """,
                (routine_id, clean_name, pkey, bucket, steps_json),
            )
        cursor.execute(
            """
            SELECT id, name, pattern_key, time_bucket, steps_json, status, run_count, last_run_at, created_at
            FROM saved_routines WHERE id = ?
            """,
            (routine_id,),
        )
        saved = _row_to_routine(cursor.fetchone())

    record_timeline_event(
        event_type="routine",
        action="routine_approve",
        target=clean_name,
        result=f"Approved {len(validated_steps)}-step one-click routine",
        undoable=False,
    )
    return saved


def dismiss_routine_suggestion(
    pattern_key: str,
    name: str = "Dismissed Routine",
    time_bucket: str = "anytime",
    steps: Optional[List[Dict[str, Any]]] = None,
) -> Dict[str, Any]:
    pkey = (pattern_key or "").strip()[:240]
    if not pkey:
        raise ValueError("pattern_key is required.")
    bucket = time_bucket if time_bucket in ALLOWED_TIME_BUCKETS else "anytime"
    steps_json = json.dumps(steps or [])

    with get_db_cursor() as cursor:
        cursor.execute("SELECT id FROM saved_routines WHERE pattern_key = ?", (pkey,))
        existing = cursor.fetchone()
        if existing:
            cursor.execute("UPDATE saved_routines SET status = 'dismissed' WHERE id = ?", (existing["id"],))
        else:
            cursor.execute(
                """
                INSERT INTO saved_routines (id, name, pattern_key, time_bucket, steps_json, status)
                VALUES (?, ?, ?, ?, ?, 'dismissed')
                """,
                (f"rtn_{uuid.uuid4().hex[:10]}", name[:100], pkey, bucket, steps_json),
            )
    return {"dismissed": True, "pattern_key": pkey}


def run_approved_routine(
    routine_id: str,
    approved: bool,
    input_source: str,
) -> Dict[str, Any]:
    if input_source != "user_typed":
        raise ValueError("One-click routines require explicit user click inside the NEXUS UI.")
    if not approved:
        raise PermissionError("Explicit user approval is required to run a routine.")

    with get_db_cursor() as cursor:
        cursor.execute(
            """
            SELECT id, name, pattern_key, time_bucket, steps_json, status, run_count
            FROM saved_routines WHERE id = ?
            """,
            (routine_id,),
        )
        row = cursor.fetchone()
    if not row:
        raise KeyError("Routine not found.")
    routine = _row_to_routine(row)
    if routine["status"] != "approved":
        raise PermissionError("Only user-approved routines may execute.")

    validated_steps = validate_routine_steps(routine["steps"])
    ok, labels, step_logs = _execute_validated_steps(validated_steps)

    if not ok:
        reason = labels[0] if labels else "Routine step failed."
        record_timeline_event(
            event_type="routine",
            action="routine_run",
            target=routine["name"],
            result=f"Failed: {reason}",
            undoable=False,
        )
        return {
            "executed": False,
            "routine_id": routine_id,
            "name": routine["name"],
            "reply": reason,
            "logs": step_logs,
        }

    with get_db_cursor() as cursor:
        cursor.execute(
            """
            UPDATE saved_routines
            SET run_count = run_count + 1, last_run_at = CURRENT_TIMESTAMP
            WHERE id = ?
            """,
            (routine_id,),
        )

    reply = f"Ran routine \"{routine['name']}\" ({', '.join(labels)})."
    record_timeline_event(
        event_type="routine",
        action="routine_run",
        target=routine["name"],
        result=f"Executed {len(labels)} steps cleanly",
        undoable=False,
    )
    return {
        "executed": True,
        "routine_id": routine_id,
        "name": routine["name"],
        "reply": reply,
        "labels": labels,
        "logs": step_logs,
    }


def delete_routine(routine_id: str) -> bool:
    with get_db_cursor() as cursor:
        cursor.execute("DELETE FROM saved_routines WHERE id = ?", (routine_id,))
        return cursor.rowcount > 0
