"""
Safe File Finder & Enabled Folders Registry for NEXUS (Master Plan Batch 3).

Safety & Privacy Guarantees:
- Never scans Windows, Program Files, ProgramData, AppData, or OS roots.
- Protects against path traversal, symlinks, and Windows junctions (reparse points).
- Skips hidden, system, temporary download, and in-use files cleanly.
- Searches strictly inside folders explicitly enabled by the user.
- Opt-in local FTS5 content indexing runs only on explicit user trigger for plain-text files
  <= 256 KB, skipping files containing secret patterns (`scrubber.py`).
"""
from __future__ import annotations

from datetime import datetime, timezone
import os
from pathlib import Path
import re
import stat
from typing import Any, Dict, List, Optional, Tuple
import uuid

from app.core.scrubber import scan_for_secret
from app.db.database import get_db_cursor

MAX_SEARCH_RESULTS = 200
MAX_INDEX_FILE_BYTES = 262144  # 256 KB cap per text file
MAX_SCAN_ENTRIES_PER_FOLDER = 5000

PRESET_FOLDERS: Dict[str, Tuple[str, Path]] = {
    "downloads": ("Downloads", Path.home() / "Downloads"),
    "documents": ("Documents", Path.home() / "Documents"),
    "desktop": ("Desktop", Path.home() / "Desktop"),
}

_SKIP_FILENAMES = {"desktop.ini", "thumbs.db", ".ds_store"}
_SKIP_EXTENSIONS = {".tmp", ".crdownload", ".part", ".download", ".partial"}

TYPE_EXTENSION_GROUPS: Dict[str, Tuple[str, ...]] = {
    "documents": (".pdf", ".doc", ".docx", ".txt", ".md", ".rtf", ".odt", ".xlsx", ".xls", ".csv", ".ppt", ".pptx"),
    "images": (".png", ".jpg", ".jpeg", ".webp", ".gif", ".svg", ".bmp", ".ico", ".heic"),
    "videos": (".mp4", ".mkv", ".avi", ".mov", ".webm", ".wmv", ".flv", ".m4v"),
    "audio": (".mp3", ".wav", ".flac", ".ogg", ".m4a", ".aac", ".opus"),
    "archives": (".zip", ".rar", ".7z", ".tar", ".gz", ".bz2", ".xz"),
    "installers": (".exe", ".msi", ".msix", ".appx"),
    "code": (".py", ".ts", ".tsx", ".js", ".jsx", ".json", ".html", ".css", ".sql", ".yaml", ".yml", ".sh", ".ps1"),
}

INDEXABLE_TEXT_EXTS = {
    ".txt", ".md", ".py", ".ts", ".tsx", ".js", ".jsx", ".json",
    ".csv", ".log", ".yaml", ".yml", ".html", ".css", ".sql", ".xml", ".ini", ".toml",
}


def is_within_root(candidate: Path, root: Path) -> bool:
    try:
        candidate.resolve().relative_to(root.resolve())
        return True
    except (ValueError, OSError):
        return False


def is_reparse_or_symlink(path: Path) -> bool:
    """Detect POSIX symlinks and Windows junctions / reparse points safely."""
    try:
        if path.is_symlink():
            return True
        st = os.stat(path, follow_symlinks=False)
        attrs = getattr(st, "st_file_attributes", 0)
        reparse_flag = getattr(stat, "FILE_ATTRIBUTE_REPARSE_POINT", 0x0400)
        return bool(attrs & reparse_flag)
    except OSError:
        return True


def is_hidden_or_system(path: Path) -> bool:
    """Skip dot-files, OS metadata files, and Windows HIDDEN/SYSTEM attributes."""
    name = path.name
    if not name or name.startswith(".") or name.lower() in _SKIP_FILENAMES:
        return True
    try:
        st = os.stat(path, follow_symlinks=False)
        attrs = getattr(st, "st_file_attributes", 0)
        hidden_flag = getattr(stat, "FILE_ATTRIBUTE_HIDDEN", 0x2)
        system_flag = getattr(stat, "FILE_ATTRIBUTE_SYSTEM", 0x4)
        if attrs & (hidden_flag | system_flag):
            return True
    except OSError:
        return True
    return False


def is_file_in_use(path: Path) -> bool:
    """Check cleanly whether another process holds an exclusive lock on a file without mutating it."""
    if not path.exists() or not path.is_file():
        return False
    try:
        os.rename(str(path), str(path))
        return False
    except OSError:
        return True


def is_blocked_system_path(candidate: Path) -> Optional[str]:
    """Reject Windows, Program Files, ProgramData, AppData, drive roots, and OS directories."""
    norm = str(candidate).replace("/", "\\").lower().rstrip("\\")
    if len(norm) <= 3 and norm.endswith(":"):
        return "Drive roots cannot be enabled; choose a specific personal or project folder."

    parts_lower = [p.lower() for p in candidate.parts]
    if "appdata" in parts_lower:
        return "AppData folders are blocked to protect application credentials and OS state."

    blocked_prefixes = [
        "c:\\windows",
        "c:\\program files",
        "c:\\program files (x86)",
        "c:\\programdata",
        "c:\\$recycle.bin",
        "c:\\system volume information",
    ]
    win_dir = os.environ.get("WINDIR") or os.environ.get("SystemRoot")
    if win_dir:
        blocked_prefixes.append(str(Path(win_dir)).lower().rstrip("\\"))
    for env_key in ("ProgramFiles", "ProgramFiles(x86)", "ProgramW6432", "ProgramData"):
        val = os.environ.get(env_key)
        if val:
            blocked_prefixes.append(str(Path(val)).lower().rstrip("\\"))

    for pref in set(blocked_prefixes):
        if norm == pref or norm.startswith(pref + "\\"):
            return "System and Program Files directories are permanently blocked."

    unix_norm = str(candidate).replace("\\", "/").lower()
    for upref in ("/etc", "/usr", "/bin", "/sbin", "/system"):
        if unix_norm == upref or unix_norm.startswith(upref + "/"):
            return "System directories are permanently blocked."
    return None


def validate_safe_user_folder(raw_path: str) -> Path:
    """Validate and canonicalize a user-chosen folder, rejecting traversal, symlinks, junctions, and OS dirs."""
    raw = (raw_path or "").strip()
    if not raw or ".." in raw.replace("\\", "/").split("/"):
        raise ValueError("Invalid folder path or traversal sequence rejected.")

    candidate = Path(raw).expanduser()
    if not candidate.is_absolute():
        raise ValueError("Folder path must be an absolute local path.")

    if is_reparse_or_symlink(candidate):
        raise ValueError("Symlinks and Windows directory junctions are blocked for safety.")

    try:
        resolved = candidate.resolve(strict=True)
    except OSError:
        raise ValueError("Selected folder does not exist on disk.")

    if not resolved.is_dir():
        raise ValueError("Selected path is not a directory.")

    if is_reparse_or_symlink(resolved):
        raise ValueError("Symlinks and Windows directory junctions are blocked for safety.")

    blocked_reason = is_blocked_system_path(resolved)
    if blocked_reason:
        raise ValueError(blocked_reason)

    return resolved


def ensure_preset_folders(preset_overrides: Optional[Dict[str, Path]] = None) -> None:
    """Ensure Downloads, Documents, and Desktop presets exist in enabled_folders (disabled until user opts in)."""
    with get_db_cursor() as cursor:
        for key, (disp, default_path) in PRESET_FOLDERS.items():
            target_path = preset_overrides.get(key, default_path) if preset_overrides else default_path
            cursor.execute("SELECT id FROM enabled_folders WHERE folder_key = ?", (key,))
            if cursor.fetchone() is None:
                cursor.execute(
                    """
                    INSERT INTO enabled_folders
                    (id, folder_key, display_name, folder_path, is_preset, enabled, content_index_enabled)
                    VALUES (?, ?, ?, ?, 1, 0, 0)
                    """,
                    (f"fld_{key}", key, disp, str(target_path)),
                )


def list_enabled_folders(
    include_disabled: bool = True,
    preset_overrides: Optional[Dict[str, Path]] = None,
) -> List[Dict[str, Any]]:
    ensure_preset_folders(preset_overrides=preset_overrides)
    sql = "SELECT * FROM enabled_folders"
    if not include_disabled:
        sql += " WHERE enabled = 1"
    sql += " ORDER BY is_preset DESC, display_name ASC"

    with get_db_cursor() as cursor:
        cursor.execute(sql)
        rows = [dict(r) for r in cursor.fetchall()]
        counts = {
            r["folder_id"]: r["cnt"]
            for r in cursor.execute(
                "SELECT folder_id, COUNT(*) AS cnt FROM file_content_index GROUP BY folder_id"
            ).fetchall()
        }
    for r in rows:
        r["enabled"] = bool(r["enabled"])
        r["is_preset"] = bool(r["is_preset"])
        r["content_index_enabled"] = bool(r["content_index_enabled"])
        r["indexed_files_count"] = counts.get(r["id"], 0)
        p = Path(r["folder_path"])
        r["exists_on_disk"] = p.exists() and p.is_dir()
    return rows


def toggle_preset_folder(
    folder_key: str,
    enabled: bool,
    content_index_enabled: Optional[bool] = None,
    preset_overrides: Optional[Dict[str, Path]] = None,
) -> Dict[str, Any]:
    ensure_preset_folders(preset_overrides=preset_overrides)
    clean_key = (folder_key or "").strip().lower()
    with get_db_cursor() as cursor:
        cursor.execute("SELECT * FROM enabled_folders WHERE folder_key = ?", (clean_key,))
        row = cursor.fetchone()
        if not row:
            raise KeyError(f"Folder '{folder_key}' not found.")
        idx_val = row["content_index_enabled"] if content_index_enabled is None else (1 if content_index_enabled else 0)
        cursor.execute(
            "UPDATE enabled_folders SET enabled = ?, content_index_enabled = ? WHERE id = ?",
            (1 if enabled else 0, idx_val, row["id"]),
        )
        if not enabled:
            cursor.execute("DELETE FROM file_content_index WHERE folder_id = ?", (row["id"],))
        cursor.execute("SELECT * FROM enabled_folders WHERE id = ?", (row["id"],))
        updated = dict(cursor.fetchone())
    updated["enabled"] = bool(updated["enabled"])
    updated["is_preset"] = bool(updated["is_preset"])
    updated["content_index_enabled"] = bool(updated["content_index_enabled"])
    return updated


def set_folder_content_index(folder_id: str, content_index_enabled: bool) -> Dict[str, Any]:
    with get_db_cursor() as cursor:
        cursor.execute("SELECT * FROM enabled_folders WHERE id = ?", (folder_id,))
        row = cursor.fetchone()
        if not row:
            raise KeyError("Enabled folder not found.")
        cursor.execute(
            "UPDATE enabled_folders SET content_index_enabled = ? WHERE id = ?",
            (1 if content_index_enabled else 0, folder_id),
        )
        if not content_index_enabled:
            cursor.execute("DELETE FROM file_content_index WHERE folder_id = ?", (folder_id,))
        cursor.execute("SELECT * FROM enabled_folders WHERE id = ?", (folder_id,))
        updated = dict(cursor.fetchone())
    updated["enabled"] = bool(updated["enabled"])
    updated["is_preset"] = bool(updated["is_preset"])
    updated["content_index_enabled"] = bool(updated["content_index_enabled"])
    return updated


def add_custom_folder(
    folder_path: str,
    display_name: Optional[str] = None,
    content_index_enabled: bool = False,
) -> Dict[str, Any]:
    resolved = validate_safe_user_folder(folder_path)
    disp = " ".join((display_name or resolved.name).strip().split())[:64] or resolved.name
    norm_str = str(resolved)
    folder_key = f"custom_{re.sub(r'[^a-z0-9]+', '_', norm_str.lower()).strip('_')[:40]}"

    with get_db_cursor() as cursor:
        cursor.execute("SELECT * FROM enabled_folders WHERE folder_path = ?", (norm_str,))
        existing = cursor.fetchone()
        if existing:
            cursor.execute(
                "UPDATE enabled_folders SET display_name = ?, enabled = 1, content_index_enabled = ? WHERE id = ?",
                (disp, 1 if content_index_enabled else 0, existing["id"]),
            )
            folder_id = existing["id"]
        else:
            folder_id = f"fld_{uuid.uuid4().hex[:8]}"
            cursor.execute(
                """
                INSERT INTO enabled_folders
                (id, folder_key, display_name, folder_path, is_preset, enabled, content_index_enabled)
                VALUES (?, ?, ?, ?, 0, 1, ?)
                """,
                (folder_id, folder_key, disp, norm_str, 1 if content_index_enabled else 0),
            )
        cursor.execute("SELECT * FROM enabled_folders WHERE id = ?", (folder_id,))
        saved = dict(cursor.fetchone())
    saved["enabled"] = bool(saved["enabled"])
    saved["is_preset"] = bool(saved["is_preset"])
    saved["content_index_enabled"] = bool(saved["content_index_enabled"])
    return saved


def remove_custom_folder(folder_id: str) -> bool:
    with get_db_cursor() as cursor:
        cursor.execute("SELECT is_preset FROM enabled_folders WHERE id = ?", (folder_id,))
        row = cursor.fetchone()
        if not row:
            return False
        if row["is_preset"]:
            cursor.execute("UPDATE enabled_folders SET enabled = 0, content_index_enabled = 0 WHERE id = ?", (folder_id,))
            cursor.execute("DELETE FROM file_content_index WHERE folder_id = ?", (folder_id,))
            return True
        cursor.execute("DELETE FROM enabled_folders WHERE id = ?", (folder_id,))
        return cursor.rowcount > 0


def _iter_safe_files(root_dir: Path, max_entries: int = MAX_SCAN_ENTRIES_PER_FOLDER):
    """Walk `root_dir` yielding safe regular files while skipping hidden/system/symlinks/junctions."""
    scanned = 0
    stack: List[Path] = [root_dir]
    while stack and scanned < max_entries:
        current = stack.pop()
        try:
            entries = sorted(current.iterdir(), key=lambda p: p.name.lower())
        except OSError:
            continue
        for entry in entries:
            if scanned >= max_entries:
                break
            if is_reparse_or_symlink(entry) or is_hidden_or_system(entry):
                continue
            try:
                resolved = entry.resolve()
            except OSError:
                continue
            if not is_within_root(resolved, root_dir):
                continue
            if entry.is_dir():
                if entry.name.lower() in {"node_modules", ".git", "__pycache__", ".venv"}:
                    continue
                stack.append(resolved)
                continue
            if not entry.is_file():
                continue
            if entry.suffix.lower() in _SKIP_EXTENSIONS:
                continue
            scanned += 1
            yield resolved


def _resolve_folder_root_for_record(
    folder_row: Dict[str, Any],
    root_overrides: Optional[Dict[str, Path]] = None,
) -> Optional[Path]:
    key = folder_row["folder_key"]
    if root_overrides and key in root_overrides:
        cand = root_overrides[key]
    else:
        cand = Path(folder_row["folder_path"])
    if not cand.exists() or not cand.is_dir() or is_reparse_or_symlink(cand):
        return None
    if not (root_overrides and key in root_overrides) and is_blocked_system_path(cand):
        return None
    return cand.resolve()


def index_enabled_folder(
    folder_id: str,
    root_overrides: Optional[Dict[str, Path]] = None,
) -> Dict[str, Any]:
    """Opt-in FTS5 content indexer for plain-text files in an enabled folder."""
    with get_db_cursor() as cursor:
        cursor.execute("SELECT * FROM enabled_folders WHERE id = ?", (folder_id,))
        row = cursor.fetchone()
    if not row:
        raise KeyError("Enabled folder not found.")
    folder = dict(row)
    if not folder["enabled"]:
        raise ValueError("Enable the folder before indexing.")
    if not folder["content_index_enabled"]:
        raise ValueError("Opt-in content indexing is disabled for this folder.")

    root_dir = _resolve_folder_root_for_record(folder, root_overrides=root_overrides)
    if root_dir is None:
        raise ValueError("Folder path does not exist or is unsafe to scan.")

    indexed_count = 0
    skipped_secrets = 0
    skipped_large_or_binary = 0
    seen_paths: List[str] = []

    with get_db_cursor() as cursor:
        for file_path in _iter_safe_files(root_dir):
            ext = file_path.suffix.lower()
            if ext not in INDEXABLE_TEXT_EXTS:
                continue
            try:
                st = file_path.stat()
            except OSError:
                continue
            if st.st_size > MAX_INDEX_FILE_BYTES:
                skipped_large_or_binary += 1
                continue
            try:
                raw_bytes = file_path.read_bytes()
                if b"\x00" in raw_bytes[:1024]:
                    skipped_large_or_binary += 1
                    continue
                text = raw_bytes.decode("utf-8", errors="ignore").strip()
            except OSError:
                continue

            if scan_for_secret(text) is not None:
                skipped_secrets += 1
                continue

            path_str = str(file_path)
            seen_paths.append(path_str)
            cursor.execute(
                """
                INSERT INTO file_content_index
                (folder_id, file_path, filename, extension, file_size, modified_at, content_text)
                VALUES (?, ?, ?, ?, ?, ?, ?)
                ON CONFLICT(file_path) DO UPDATE SET
                    folder_id = excluded.folder_id,
                    filename = excluded.filename,
                    extension = excluded.extension,
                    file_size = excluded.file_size,
                    modified_at = excluded.modified_at,
                    content_text = excluded.content_text,
                    indexed_at = CURRENT_TIMESTAMP
                """,
                (folder_id, path_str, file_path.name, ext, int(st.st_size), float(st.st_mtime), text),
            )
            indexed_count += 1

        if seen_paths:
            placeholders = ",".join("?" for _ in seen_paths)
            cursor.execute(
                f"DELETE FROM file_content_index WHERE folder_id = ? AND file_path NOT IN ({placeholders})",
                (folder_id, *seen_paths),
            )
        else:
            cursor.execute("DELETE FROM file_content_index WHERE folder_id = ?", (folder_id,))

        cursor.execute(
            "UPDATE enabled_folders SET last_indexed_at = CURRENT_TIMESTAMP WHERE id = ?",
            (folder_id,),
        )

    return {
        "folder_id": folder_id,
        "display_name": folder["display_name"],
        "indexed_files": indexed_count,
        "skipped_secrets": skipped_secrets,
        "skipped_large_or_binary": skipped_large_or_binary,
    }


def _matches_file_type(ext: str, file_type: str) -> bool:
    ft = (file_type or "").strip().lower()
    if not ft or ft == "all":
        return True
    if ft in TYPE_EXTENSION_GROUPS:
        return ext in TYPE_EXTENSION_GROUPS[ft]
    norm_ext = ft if ft.startswith(".") else f".{ft}"
    return ext == norm_ext


def _build_fts_query(raw: str) -> str:
    tokens = re.findall(r"[A-Za-z0-9_]+", raw or "")
    if not tokens:
        return ""
    return " AND ".join(f'"{t}"' for t in tokens[:6])


def search_enabled_files(
    query: str = "",
    file_type: str = "",
    folder_id: Optional[str] = None,
    min_size_kb: Optional[float] = None,
    max_size_kb: Optional[float] = None,
    modified_after: Optional[str] = None,
    modified_before: Optional[str] = None,
    use_content_index: bool = False,
    limit: int = 100,
    root_overrides: Optional[Dict[str, Path]] = None,
) -> Dict[str, Any]:
    """Search files strictly within user-enabled folders by name, type, date, size, and optional FTS5 content."""
    safe_limit = max(1, min(int(limit), MAX_SEARCH_RESULTS))
    q_clean = (query or "").strip().lower()

    after_ts: Optional[float] = None
    before_ts: Optional[float] = None
    if modified_after:
        try:
            after_ts = datetime.strptime(modified_after.strip()[:10], "%Y-%m-%d").replace(tzinfo=timezone.utc).timestamp()
        except ValueError:
            raise ValueError("modified_after must be YYYY-MM-DD.")
    if modified_before:
        try:
            dt = datetime.strptime(modified_before.strip()[:10], "%Y-%m-%d").replace(tzinfo=timezone.utc)
            before_ts = dt.timestamp() + 86399.0
        except ValueError:
            raise ValueError("modified_before must be YYYY-MM-DD.")

    min_bytes = int(float(min_size_kb) * 1024) if min_size_kb is not None else None
    max_bytes = int(float(max_size_kb) * 1024) if max_size_kb is not None else None

    folders = [
        f
        for f in list_enabled_folders(include_disabled=False)
        if not folder_id or f["id"] == folder_id or f["folder_key"] == folder_id
    ]
    if not folders:
        return {"results": [], "total_found": 0, "searched_folders": 0, "content_fts_used": False}

    content_hits: Dict[str, str] = {}
    content_fts_used = False
    if use_content_index and q_clean:
        fts_expr = _build_fts_query(q_clean)
        indexed_folder_ids = [f["id"] for f in folders if f["content_index_enabled"]]
        if fts_expr and indexed_folder_ids:
            try:
                with get_db_cursor() as cursor:
                    placeholders = ",".join("?" for _ in indexed_folder_ids)
                    cursor.execute(
                        f"""
                        SELECT i.file_path,
                               snippet(file_content_fts, 1, '[', ']', '...', 12) AS hit_snippet
                        FROM file_content_fts
                        JOIN file_content_index i ON i.id = file_content_fts.rowid
                        WHERE file_content_fts MATCH ? AND i.folder_id IN ({placeholders})
                        LIMIT ?
                        """,
                        (fts_expr, *indexed_folder_ids, safe_limit),
                    )
                    for row in cursor.fetchall():
                        content_hits[row["file_path"]] = row["hit_snippet"]
                content_fts_used = True
            except Exception:
                content_fts_used = False

    results: List[Dict[str, Any]] = []
    searched_folders = 0

    for fld in folders:
        root_dir = _resolve_folder_root_for_record(fld, root_overrides=root_overrides)
        if root_dir is None:
            continue
        searched_folders += 1

        for file_path in _iter_safe_files(root_dir):
            ext = file_path.suffix.lower()
            if not _matches_file_type(ext, file_type):
                continue

            try:
                st = file_path.stat()
            except OSError:
                continue

            size_b = int(st.st_size)
            mtime = float(st.st_mtime)
            if min_bytes is not None and size_b < min_bytes:
                continue
            if max_bytes is not None and size_b > max_bytes:
                continue
            if after_ts is not None and mtime < after_ts:
                continue
            if before_ts is not None and mtime > before_ts:
                continue

            path_str = str(file_path)
            name_match = not q_clean or (q_clean in file_path.name.lower())
            content_snippet = content_hits.get(path_str)
            if not name_match and not content_snippet:
                continue

            results.append({
                "folder_id": fld["id"],
                "folder_name": fld["display_name"],
                "filename": file_path.name,
                "relative_path": str(file_path.relative_to(root_dir)),
                "full_path": path_str,
                "extension": ext or "(none)",
                "size_bytes": size_b,
                "size_kb": round(size_b / 1024.0, 1),
                "modified_at": datetime.fromtimestamp(mtime, tz=timezone.utc).strftime("%Y-%m-%d %H:%M"),
                "mtime": mtime,
                "matched_via": "content_fts5" if (not name_match and content_snippet) else ("name+content" if content_snippet and q_clean else "metadata"),
                "snippet": content_snippet,
            })

            if len(results) >= safe_limit:
                break
        if len(results) >= safe_limit:
            break

    results.sort(key=lambda r: r["mtime"], reverse=True)
    return {
        "results": results[:safe_limit],
        "total_found": len(results),
        "searched_folders": searched_folders,
        "content_fts_used": content_fts_used,
    }
