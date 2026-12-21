"""
Safe Transactional File Organizer & Verified 24h Undo (Phase 4A).

Design guarantees:
- Scoped strictly to user-allowed personal folders (Downloads, Desktop, Documents, Pictures, Videos, Music).
- Top-level regular files only: never touches OS directories, hidden/partial downloads, symlinks outside root,
  or nested subdirectories (so installed apps/games are never broken).
- Transactional workflow: Preview -> Approve -> Verify (TOCTOU size/mtime) -> Stage/Move -> 24h Undo.
- Verified Undo: never overwrites a file that was modified externally or collides at the original path.
"""
from __future__ import annotations

from datetime import datetime, timedelta, timezone
import os
from pathlib import Path
import re
import shutil
import sqlite3
from typing import Any, Dict, List, Optional, Tuple
import uuid

from app.db.database import get_db_cursor
from app.services.desktop_agent.finder import (
    is_blocked_system_path,
    is_file_in_use,
    is_hidden_or_system,
    is_reparse_or_symlink,
)
from app.services.timeline import mark_timeline_undone, record_timeline_event

MAX_UNDO_LOG_ROWS = 500
MAX_PREVIEW_FILES = 150

ORGANIZER_ALLOWED_FOLDERS: Dict[str, Tuple[str, Path]] = {
    "downloads": ("Downloads", Path.home() / "Downloads"),
    "download": ("Downloads", Path.home() / "Downloads"),
    "desktop": ("Desktop", Path.home() / "Desktop"),
    "documents": ("Documents", Path.home() / "Documents"),
    "document": ("Documents", Path.home() / "Documents"),
    "docs": ("Documents", Path.home() / "Documents"),
    "pictures": ("Pictures", Path.home() / "Pictures"),
    "photos": ("Pictures", Path.home() / "Pictures"),
    "videos": ("Videos", Path.home() / "Videos"),
    "music": ("Music", Path.home() / "Music"),
}

_SKIP_FILENAMES = {"desktop.ini", "thumbs.db", ".ds_store"}
_SKIP_EXTENSIONS = {".tmp", ".crdownload", ".part", ".download", ".partial"}

_GAME_KEYWORDS_RE = re.compile(
    r"(?:game|steam|epic|valorant|minecraft|gta|fifa|fortnite|roblox|cod|elden|cyberpunk|repack|fitgirl|setup_game|launcher)",
    re.IGNORECASE,
)
_GAME_EXTENSIONS = {".nsp", ".xci", ".cia", ".iso", ".gba", ".nds", ".rom", ".vpk"}

CATEGORY_EXTENSIONS: Dict[str, Tuple[str, ...]] = {
    "Documents": (".pdf", ".doc", ".docx", ".txt", ".md", ".rtf", ".odt", ".xlsx", ".xls", ".csv", ".ppt", ".pptx"),
    "Images": (".png", ".jpg", ".jpeg", ".webp", ".gif", ".svg", ".bmp", ".ico", ".heic"),
    "Videos": (".mp4", ".mkv", ".avi", ".mov", ".webm", ".wmv", ".flv", ".m4v"),
    "Audio": (".mp3", ".wav", ".flac", ".ogg", ".m4a", ".aac", ".opus"),
    "Archives": (".zip", ".rar", ".7z", ".tar", ".gz", ".bz2", ".xz"),
    "Installers": (".exe", ".msi", ".msix", ".appx"),
    "Code": (".py", ".ts", ".tsx", ".js", ".jsx", ".json", ".html", ".css", ".sql", ".yaml", ".yml", ".sh", ".ps1"),
}

_PENDING_ORGANIZE_PLANS: Dict[str, Dict[str, Any]] = {}


def _record_organizer_action_log(target: str, result: str, action: str = "open_folder") -> None:
    try:
        with get_db_cursor() as cursor:
            cursor.execute(
                "INSERT INTO action_logs (action, target, result) VALUES (?, ?, ?)",
                (action, target[:200], result[:400]),
            )
            cursor.execute(
                "DELETE FROM action_logs WHERE id NOT IN (SELECT id FROM action_logs ORDER BY id DESC LIMIT 500)"
            )
    except Exception:
        pass


def _resolve_safe_folder(folder_key: str, root_override: Optional[Path] = None) -> Tuple[str, str, Path]:
    raw_input = (folder_key or "").strip()
    key = re.sub(r"[^a-z]+", "", raw_input.lower())
    if key in ORGANIZER_ALLOWED_FOLDERS:
        display, default_path = ORGANIZER_ALLOWED_FOLDERS[key]
        base_dir = (root_override if root_override is not None else default_path).expanduser().resolve()
        canonical_key = display.lower()
        if not base_dir.exists() or not base_dir.is_dir():
            raise ValueError(f"{display} folder does not exist on disk.")
        return canonical_key, display, base_dir

    # Also allow organizing any user-enabled folder registered in Batch 3 enabled_folders
    try:
        with get_db_cursor() as cursor:
            cursor.execute(
                "SELECT id, folder_key, display_name, folder_path, enabled FROM enabled_folders WHERE id = ? OR folder_key = ?",
                (raw_input, raw_input.lower()),
            )
            row = cursor.fetchone()
    except Exception:
        row = None

    if row and row["enabled"]:
        cand = (root_override if root_override is not None else Path(row["folder_path"])).expanduser()
        if is_reparse_or_symlink(cand):
            raise ValueError("Symlinks and directory junctions cannot be organized.")
        base_dir = cand.resolve()
        if root_override is None and is_blocked_system_path(base_dir):
            raise ValueError("System folders cannot be organized.")
        if not base_dir.exists() or not base_dir.is_dir():
            raise ValueError(f"{row['display_name']} folder does not exist on disk.")
        return row["folder_key"], row["display_name"], base_dir

    raise ValueError(
        f"Folder '{folder_key}' is not allowlisted or enabled for organization."
    )


def validate_suggested_folder_name(folder_name: Optional[str]) -> Optional[str]:
    """Validate optional model/user folder name strictly in code (reject traversal, separators, invalid chars, or reserved OS names)."""
    if folder_name is None:
        return None
    raw = str(folder_name).strip()
    if not raw or len(raw) > 48:
        raise ValueError("Invalid target subfolder name.")
    if ".." in raw or "/" in raw or "\\" in raw or any(ch in '<>:"|?*' for ch in raw):
        raise ValueError("Target subfolder name contains forbidden path or filename characters.")
    clean = " ".join(re.sub(r"[^A-Za-z0-9 _-]+", "", raw).split())[:32]
    if not clean or clean in (".", ".."):
        raise ValueError("Invalid target subfolder name.")
    if clean.upper() in {"CON", "PRN", "AUX", "NUL", "COM1", "COM2", "LPT1", "LPT2"}:
        raise ValueError("Reserved OS folder name is not allowed.")
    return clean


def _classify_file(
    path: Path,
    filter_keyword: Optional[str] = None,
    target_subfolder: Optional[str] = None,
    group_by: str = "type",
) -> Optional[str]:
    name = path.name
    ext = path.suffix.lower()

    if filter_keyword:
        kw = filter_keyword.strip().lower()
        if kw in ("game", "games"):
            if _GAME_KEYWORDS_RE.search(name) or ext in _GAME_EXTENSIONS:
                return target_subfolder or "Games"
            return None
        if kw in name.lower():
            return target_subfolder or kw.capitalize()
        return None

    if (group_by or "type").strip().lower() == "date":
        try:
            mtime = path.stat().st_mtime
            return datetime.fromtimestamp(mtime, tz=timezone.utc).strftime("%Y-%m")
        except OSError:
            return "Undated"

    if _GAME_KEYWORDS_RE.search(name) or ext in _GAME_EXTENSIONS:
        return "Games"

    for category, exts in CATEGORY_EXTENSIONS.items():
        if ext in exts:
            return category
    return "Other"


def _unique_destination(dest_dir: Path, filename: str, reserved: set[str]) -> Path:
    stem = Path(filename).stem
    suffix = Path(filename).suffix
    candidate = dest_dir / filename
    counter = 2
    while str(candidate).lower() in reserved or candidate.exists():
        candidate = dest_dir / f"{stem} ({counter}){suffix}"
        counter += 1
    reserved.add(str(candidate).lower())
    return candidate


def _is_within_root(candidate: Path, root: Path) -> bool:
    try:
        candidate.resolve().relative_to(root.resolve())
        return True
    except ValueError:
        return False


def preview_organize(
    folder_key: str = "downloads",
    filter_keyword: Optional[str] = None,
    target_subfolder: Optional[str] = None,
    root_override: Optional[Path] = None,
    group_by: str = "type",
) -> Dict[str, Any]:
    """
    Scan top-level regular files in an allowlisted or enabled folder and return a Preview plan.
    Makes ZERO filesystem changes.
    """
    canonical_key, display, root_dir = _resolve_safe_folder(folder_key, root_override=root_override)
    norm_group_by = "date" if (group_by or "").strip().lower() == "date" else "type"

    if target_subfolder:
        target_subfolder = validate_suggested_folder_name(target_subfolder)

    moves: List[Dict[str, Any]] = []
    skipped_items: List[Dict[str, str]] = []
    reserved_dests: set[str] = set()

    for entry in sorted(root_dir.iterdir(), key=lambda p: p.name.lower()):
        if len(moves) >= MAX_PREVIEW_FILES:
            break
        if is_reparse_or_symlink(entry):
            if entry.is_symlink() or entry.is_dir() or entry.is_file():
                skipped_items.append({"file": entry.name, "reason": "symlink or junction skipped"})
            continue
        if not entry.is_file():
            continue
        if is_hidden_or_system(entry):
            skipped_items.append({"file": entry.name, "reason": "hidden or system file skipped"})
            continue
        if entry.suffix.lower() in _SKIP_EXTENSIONS:
            skipped_items.append({"file": entry.name, "reason": "in-progress download/temp"})
            continue
        if is_file_in_use(entry):
            skipped_items.append({"file": entry.name, "reason": "file currently in use"})
            continue

        resolved_entry = entry.resolve()
        if not _is_within_root(resolved_entry, root_dir):
            skipped_items.append({"file": entry.name, "reason": "outside folder root"})
            continue
        if resolved_entry.drive and root_dir.drive and resolved_entry.drive.lower() != root_dir.drive.lower():
            skipped_items.append({"file": entry.name, "reason": "cross-drive moves disabled"})
            continue

        category = _classify_file(
            entry,
            filter_keyword=filter_keyword,
            target_subfolder=target_subfolder,
            group_by=norm_group_by,
        )
        if not category:
            continue

        dest_dir = root_dir / category
        dest_path = _unique_destination(dest_dir, entry.name, reserved_dests)
        stat = entry.stat()
        moves.append({
            "filename": entry.name,
            "category": category,
            "source_path": str(resolved_entry),
            "dest_path": str(dest_path),
            "file_size": int(stat.st_size),
            "file_mtime": float(stat.st_mtime),
        })

    if not moves:
        label = f"No matching files found to organize in {display}."
        if filter_keyword:
            label = f"No '{filter_keyword}' files found at the top level of {display}."
        return {
            "has_changes": False,
            "plan_id": None,
            "folder_key": canonical_key,
            "folder_display": display,
            "moves": [],
            "skipped": skipped_items,
            "reply": label,
        }

    plan_id = f"org_{uuid.uuid4().hex[:12]}"
    category_counts: Dict[str, int] = {}
    for m in moves:
        category_counts[m["category"]] = category_counts.get(m["category"], 0) + 1

    summary_parts = [f"{cnt} -> {cat}" for cat, cnt in category_counts.items()]
    batch_label = (
        f"Sort {filter_keyword} files in {display}"
        if filter_keyword
        else f"Organize {display} by {norm_group_by}"
    )

    _PENDING_ORGANIZE_PLANS[plan_id] = {
        "plan_id": plan_id,
        "batch_label": batch_label,
        "folder_key": canonical_key,
        "folder_display": display,
        "root_dir": str(root_dir),
        "moves": moves,
        "created_at": datetime.now(timezone.utc).timestamp(),
    }

    return {
        "has_changes": True,
        "plan_id": plan_id,
        "batch_label": batch_label,
        "folder_key": canonical_key,
        "folder_display": display,
        "total_files": len(moves),
        "category_counts": category_counts,
        "moves": moves,
        "skipped": skipped_items,
        "reply": f"Preview ready for {display} ({len(moves)} files: {', '.join(summary_parts)}). Approve to move safely with 24h Undo.",
    }


def _prune_undo_log_rows(cursor: sqlite3.Cursor) -> None:
    cursor.execute(
        f"DELETE FROM action_undo_log WHERE id NOT IN (SELECT id FROM action_undo_log ORDER BY id DESC LIMIT {MAX_UNDO_LOG_ROWS})"
    )


def execute_organize_plan(plan_id: str, approved: bool = False) -> Dict[str, Any]:
    """Execute or cancel a previously previewed organize plan with TOCTOU verification and 24h undo logging."""
    plan = _PENDING_ORGANIZE_PLANS.pop(plan_id, None)
    if not plan:
        raise KeyError("Organize plan not found or already executed.")

    if not approved:
        _record_organizer_action_log(plan["batch_label"], "denied by user", action="rejected")
        record_timeline_event(
            event_type="organize_files",
            action="rejected",
            target=plan["batch_label"],
            result="denied by user",
            undoable=False,
        )
        return {
            "executed": False,
            "mode": "denied",
            "reply": "Cancelled file organization.",
        }

    root_dir = Path(plan["root_dir"]).resolve()
    batch_id = f"batch_{uuid.uuid4().hex[:12]}"
    expires_at = (datetime.now(timezone.utc) + timedelta(hours=24)).strftime("%Y-%m-%d %H:%M:%S")
    moved: List[Dict[str, Any]] = []
    skipped: List[Dict[str, str]] = []
    reserved: set[str] = set()

    for item in plan["moves"]:
        src = Path(item["source_path"])
        intended_dst = Path(item["dest_path"])

        if not _is_within_root(src, root_dir) or not _is_within_root(intended_dst, root_dir):
            skipped.append({"file": item["filename"], "reason": "path escaped folder root"})
            continue
        if src.drive and root_dir.drive and src.drive.lower() != root_dir.drive.lower():
            skipped.append({"file": item["filename"], "reason": "cross-drive moves disabled"})
            continue
        if is_reparse_or_symlink(src) or not src.exists() or not src.is_file():
            skipped.append({"file": item["filename"], "reason": "source missing or symlink"})
            continue
        if is_file_in_use(src):
            skipped.append({"file": item["filename"], "reason": "file currently in use"})
            continue

        cur_stat = src.stat()
        if int(cur_stat.st_size) != int(item["file_size"]) or abs(float(cur_stat.st_mtime) - float(item["file_mtime"])) >= 2.0:
            skipped.append({"file": item["filename"], "reason": "source modified after preview"})
            continue

        dest_dir = intended_dst.parent
        dest_dir.mkdir(parents=True, exist_ok=True)
        final_dst = intended_dst
        if final_dst.exists() or str(final_dst).lower() in reserved:
            final_dst = _unique_destination(dest_dir, item["filename"], reserved)
        else:
            reserved.add(str(final_dst).lower())

        try:
            shutil.move(str(src), str(final_dst))
            if not final_dst.exists() or src.exists():
                skipped.append({"file": item["filename"], "reason": "post-move verification failed"})
                continue
            dst_stat = final_dst.stat()
            moved.append({
                "filename": item["filename"],
                "category": item["category"],
                "source_path": str(src),
                "dest_path": str(final_dst),
                "file_size": int(dst_stat.st_size),
                "file_mtime": float(dst_stat.st_mtime),
            })
        except OSError as exc:
            skipped.append({"file": item["filename"], "reason": str(exc)})

    if moved:
        with get_db_cursor() as cursor:
            for row in moved:
                cursor.execute(
                    """
                    INSERT INTO action_undo_log
                    (batch_id, batch_label, folder_key, source_path, dest_path, file_size, file_mtime, status, expires_at)
                    VALUES (?, ?, ?, ?, ?, ?, ?, 'committed', ?)
                    """,
                    (
                        batch_id,
                        plan["batch_label"],
                        plan["folder_key"],
                        row["source_path"],
                        row["dest_path"],
                        row["file_size"],
                        row["file_mtime"],
                        expires_at,
                    ),
                )
            _prune_undo_log_rows(cursor)

    summary = f"Moved {len(moved)} file(s) in {plan['folder_display']}."
    if skipped:
        summary += f" Skipped {len(skipped)}."
    _record_organizer_action_log(plan["batch_label"], summary, action="open_folder")
    record_timeline_event(
        event_type="organize_files",
        action="organize_files",
        target=plan["batch_label"],
        result=summary if moved else (skipped[0]["reason"] if skipped else "no files moved"),
        undoable=bool(moved),
        undo_kind="file_batch" if moved else None,
        undo_ref=batch_id if moved else None,
    )

    return {
        "executed": len(moved) > 0,
        "mode": "executed" if moved else "failed",
        "batch_id": batch_id if moved else None,
        "folder_display": plan["folder_display"],
        "moved_count": len(moved),
        "skipped": skipped,
        "moves": moved,
        "reply": f"{summary} Undo available for 24h." if moved else f"Could not move files: {skipped[0]['reason'] if skipped else 'no files moved.'}",
    }


def list_undo_batches(limit: int = 20) -> List[Dict[str, Any]]:
    try:
        with get_db_cursor() as cursor:
            cursor.execute(
                """
                SELECT
                    batch_id,
                    MAX(batch_label) AS batch_label,
                    MAX(folder_key) AS folder_key,
                    COUNT(*) AS total_files,
                    SUM(CASE WHEN status = 'committed' THEN 1 ELSE 0 END) AS active_files,
                    SUM(CASE WHEN status = 'undone' THEN 1 ELSE 0 END) AS undone_files,
                    MIN(created_at) AS created_at,
                    MAX(expires_at) AS expires_at,
                    CASE WHEN SUM(CASE WHEN status = 'committed' AND expires_at > datetime('now') THEN 1 ELSE 0 END) > 0 THEN 1 ELSE 0 END AS can_undo
                FROM action_undo_log
                GROUP BY batch_id
                ORDER BY MAX(id) DESC
                LIMIT ?
                """,
                (max(1, min(int(limit), 100)),),
            )
            rows = cursor.fetchall()
            return [
                {
                    "batch_id": r["batch_id"],
                    "batch_label": r["batch_label"],
                    "folder_key": r["folder_key"],
                    "total_files": r["total_files"],
                    "active_files": r["active_files"],
                    "undone_files": r["undone_files"],
                    "created_at": r["created_at"],
                    "expires_at": r["expires_at"],
                    "can_undo": bool(r["can_undo"]),
                }
                for r in rows
            ]
    except Exception:
        return []


def undo_organize_batch(batch_id: Optional[str] = None, root_override: Optional[Path] = None) -> Dict[str, Any]:
    """
    Restore moved files from an unexpired batch back to their original paths.
    Never overwrites modified destination files or colliding paths at source.
    """
    with get_db_cursor() as cursor:
        if batch_id is None:
            cursor.execute(
                "SELECT batch_id FROM action_undo_log WHERE status = 'committed' AND expires_at > datetime('now') ORDER BY id DESC LIMIT 1"
            )
            latest = cursor.fetchone()
            if not latest:
                raise KeyError("No active file organization batch available to undo.")
            batch_id = latest["batch_id"]

        cursor.execute(
            """
            SELECT id, batch_label, folder_key, source_path, dest_path, file_size, file_mtime, status, expires_at
            FROM action_undo_log
            WHERE batch_id = ?
            ORDER BY id DESC
            """,
            (batch_id,),
        )
        rows = [dict(r) for r in cursor.fetchall()]

    if not rows:
        raise KeyError("Undo batch not found.")

    active_rows = [r for r in rows if r["status"] == "committed"]
    if not active_rows:
        return {
            "undone": False,
            "batch_id": batch_id,
            "restored_count": 0,
            "skipped": [{"file": "*", "reason": "batch already undone or expired"}],
            "reply": "This batch was already undone.",
        }

    _, display, root_dir = _resolve_safe_folder(active_rows[0]["folder_key"], root_override=root_override)

    restored_ids: List[int] = []
    skipped: List[Dict[str, str]] = []
    touched_dirs: set[Path] = set()

    for row in active_rows:
        src = Path(row["source_path"])
        dst = Path(row["dest_path"])
        name = src.name

        if not _is_within_root(src, root_dir) or not _is_within_root(dst, root_dir):
            skipped.append({"file": name, "reason": "path outside allowlisted folder"})
            continue
        if not dst.exists() or not dst.is_file():
            skipped.append({"file": name, "reason": "moved file no longer exists"})
            continue

        cur_stat = dst.stat()
        if int(cur_stat.st_size) != int(row["file_size"]) or abs(float(cur_stat.st_mtime) - float(row["file_mtime"])) >= 2.0:
            skipped.append({"file": name, "reason": "destination modified externally after move"})
            continue

        if src.exists():
            skipped.append({"file": name, "reason": "file already exists at original location"})
            continue

        try:
            touched_dirs.add(dst.parent)
            shutil.move(str(dst), str(src))
            if src.exists() and not dst.exists():
                restored_ids.append(row["id"])
            else:
                skipped.append({"file": name, "reason": "post-undo verification failed"})
        except OSError as exc:
            skipped.append({"file": name, "reason": str(exc)})

    # Remove newly created category subfolders cleanly ONLY if completely empty
    for folder in touched_dirs:
        try:
            if folder != root_dir and _is_within_root(folder, root_dir) and folder.exists():
                if not any(folder.iterdir()):
                    folder.rmdir()
        except OSError:
            pass

    if restored_ids:
        with get_db_cursor() as cursor:
            placeholders = ",".join("?" for _ in restored_ids)
            cursor.execute(
                f"UPDATE action_undo_log SET status = 'undone' WHERE id IN ({placeholders})",
                tuple(restored_ids),
            )
        mark_timeline_undone("file_batch", batch_id)

    summary = f"Restored {len(restored_ids)} file(s) in {display}."
    if skipped:
        summary += f" Skipped {len(skipped)}."
    _record_organizer_action_log(f"Undo {active_rows[0]['batch_label']}", summary, action="open_folder")
    record_timeline_event(
        event_type="undo_action",
        action="undo_organize",
        target=active_rows[0]["batch_label"],
        result=summary,
        undoable=False,
    )

    return {
        "undone": len(restored_ids) > 0,
        "batch_id": batch_id,
        "restored_count": len(restored_ids),
        "skipped": skipped,
        "reply": summary,
    }
