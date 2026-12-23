"""
Level 2 Safe Action Layer for NEXUS (Batches 1, 2A & 2B).

Capabilities:
- Level 1: Normal Chat (passed untouched to local LLM stream)
- Level 2: Typo-tolerant deterministic + multi-step planner (`open_app`, `open_folder`, `open_url`),
  with Hinglish verbs, optional strict-JSON Stage B small-model fallback, and single-card web approval.
- Level 3+: Typing, clicking, deleting, sending email are explicitly refused in one concise line
  (offering a safe Level 2 search alternative when paired with a browser).

Security & Audit:
- Actions trigger ONLY when `input_source == "user_typed"`.
- Zero `shell=True`; spawns via resolved allowlist paths or `webbrowser.open(..., new=2)`.
- Bounded `action_logs` retention (`MAX_ACTION_LOG_ROWS = 500`).
"""
from difflib import SequenceMatcher
import ipaddress
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import time
from typing import Any, Dict, List, Optional, Set, Tuple
from urllib.parse import quote_plus, urlparse
import uuid
import webbrowser

from pydantic import BaseModel, Field

from app.db.database import get_db_cursor, get_setting, set_setting
from app.services.ai.factory import AIProviderFactory
from app.services.timeline import mark_timeline_undone, record_timeline_event
from app.services.desktop_agent import (
    UIAAccessDeniedError,
    execute_organize_plan,
    execute_uia_plan,
    inspect_window_controls,
    list_allowlisted_windows,
    preview_organize,
    stage_uia_action,
    undo_organize_batch,
)
from app.services.free_apis import resolve_youtube_play_url

MAX_ACTION_LOG_ROWS = 500
FUZZY_AUTO_THRESHOLD = 0.84
FUZZY_SUGGEST_THRESHOLD = 0.65
_TRUSTED_HOSTS_SETTING_KEY = "level2_trusted_web_hosts"
_SESSION_TRUSTED_HOSTS: Set[str] = set()

SITE_ALLOWLIST: Dict[str, Tuple[str, str]] = {
    "youtube": ("YouTube", "https://www.youtube.com"),
    "spotify": ("Spotify Web", "https://open.spotify.com"),
    "google": ("Google", "https://www.google.com"),
    "github": ("GitHub", "https://github.com"),
    "gmail": ("Gmail", "https://mail.google.com"),
    "instagram": ("Instagram", "https://www.instagram.com"),
    "reddit": ("Reddit", "https://www.reddit.com"),
    "wikipedia": ("Wikipedia", "https://en.wikipedia.org"),
    "twitter": ("X (Twitter)", "https://x.com"),
    "netflix": ("Netflix", "https://www.netflix.com"),
    "amazon": ("Amazon", "https://www.amazon.com"),
    "linkedin": ("LinkedIn", "https://www.linkedin.com"),
    "chatgpt": ("ChatGPT", "https://chatgpt.com"),
    "whatsapp": ("WhatsApp Web", "https://web.whatsapp.com"),
    "discord": ("Discord Web", "https://discord.com/app"),
}
_OPEN_SITE_ALIASES: Dict[str, str] = {
    "youtube": "youtube",
    "you tube": "youtube",
    "youtub": "youtube",
    "yt": "youtube",
    "spotify": "spotify",
    "spotfy": "spotify",
    "spotyfy": "spotify",
    "spotify web": "spotify",
    "google": "google",
    "github": "github",
    "gmail": "gmail",
    "instagram": "instagram",
    "insta": "instagram",
    "reddit": "reddit",
    "wikipedia": "wikipedia",
    "wiki": "wikipedia",
    "twitter": "twitter",
    "x": "twitter",
    "netflix": "netflix",
    "amazon": "amazon",
    "linkedin": "linkedin",
    "chatgpt": "chatgpt",
    "whatsapp web": "whatsapp",
    "discord web": "discord",
}

APP_ALLOWLIST: Dict[str, Dict[str, Any]] = {
    "chrome": {
        "display": "Chrome",
        "reg_key": "chrome.exe",
        "candidates": [
            r"C:\Program Files\Google\Chrome\Application\chrome.exe",
            r"C:\Program Files (x86)\Google\Chrome\Application\chrome.exe",
            str(Path.home() / "AppData" / "Local" / "Google" / "Chrome" / "Application" / "chrome.exe"),
        ],
        "which": ["chrome.exe", "chrome"],
    },
    "edge": {
        "display": "Edge",
        "reg_key": "msedge.exe",
        "candidates": [
            r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe",
            r"C:\Program Files\Microsoft\Edge\Application\msedge.exe",
        ],
        "which": ["msedge.exe", "msedge"],
    },
    "vscode": {
        "display": "VS Code",
        "reg_key": "Code.exe",
        "candidates": [
            str(Path.home() / "AppData" / "Local" / "Programs" / "Microsoft VS Code" / "Code.exe"),
            r"C:\Program Files\Microsoft VS Code\Code.exe",
        ],
        "which": ["Code.exe", "code.cmd", "code"],
    },
    "antigravity": {
        "display": "Antigravity",
        "reg_key": "Antigravity.exe",
        "candidates": [
            str(Path.home() / "AppData" / "Local" / "Programs" / "Antigravity" / "Antigravity.exe"),
        ],
        "which": ["Antigravity.exe", "antigravity"],
    },
    "notepad": {
        "display": "Notepad",
        "reg_key": None,
        "candidates": [r"C:\Windows\System32\notepad.exe"],
        "which": ["notepad.exe", "notepad"],
    },
    "calculator": {
        "display": "Calculator",
        "reg_key": None,
        "candidates": [r"C:\Windows\System32\calc.exe"],
        "which": ["calc.exe", "calc"],
    },
    "file explorer": {
        "display": "File Explorer",
        "reg_key": None,
        "candidates": [r"C:\Windows\explorer.exe"],
        "which": ["explorer.exe", "explorer"],
    },
    "camera": {
        "display": "Camera",
        "reg_key": None,
        "candidates": [],
        "which": [],
        "apps_folder_id": "Microsoft.WindowsCamera_8wekyb3d8bbwe!App",
    },
    "settings": {
        "display": "Settings",
        "reg_key": None,
        "candidates": [],
        "which": [],
        "apps_folder_id": "windows.immersivecontrolpanel_cw5n1h2txyewy!microsoft.windows.immersivecontrolpanel",
    },
    "clock": {
        "display": "Clock",
        "reg_key": None,
        "candidates": [],
        "which": [],
        "apps_folder_id": "Microsoft.WindowsAlarms_8wekyb3d8bbwe!App",
    },
    "paint": {
        "display": "Paint",
        "reg_key": "mspaint.exe",
        "candidates": [r"C:\Windows\System32\mspaint.exe"],
        "which": ["mspaint.exe"],
        "apps_folder_id": "Microsoft.Paint_8wekyb3d8bbwe!App",
    },
    "snipping tool": {
        "display": "Snipping Tool",
        "reg_key": None,
        "candidates": [],
        "which": [],
        "apps_folder_id": "Microsoft.ScreenSketch_8wekyb3d8bbwe!App",
    },
    "terminal": {
        "display": "Terminal",
        "reg_key": "wt.exe",
        "candidates": [],
        "which": ["wt.exe", "wt"],
        "apps_folder_id": "Microsoft.WindowsTerminal_8wekyb3d8bbwe!App",
    },
    "spotify": {
        "display": "Spotify",
        "reg_key": "Spotify.exe",
        "candidates": [
            str(Path.home() / "AppData" / "Roaming" / "Spotify" / "Spotify.exe"),
            str(Path.home() / "AppData" / "Local" / "Microsoft" / "WindowsApps" / "Spotify.exe"),
        ],
        "which": ["Spotify.exe", "spotify"],
        "apps_folder_id": "SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify",
    },
    "whatsapp": {
        "display": "WhatsApp",
        "reg_key": None,
        "candidates": [],
        "which": [],
        "apps_folder_id": "5319275A.WhatsAppDesktop_cv1g1gvanyjgm!App",
    },
    "discord": {
        "display": "Discord",
        "reg_key": "Discord.exe",
        "candidates": [
            str(Path.home() / "AppData" / "Local" / "Discord" / "Update.exe"),
        ],
        "which": ["Discord.exe", "discord"],
    },
    "vlc": {
        "display": "VLC",
        "reg_key": "vlc.exe",
        "candidates": [
            r"C:\Program Files\VideoLAN\VLC\vlc.exe",
            r"C:\Program Files (x86)\VideoLAN\VLC\vlc.exe",
        ],
        "which": ["vlc.exe", "vlc"],
    },
}

APP_ALIASES: Dict[str, str] = {
    "chrome": "chrome",
    "google chrome": "chrome",
    "edge": "edge",
    "microsoft edge": "edge",
    "msedge": "edge",
    "vscode": "vscode",
    "vs code": "vscode",
    "code": "vscode",
    "visual studio code": "vscode",
    "antigravity": "antigravity",
    "antigravity ide": "antigravity",
    "notepad": "notepad",
    "calculator": "calculator",
    "calc": "calculator",
    "file explorer": "file explorer",
    "explorer": "file explorer",
    "files": "file explorer",
    "camera": "camera",
    "cam": "camera",
    "webcam": "camera",
    "windows camera": "camera",
    "settings": "settings",
    "windows settings": "settings",
    "pc settings": "settings",
    "clock": "clock",
    "alarm": "clock",
    "alarms": "clock",
    "timer": "clock",
    "paint": "paint",
    "mspaint": "paint",
    "ms paint": "paint",
    "snipping tool": "snipping tool",
    "snipping": "snipping tool",
    "screenshot": "snipping tool",
    "screen sketch": "snipping tool",
    "terminal": "terminal",
    "windows terminal": "terminal",
    "wt": "terminal",
    "spotify": "spotify",
    "spotyfy": "spotify",
    "spotify music": "spotify",
    "whatsapp": "whatsapp",
    "whats app": "whatsapp",
    "discord": "discord",
    "vlc": "vlc",
    "vlc media player": "vlc",
}

ALLOWED_FOLDERS: Dict[str, Tuple[str, Path]] = {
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

_QUESTION_STARTS = (
    "how ", "what ", "why ", "where ", "when ", "who ", "which ",
    "explain ", "tell me", "can i ", "could you explain", "kya ", "kaise ",
)
_POLITE_PREFIX_RE = re.compile(
    r"^(?:hey\s+nexus[,:\s]+|please\s+|zara\s+|can\s+you\s+(?:please\s+)?|could\s+you\s+(?:please\s+)?|would\s+you\s+(?:please\s+)?|will\s+you\s+)+",
    re.IGNORECASE,
)
_SHELL_OR_PATH_RE = re.compile(
    r"((?:^|[^a-zA-Z])[a-zA-Z]:[/\\]|\\\\|&&|\|\||[;|`]|\$\(|\.(?:exe|bat|cmd|ps1|vbs|msi)\b)",
    re.IGNORECASE,
)
_DOMAIN_OR_URL_RE = re.compile(
    r"^(?:(https?|file|javascript|ftp)://)?([a-zA-Z0-9-]+(?:\.[a-zA-Z0-9-]+)+)(?::\d+)?(?:/[^\s]*)?$",
    re.IGNORECASE,
)
_ACTION_VERBS = (
    "open", "launch", "start", "run", "play", "watch", "search", "google", "kholo", "chalao",
    "chalu", "type", "click", "delete", "remove", "send", "mail", "email", "press",
)
_CLAUSE_SPLIT_RE = re.compile(
    rf"\s*(?:,|\bthen\b|\bphir\b)\s*|\s+(?:and|aur)\s+(?:(?:in\s+that|in\s+it|inside\s+(?:that|it)|usme)\s+)?(?!play(?:\s+it)?\s*$)(?=(?:{'|'.join(_ACTION_VERBS)})\b)",
    re.IGNORECASE,
)
_LEVEL3_VERB_LABELS: Tuple[Tuple[re.Pattern[str], str], ...] = (
    (re.compile(r"^(?:type|enter\s+text|write\s+into|press)\b", re.IGNORECASE), "typing"),
    (re.compile(r"^(?:click|double\s*click|right\s*click|tap)\b", re.IGNORECASE), "clicking"),
    (re.compile(r"^(?:delete|remove|erase|unlink)\b", re.IGNORECASE), "deleting files"),
    (re.compile(r"^(?:send\s+(?:an?\s+)?email|email\s+|mail\s+)\b", re.IGNORECASE), "sending email"),
)
_AMBIGUOUS_HINTS = ("pull up", "bring up", "show me", "go to", "visit", "check out")

# Short-lived in-memory registry of pending multi-step web plans (requires explicit Approve)
_PENDING_PLANS: Dict[str, Dict[str, Any]] = {}


class StageBStep(BaseModel):
    action: str = Field(..., pattern="^(open_app|open_folder|open_url)$")
    target: str


class StageBProposal(BaseModel):
    action: Optional[str] = None
    steps: Optional[List[StageBStep]] = None


def _lookup_windows_app_path(exe_name: Optional[str]) -> Optional[str]:
    if os.name != "nt" or not exe_name:
        return None
    try:
        import winreg
        subkey = rf"SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\{exe_name}"
        for hive in (winreg.HKEY_CURRENT_USER, winreg.HKEY_LOCAL_MACHINE):
            try:
                with winreg.OpenKey(hive, subkey) as key:
                    val, _ = winreg.QueryValueEx(key, None)
                    if isinstance(val, str):
                        cleaned = val.strip().strip('"')
                        if cleaned and Path(cleaned).is_file():
                            return cleaned
            except OSError:
                continue
    except Exception:
        pass
    return None


def _normalize_app_key(raw: str) -> str:
    return re.sub(r"[^a-z0-9]+", " ", (raw or "").strip().lower()).strip()


def validate_custom_executable_path(raw_path: str) -> Path:
    """Strictly validate user-picked Windows executable (.exe only, local file, never script/UNC)."""
    text = (raw_path or "").strip().strip('"')
    if not text or text.startswith("\\\\"):
        raise ValueError("UNC network paths and blank paths are not allowed.")
    try:
        resolved = Path(text).expanduser().resolve(strict=True)
    except Exception:
        raise ValueError("Selected executable file does not exist.")
    if not resolved.is_file() or resolved.suffix.lower() != ".exe":
        raise ValueError("Only verified local .exe applications can be added to the allowlist.")
    return resolved


def list_custom_allowlist_apps() -> List[Dict[str, Any]]:
    try:
        with get_db_cursor() as cursor:
            cursor.execute(
                "SELECT id, app_key, display_name, executable_path, aliases_json, added_by, created_at "
                "FROM action_allowlist ORDER BY display_name ASC"
            )
            rows = cursor.fetchall()
    except Exception:
        return []
    out: List[Dict[str, Any]] = []
    for r in rows:
        try:
            aliases = json.loads(r["aliases_json"] or "[]")
        except Exception:
            aliases = []
        out.append({
            "id": r["id"],
            "app_key": r["app_key"],
            "display_name": r["display_name"],
            "executable_path": r["executable_path"],
            "aliases": [a for a in aliases if isinstance(a, str)],
            "added_by": r["added_by"],
            "created_at": r["created_at"],
        })
    return out


def add_custom_allowlist_app(
    display_name: str,
    executable_path: str,
    aliases: Optional[List[str]] = None,
) -> Dict[str, Any]:
    resolved = validate_custom_executable_path(executable_path)
    clean_disp = " ".join((display_name or resolved.stem).strip().split())[:64]
    app_key = _normalize_app_key(clean_disp) or _normalize_app_key(resolved.stem)
    if not app_key:
        raise ValueError("Application name must contain letters or digits.")
    if app_key in APP_ALLOWLIST:
        raise ValueError(f"'{APP_ALLOWLIST[app_key]['display']}' is already a built-in allowlisted app.")

    alias_set = {app_key, _normalize_app_key(resolved.stem)}
    for a in aliases or []:
        na = _normalize_app_key(a)
        if na:
            alias_set.add(na)
    alias_list = sorted(a for a in alias_set if a)
    row_id = f"app_{uuid.uuid4().hex[:8]}"

    with get_db_cursor() as cursor:
        cursor.execute("SELECT id FROM action_allowlist WHERE app_key = ?", (app_key,))
        existing = cursor.fetchone()
        if existing:
            cursor.execute(
                "UPDATE action_allowlist SET display_name = ?, executable_path = ?, aliases_json = ? WHERE id = ?",
                (clean_disp, str(resolved), json.dumps(alias_list), existing["id"]),
            )
            row_id = existing["id"]
        else:
            cursor.execute(
                """
                INSERT INTO action_allowlist (id, app_key, display_name, executable_path, aliases_json, added_by)
                VALUES (?, ?, ?, ?, ?, 'user_picker')
                """,
                (row_id, app_key, clean_disp, str(resolved), json.dumps(alias_list)),
            )

    record_action_log("open_app", clean_disp, f"allowlisted: {resolved.name}", emit_timeline=False)
    record_timeline_event(
        event_type="allowlist_add",
        action="allowlist_add",
        target=clean_disp,
        result=f"Added {resolved.name}",
        undoable=True,
        undo_kind="allowlist_custom",
        undo_ref=row_id,
    )
    return {
        "id": row_id,
        "app_key": app_key,
        "display_name": clean_disp,
        "executable_path": str(resolved),
        "aliases": alias_list,
    }


def delete_custom_allowlist_app(app_id: str) -> bool:
    with get_db_cursor() as cursor:
        cursor.execute("DELETE FROM action_allowlist WHERE id = ?", (app_id,))
        deleted = cursor.rowcount > 0
    if deleted:
        mark_timeline_undone("allowlist_custom", app_id)
    return deleted


def _get_effective_app_catalog() -> Tuple[Dict[str, Dict[str, Any]], Dict[str, str]]:
    """Combine code-defined built-in allowlist with user-picked SQLite custom apps cleanly."""
    merged_apps: Dict[str, Dict[str, Any]] = {
        k: {**v, "custom": False} for k, v in APP_ALLOWLIST.items()
    }
    merged_aliases: Dict[str, str] = dict(APP_ALIASES)
    for item in list_custom_allowlist_apps():
        key = item["app_key"]
        merged_apps[key] = {
            "display": item["display_name"],
            "candidates": [item["executable_path"]],
            "reg_key": None,
            "which": [],
            "custom": True,
            "id": item["id"],
        }
        merged_aliases[key] = key
        for al in item.get("aliases", []):
            if al not in merged_aliases:
                merged_aliases[al] = key
    return merged_apps, merged_aliases


def resolve_allowlisted_app_executable(app_key: str) -> Optional[str]:
    merged_apps, _ = _get_effective_app_catalog()
    spec = merged_apps.get(app_key)
    if not spec:
        return None
    for candidate in spec.get("candidates", []):
        if Path(candidate).is_file():
            return candidate
    reg_hit = _lookup_windows_app_path(spec.get("reg_key"))
    if reg_hit:
        return reg_hit
    for name in spec.get("which", []):
        found = shutil.which(name)
        if found:
            return found
    if spec.get("apps_folder_id"):
        if os.name == "nt":
            explorer = shutil.which("explorer.exe") or r"C:\Windows\explorer.exe"
            if Path(explorer).is_file():
                return explorer
        return r"C:\Windows\explorer.exe" if os.name == "nt" else None
    return None


def _normalize_trusted_host(raw_url_or_host: str) -> Optional[str]:
    text = (raw_url_or_host or "").strip()
    if not text:
        return None
    if "://" in text:
        host = urlparse(text).hostname or ""
    else:
        host = urlparse(f"https://{text}").hostname or ""
    host = host.lower().strip().rstrip(".")
    if host.startswith("www."):
        host = host[4:]
    if not host or "." not in host or host in ("localhost", "localhost.localdomain") or host.endswith((".local", ".internal", ".localhost")):
        return None
    try:
        ipaddress.ip_address(host)
        return None
    except ValueError:
        pass
    return host


def _load_always_trusted_hosts() -> Set[str]:
    try:
        raw = get_setting(_TRUSTED_HOSTS_SETTING_KEY)
        if not raw:
            return set()
        data = json.loads(raw)
        if isinstance(data, list):
            return {h for h in (_normalize_trusted_host(str(x)) for x in data) if h}
    except Exception:
        pass
    return set()


def _save_always_trusted_hosts(hosts: Set[str]) -> None:
    cleaned = sorted(h for h in hosts if h)[:50]
    set_setting(_TRUSTED_HOSTS_SETTING_KEY, json.dumps(cleaned))


def list_trusted_web_hosts() -> Dict[str, List[str]]:
    return {
        "session": sorted(_SESSION_TRUSTED_HOSTS),
        "always": sorted(_load_always_trusted_hosts()),
    }


def grant_trusted_web_host(url_or_host: str, scope: str) -> Optional[str]:
    host = _normalize_trusted_host(url_or_host)
    if not host:
        return None
    if scope == "session":
        _SESSION_TRUSTED_HOSTS.add(host)
    elif scope == "always":
        hosts = _load_always_trusted_hosts()
        hosts.add(host)
        _save_always_trusted_hosts(hosts)
    return host


def revoke_trusted_web_host(url_or_host: str) -> bool:
    host = _normalize_trusted_host(url_or_host)
    if not host:
        return False
    changed = False
    if host in _SESSION_TRUSTED_HOSTS:
        _SESSION_TRUSTED_HOSTS.discard(host)
        changed = True
    always = _load_always_trusted_hosts()
    if host in always:
        always.discard(host)
        _save_always_trusted_hosts(always)
        changed = True
    return changed


def is_step_preapproved(step: Dict[str, Any]) -> bool:
    if step.get("action") != "open_url":
        return True
    host = _normalize_trusted_host(str(step.get("target") or ""))
    if not host:
        return False
    return host in _SESSION_TRUSTED_HOSTS or host in _load_always_trusted_hosts()


def _launch_process_safely(argv: List[str]) -> Any:
    kwargs: Dict[str, Any] = {"shell": False}
    if os.name == "nt" and hasattr(subprocess, "DETACHED_PROCESS"):
        kwargs["creationflags"] = subprocess.DETACHED_PROCESS
    return subprocess.Popen(argv, **kwargs)


def _verify_launched_process(
    proc: Any,
    display_name: str,
    allow_explorer_handoff: bool = False,
) -> Optional[str]:
    """Post-action verifier: fail honestly if a launched child exits immediately with non-zero code."""
    if proc is None:
        return None
    poll_fn = getattr(proc, "poll", None)
    if not callable(poll_fn):
        return None
    if type(proc).__name__ == "Popen":
        time.sleep(0.06)
    rc = poll_fn()
    if isinstance(rc, int) and not isinstance(rc, bool) and rc != 0:
        if allow_explorer_handoff and rc == 1:
            return None
        return f"Could not open {display_name}: process exited immediately with code {rc}."
    return None


def _open_url_safely(url: str) -> None:
    webbrowser.open(url, new=2)


def _validate_open_url(raw_target: str) -> str:
    candidate = (raw_target or "").strip().rstrip(".,;!?")
    match = _DOMAIN_OR_URL_RE.match(candidate)
    if not match:
        raise ValueError(f"Invalid website or URL target '{raw_target}'.")

    scheme = (match.group(1) or "https").lower()
    if scheme != "https":
        raise ValueError("Only HTTPS websites are allowed (insecure or local schemes blocked).")

    host = match.group(2).lower()
    if host in ("localhost", "localhost.localdomain") or host.endswith((".local", ".internal", ".localhost")):
        raise ValueError(f"Blocked internal hostname '{host}'.")

    try:
        ip_obj = ipaddress.ip_address(host)
        if ip_obj.is_private or ip_obj.is_loopback or ip_obj.is_link_local or ip_obj.is_reserved:
            raise ValueError(f"Blocked non-public IP '{host}'.")
    except ValueError as exc:
        if "Blocked non-public" in str(exc):
            raise

    normalized = candidate if candidate.lower().startswith("https://") else f"https://{candidate}"
    parsed = urlparse(normalized)
    if parsed.scheme != "https" or not parsed.netloc:
        raise ValueError("Invalid HTTPS URL.")
    return normalized


def _build_search_url(query: str, engine: str = "google") -> str:
    q = (query or "").strip()
    if not q:
        raise ValueError("Search query cannot be empty.")
    if engine == "youtube":
        return f"https://www.youtube.com/results?search_query={quote_plus(q)}"
    return f"https://www.google.com/search?q={quote_plus(q)}"


def _clean_phrase_key(target: str) -> str:
    tokens = re.sub(r"\s+", " ", (target or "").strip().lower()).split()
    noise_edge = {"the", "my", "a", "an", "app", "application", "folder", "directory", "site", "website", "please"}
    while tokens and tokens[0] in {"the", "my", "a", "an"}:
        tokens.pop(0)
    while tokens and tokens[-1] in noise_edge:
        tokens.pop()
    return " ".join(tokens)


def _fuzzy_match_key(candidate: str, choices: Dict[str, Any]) -> Tuple[Optional[str], float]:
    """Return best matching key and SequenceMatcher ratio against a code-defined dictionary."""
    if candidate in choices:
        return candidate, 1.0
    best_key: Optional[str] = None
    best_score = 0.0
    for key in choices:
        score = SequenceMatcher(None, candidate, key).ratio()
        if score > best_score:
            best_score = score
            best_key = key
    return best_key, best_score


def _extract_clause_action_target(clause: str) -> Tuple[Optional[str], Optional[str]]:
    """
    Parse a single clause into (verb_category, target).
    verb_category: 'open' | 'search' | None
    """
    raw = " ".join((clause or "").strip().split())
    if not raw:
        return None, None
    low = raw.lower()

    # Explicit YouTube URL embedded in a phrasing ("open https://youtu.be/... in youtube")
    url_in_yt = re.search(r"(https?://(?:www\.|m\.)?(?:youtube\.com|youtu\.be)/[^\s]+)", raw, flags=re.IGNORECASE)
    if url_in_yt:
        return ("open", url_in_yt.group(1).strip())

    # Online YouTube channel / video / play / watch intents:
    # - "open mrbeast youtube channel and play it"
    # - "open lofi beats video in youtube" / "open python tutorial on yt"
    # - "play lofi on youtube" / "watch python tutorial in youtube"
    # - "open youtube and play lofi" / "open youtube play lofi"
    m_yt_chan = re.match(
        r"^(?:please\s+|zara\s+)?(?:open|launch|start|play|watch|chalao)?\s*(.+?)\s+youtube\s+channel(?:\s+(?:and\s+)?play(?:\s+it)?)?$",
        raw,
        flags=re.IGNORECASE,
    )
    if m_yt_chan and m_yt_chan.group(1).strip():
        return ("play_yt", m_yt_chan.group(1).strip())

    m_yt_open_first = re.match(
        r"^(?:please\s+|zara\s+)?(?:open|launch)\s+(?:youtube|yt)\s+(?:(?:and|then)\s+)?(?:play|watch|search|chalao)\s+(.+)$",
        raw,
        flags=re.IGNORECASE,
    )
    if m_yt_open_first and m_yt_open_first.group(1).strip():
        return ("play_yt", m_yt_open_first.group(1).strip())

    m_yt_play = re.match(
        r"^(?:please\s+|zara\s+)?(?:open|play|watch|chalao)\s+(.+?)\s+(?:(?:on|in)\s+(?:youtube|yt)|(?:youtube|yt)\s+(?:pe|par))(?:\s+(?:please|karo|now))?$",
        raw,
        flags=re.IGNORECASE,
    )
    if m_yt_play and m_yt_play.group(1).strip():
        q = re.sub(r"\s+(?:video|videos|song|songs)$", "", m_yt_play.group(1).strip(), flags=re.IGNORECASE).strip()
        if not q or re.match(r"^(?:this|that|it|a|the|some)?(?:\s+(?:video|song|clip|one))?$", q, flags=re.IGNORECASE):
            return ("yt_missing_query", q or "this video")
        return ("play_yt", q)

    # Search imperatives
    m_search = re.match(
        r"^(?:please\s+|zara\s+)?(?:search|google|look\s+up)(?:\s+(?:the\s+web|web|on\s+google))?(?:\s+for)?\s+(.+)$",
        raw,
        flags=re.IGNORECASE,
    )
    if m_search:
        q = re.sub(r"\s+(?:karo|please)$", "", m_search.group(1).strip(), flags=re.IGNORECASE).strip()
        return ("search", q) if q else (None, None)

    m_yt = re.match(r"^youtube\s+(?:pe|par|on)?\s*(.+?)\s+(?:search\s+karo|search)$", raw, flags=re.IGNORECASE)
    if m_yt:
        return ("search_yt", m_yt.group(1).strip())

    # Open / launch prefixes (English + Hinglish)
    m_open_pre = re.match(
        r"^(?:please\s+|zara\s+)?(?:open|launch|start|run|kholo|chalao|chalu\s+karo)\s+(.+)$",
        raw,
        flags=re.IGNORECASE,
    )
    if m_open_pre:
        t = re.sub(r"\s+(?:please|karo|kholo|now)$", "", m_open_pre.group(1).strip(), flags=re.IGNORECASE).strip()
        return ("open", t) if t else (None, None)

    # Open / launch suffixes (Hinglish: "crome kholo", "crome chalu karo", "downloads open karo")
    m_open_suf = re.match(
        r"^(.+?)\s+(?:kholo|chalu\s+karo|open\s+karo|launch\s+karo|start\s+karo|chalao)$",
        raw,
        flags=re.IGNORECASE,
    )
    if m_open_suf:
        return ("open", m_open_suf.group(1).strip())

    # High-confidence typo in leading verb (e.g., "opan crome", "opne notepad", "launc chrome")
    parts = raw.split(None, 1)
    if len(parts) == 2 and len(parts[0]) >= 4:
        verb_tok = parts[0].lower()
        verb_choices = ("open", "launch", "start", "kholo")
        if max(SequenceMatcher(None, verb_tok, v).ratio() for v in verb_choices) >= 0.75:
            t = re.sub(r"\s+(?:please|karo|kholo|now)$", "", parts[1].strip(), flags=re.IGNORECASE).strip()
            return ("open", t) if t else (None, None)

    return None, None


def _resolve_single_clause(clause: str) -> Dict[str, Any]:
    """Classify one clause deterministically into step / suggestion / blocked / unknown / chat."""
    raw = " ".join((clause or "").strip().split())
    if not raw:
        return {"kind": "empty"}

    # Check explicit Level 3+ unsupported verbs (typing, clicking, deleting, email)
    for pattern, capability_label in _LEVEL3_VERB_LABELS:
        if pattern.match(raw):
            remainder = pattern.sub("", raw).strip()
            return {
                "kind": "level3_blocked",
                "capability": capability_label,
                "remainder": remainder,
                "raw": raw,
            }

    verb, raw_target = _extract_clause_action_target(raw)
    if not verb or not raw_target:
        return {"kind": "unmatched", "raw": raw}

    if _SHELL_OR_PATH_RE.search(raw_target):
        return {
            "kind": "rejected",
            "target": raw_target[:120],
            "reply": "Direct file paths and shell commands are not allowed. Use an allowed app or folder name.",
        }

    if verb == "yt_missing_query":
        return {
            "kind": "rejected",
            "target": "youtube_video",
            "reply": (
                "Tell me which YouTube video to open or paste its https://youtube.com link "
                "(for example: 'open lofi beats on youtube')."
            ),
        }

    if verb == "play_yt":
        url = _build_search_url(raw_target, engine="youtube")
        return {
            "kind": "step",
            "step": {
                "action": "open_url",
                "target": url,
                "display": f"Open & play \"{raw_target}\" on YouTube",
                "editable_query": raw_target,
                "search_engine": "youtube_play",
            },
        }

    if verb == "search_yt":
        url = _build_search_url(raw_target, engine="youtube")
        return {
            "kind": "step",
            "step": {
                "action": "open_url",
                "target": url,
                "display": f"Search YouTube for \"{raw_target}\"",
                "editable_query": raw_target,
                "search_engine": "youtube",
            },
        }

    if verb == "search":
        yt_on = re.match(r"^(.+?)\s+on\s+youtube$", raw_target, flags=re.IGNORECASE)
        if yt_on:
            q = yt_on.group(1).strip()
            url = _build_search_url(q, engine="youtube")
            return {
                "kind": "step",
                "step": {
                    "action": "open_url",
                    "target": url,
                    "display": f"Search YouTube for \"{q}\"",
                    "editable_query": q,
                    "search_engine": "youtube",
                },
            }
        url = _build_search_url(raw_target, engine="google")
        return {
            "kind": "step",
            "step": {
                "action": "open_url",
                "target": url,
                "display": f"Search Google for \"{raw_target}\"",
                "editable_query": raw_target,
                "search_engine": "google",
            },
        }

    # Explicit domain / URL in 'open'
    if _DOMAIN_OR_URL_RE.match(raw_target.strip().rstrip(".,;!?")):
        try:
            clean_url = _validate_open_url(raw_target)
        except ValueError as exc:
            return {"kind": "rejected", "target": raw_target[:120], "reply": str(exc)}
        return {
            "kind": "step",
            "step": {
                "action": "open_url",
                "target": clean_url,
                "display": f"Open {clean_url}",
                "editable_query": clean_url,
                "search_engine": "url",
            },
        }

    cleaned = _clean_phrase_key(raw_target)
    if not cleaned:
        return {"kind": "unmatched", "raw": raw}

    low_raw = raw_target.lower()
    if "folder" in low_raw or "directory" in low_raw:
        fkey, fscore = _fuzzy_match_key(cleaned, ALLOWED_FOLDERS)
        if fkey and fscore >= FUZZY_AUTO_THRESHOLD:
            disp, fpath = ALLOWED_FOLDERS[fkey]
            return {
                "kind": "step",
                "step": {
                    "action": "open_folder",
                    "target": fkey,
                    "folder_path": str(fpath),
                    "display": f"Open {disp} folder",
                },
            }
        if fkey and fscore >= FUZZY_SUGGEST_THRESHOLD:
            disp, _ = ALLOWED_FOLDERS[fkey]
            return {
                "kind": "did_you_mean",
                "target": cleaned,
                "suggestion_action": "open_folder",
                "suggestion_target": fkey,
                "suggestion_display": f"{disp} folder",
                "reply": f"Did you mean {disp} folder?",
            }
        return {
            "kind": "rejected",
            "target": cleaned,
            "reply": f"Folder '{cleaned}' is not in the allowed folders list yet.",
        }

    # Match allowlisted app (built-in + custom user-added) with typo tolerance
    merged_apps, merged_aliases = _get_effective_app_catalog()
    app_alias, app_score = _fuzzy_match_key(cleaned, merged_aliases)
    if app_alias and app_score >= FUZZY_AUTO_THRESHOLD:
        canonical = merged_aliases[app_alias]
        return {
            "kind": "step",
            "step": {
                "action": "open_app",
                "target": canonical,
                "display": f"Open {merged_apps[canonical]['display']}",
            },
        }

    # Match allowlisted safe website names (e.g., "open youtube", "open youtub", "open yt")
    site_alias, site_score = _fuzzy_match_key(cleaned, _OPEN_SITE_ALIASES)
    if site_alias and site_score >= FUZZY_AUTO_THRESHOLD:
        site_key = _OPEN_SITE_ALIASES[site_alias]
        disp, site_url = SITE_ALLOWLIST[site_key]
        return {
            "kind": "step",
            "step": {
                "action": "open_url",
                "target": site_url,
                "display": f"Open {disp} ({site_url})",
                "editable_query": site_url,
                "search_engine": "url",
            },
        }

    # Match allowlisted folder (exact alias match, or fuzzy match on canonical folder names)
    if cleaned in ALLOWED_FOLDERS:
        disp, fpath = ALLOWED_FOLDERS[cleaned]
        return {
            "kind": "step",
            "step": {
                "action": "open_folder",
                "target": cleaned,
                "folder_path": str(fpath),
                "display": f"Open {disp} folder",
            },
        }

    canonical_folders = {k: ALLOWED_FOLDERS[k] for k in ("downloads", "desktop", "documents", "pictures", "videos", "music")}
    folder_key, folder_score = _fuzzy_match_key(cleaned, canonical_folders)
    if folder_key and folder_score >= FUZZY_AUTO_THRESHOLD:
        disp, fpath = canonical_folders[folder_key]
        return {
            "kind": "step",
            "step": {
                "action": "open_folder",
                "target": folder_key,
                "folder_path": str(fpath),
                "display": f"Open {disp} folder",
            },
        }

    # Medium confidence typo -> ask user "Did you mean ...?" cleanly instead of guessing
    if app_alias and app_score >= FUZZY_SUGGEST_THRESHOLD and abs(len(cleaned) - len(app_alias)) <= 3:
        canonical = merged_aliases[app_alias]
        disp = merged_apps[canonical]["display"]
        return {
            "kind": "did_you_mean",
            "target": cleaned,
            "suggestion_action": "open_app",
            "suggestion_target": canonical,
            "suggestion_display": disp,
            "reply": f"Did you mean {disp}?",
        }
    if folder_key and folder_score >= FUZZY_SUGGEST_THRESHOLD and abs(len(cleaned) - len(folder_key)) <= 3:
        disp, _ = canonical_folders[folder_key]
        return {
            "kind": "did_you_mean",
            "target": cleaned,
            "suggestion_action": "open_folder",
            "suggestion_target": folder_key,
            "suggestion_display": f"{disp} folder",
            "reply": f"Did you mean {disp} folder?",
        }

    if len(cleaned.split()) <= 3:
        return {
            "kind": "unsupported_app",
            "target": cleaned,
            "reply": f"{raw_target.strip().title()} is not in the allowed app list yet. Would you like me to add it?",
        }

    return {"kind": "unmatched", "raw": raw}


def record_action_log(
    action: str,
    target: str,
    result: str,
    emit_timeline: bool = True,
) -> Optional[Dict[str, Any]]:
    with get_db_cursor() as cursor:
        cursor.execute(
            "INSERT INTO action_logs (action, target, result) VALUES (?, ?, ?)",
            (action, target[:200], result[:240]),
        )
        new_id = cursor.lastrowid
        cursor.execute(
            "DELETE FROM action_logs WHERE id NOT IN (SELECT id FROM action_logs ORDER BY id DESC LIMIT ?)",
            (MAX_ACTION_LOG_ROWS,),
        )
        cursor.execute(
            "SELECT id, action, target, result, created_at FROM action_logs WHERE id = ?",
            (new_id,),
        )
        row = cursor.fetchone()
    if emit_timeline:
        record_timeline_event(
            event_type=f"action_{action}",
            action=action,
            target=target,
            result=result,
            undoable=False,
        )
    return dict(row) if row else None


def list_action_logs(limit: int = 50) -> List[Dict[str, Any]]:
    safe_limit = max(1, min(limit, MAX_ACTION_LOG_ROWS))
    with get_db_cursor() as cursor:
        cursor.execute(
            "SELECT id, action, target, result, created_at FROM action_logs ORDER BY id DESC LIMIT ?",
            (safe_limit,),
        )
        return [dict(r) for r in cursor.fetchall()]


def _execute_validated_steps(steps: List[Dict[str, Any]]) -> Tuple[bool, List[str], List[Dict[str, Any]]]:
    """
    Execute validated Level 2 steps in order and log every step.
    When an allowlisted browser ('chrome' / 'edge') and one or more open_url steps
    appear in the same plan, open those URLs directly in that browser executable.
    """
    labels: List[str] = []
    logs: List[Dict[str, Any]] = []

    browser_step = next(
        (s for s in steps if s["action"] == "open_app" and s["target"] in ("chrome", "edge")),
        None,
    )
    paired_urls: List[str] = []
    if browser_step is not None:
        for s in steps:
            if s["action"] == "open_url":
                paired_urls.append(_validate_open_url(s["target"]))

    merged_apps, _ = _get_effective_app_catalog()
    for step in steps:
        action = step["action"]
        target = step["target"]

        try:
            if action == "open_app":
                spec = merged_apps.get(target)
                if not spec:
                    raise ValueError(f"App '{target}' is not allowed.")
                exe = resolve_allowlisted_app_executable(target)
                if not exe:
                    msg = f"Could not open {spec['display']}: application was not found on this PC."
                    log = record_action_log(action, target, "failed: executable not found")
                    if log:
                        logs.append(log)
                    return False, [msg], logs
                if browser_step is not None and step is browser_step and paired_urls:
                    proc = _launch_process_safely([exe, *paired_urls])
                elif spec.get("apps_folder_id") and Path(exe).name.lower() == "explorer.exe":
                    proc = _launch_process_safely([exe, f"shell:AppsFolder\\{spec['apps_folder_id']}"])
                else:
                    proc = _launch_process_safely([exe])
                verify_err = _verify_launched_process(
                    proc,
                    spec["display"],
                    allow_explorer_handoff=bool(spec.get("apps_folder_id")),
                )
                if verify_err:
                    log = record_action_log(action, target, f"failed: {verify_err}")
                    if log:
                        logs.append(log)
                    return False, [verify_err], logs
                log = record_action_log(action, target, "success")
                if log:
                    logs.append(log)
                labels.append(spec["display"])

            elif action == "open_folder":
                entry = ALLOWED_FOLDERS.get(target)
                if not entry:
                    raise ValueError(f"Folder '{target}' is not allowed.")
                disp, fpath = entry
                if not fpath.exists() or not fpath.is_dir():
                    msg = f"Could not open {disp} folder: folder does not exist."
                    log = record_action_log(action, target, "failed: folder missing")
                    if log:
                        logs.append(log)
                    return False, [msg], logs
                explorer_exe = resolve_allowlisted_app_executable("file explorer") or "explorer.exe"
                proc = _launch_process_safely([explorer_exe, str(fpath)])
                verify_err = _verify_launched_process(proc, f"{disp} folder")
                if verify_err:
                    log = record_action_log(action, target, f"failed: {verify_err}")
                    if log:
                        logs.append(log)
                    return False, [verify_err], logs
                log = record_action_log(action, target, "success")
                if log:
                    logs.append(log)
                labels.append(f"{disp} folder")

            elif action == "open_url":
                clean_url = _validate_open_url(target)
                # If browser_step already launched Chrome/Edge with this URL, avoid duplicate Edge/default-browser spawn
                if browser_step is None:
                    _open_url_safely(clean_url)
                log = record_action_log(action, clean_url, "success")
                if log:
                    logs.append(log)
                labels.append(clean_url)
        except Exception as exc:
            msg = f"Could not complete {target}: {exc}"
            log = record_action_log(action, target, f"failed: {exc}")
            if log:
                logs.append(log)
            return False, [msg], logs

    return True, labels, logs


def _format_opened_summary(labels: List[str]) -> str:
    if not labels:
        return "Done."
    if len(labels) == 1:
        return f"Opened {labels[0]}."
    if len(labels) == 2:
        return f"Opened {labels[0]} and {labels[1]}."
    return f"Opened {', '.join(labels[:-1])}, and {labels[-1]}."


def _store_pending_plan(steps: List[Dict[str, Any]]) -> str:
    plan_id = f"plan_{uuid.uuid4().hex[:10]}"
    if len(_PENDING_PLANS) >= 50:
        oldest_key = next(iter(_PENDING_PLANS))
        _PENDING_PLANS.pop(oldest_key, None)
    _PENDING_PLANS[plan_id] = {"steps": steps}
    return plan_id


def _looks_like_unclear_command(message: str) -> bool:
    raw = " ".join((message or "").strip().split())
    low = raw.lower()
    if not raw or raw.endswith("?") or low.startswith(_QUESTION_STARTS):
        return False
    if len(raw.split()) > 12:
        return False
    return any(low.startswith(h) for h in _AMBIGUOUS_HINTS)


def _validate_stage_b_json(raw_text: str, original_message: str) -> Optional[List[Dict[str, Any]]]:
    """Parse and strictly validate optional Stage B JSON against code allowlists."""
    text = (raw_text or "").strip()
    start = text.find("{")
    end = text.rfind("}")
    if start == -1 or end <= start:
        return None
    try:
        parsed = json.loads(text[start : end + 1])
    except Exception:
        return None
    if not isinstance(parsed, dict):
        return None
    if parsed.get("action") == "chat":
        return []

    try:
        model = StageBProposal(**parsed)
    except Exception:
        return None

    if not model.steps:
        return None

    validated: List[Dict[str, Any]] = []
    orig_low = original_message.lower()
    for step in model.steps[:4]:
        t = step.target.strip()
        if step.action == "open_app":
            canonical = APP_ALIASES.get(t.lower())
            if not canonical:
                return None
            validated.append({
                "action": "open_app",
                "target": canonical,
                "display": f"Open {APP_ALLOWLIST[canonical]['display']}",
            })
        elif step.action == "open_folder":
            fkey = t.lower()
            if fkey not in ALLOWED_FOLDERS:
                return None
            disp, fpath = ALLOWED_FOLDERS[fkey]
            validated.append({
                "action": "open_folder",
                "target": fkey,
                "folder_path": str(fpath),
                "display": f"Open {disp} folder",
            })
        elif step.action == "open_url":
            try:
                clean_url = _validate_open_url(t)
            except ValueError:
                return None
            host = urlparse(clean_url).hostname or ""
            # Ensure domain or query keyword came from user's message (prompt-injection / hallucination check)
            base_host = host.split(".")[0]
            if host not in orig_low and base_host not in orig_low:
                return None
            validated.append({
                "action": "open_url",
                "target": clean_url,
                "display": f"Open {clean_url}",
                "editable_query": clean_url,
                "search_engine": "url",
            })
    return validated


async def _propose_stage_b_steps(message: str) -> Optional[List[Dict[str, Any]]]:
    """Optional Stage B classifier for unclear imperative phrasing only; fails closed to chat."""
    factory = AIProviderFactory.get_instance()
    if factory.coordinator.is_locked:
        return None
    provider = await factory.get_active_provider()
    if getattr(provider, "provider_id", "mock") == "mock":
        return None

    prompt = (
        "Classify the user message strictly as JSON with NO markdown or extra text.\n"
        'Schema: {"steps":[{"action":"open_app|open_folder|open_url","target":"..."}]} OR {"action":"chat"}.\n'
        f"Allowed open_app targets: {', '.join(sorted(APP_ALLOWLIST.keys()))}.\n"
        "Allowed open_folder targets: downloads, desktop, documents, pictures, videos, music.\n"
        f"Message: {message}"
    )
    try:
        router_model = "gemma3:1b"
        try:
            installed_list = await factory.embedded_provider.list_models() if await factory.embedded_provider.is_available() else await provider.list_models()
            if any(m.get("name") == "qwen2.5:0.5b" for m in installed_list):
                router_model = "qwen2.5:0.5b"
        except Exception:
            pass
        res = await provider.generate_response(
            messages=[{"role": "user", "content": prompt}],
            model_name=router_model,
            temperature=0.0,
            max_tokens=64,
        )
    except Exception:
        return None
    return _validate_stage_b_json(res.get("reply", ""), message)


def _detect_file_organizer_intent(raw_cmd: str) -> Optional[Dict[str, Any]]:
    """
    Detect explicit user-typed file organization or undo requests inside allowlisted folders.
    Always produces a Preview Plan requiring single-click Approve before any file moves.
    """
    low = (raw_cmd or "").strip().lower()
    if not low or _SHELL_OR_PATH_RE.search(low):
        return None

    # 1) Explicit Undo request: "undo last organize", "undo file sort", "undo folder organization"
    if re.search(r"\bundo\b.*\b(?:organize|organise|sort|sorting|move|files?|folder|batch|last)\b", low):
        plan_id = _store_pending_plan([
            {
                "action": "open_folder",
                "target": "downloads",
                "display": "Restore files from latest unexpired organization batch (24h Undo)",
            }
        ])
        _PENDING_PLANS[plan_id]["kind"] = "undo_organize"
        return {
            "handled": True,
            "executed": False,
            "mode": "plan_pending",
            "plan_id": plan_id,
            "steps": _PENDING_PLANS[plan_id]["steps"],
            "reply": "Ready to restore files from your latest organization batch cleanly. Approve below to undo.",
        }

    # 2) Explicit File Organization request (Downloads, Desktop, Documents, Pictures, Videos, Music)
    has_org_verb = bool(
        re.search(r"\b(?:organize|organise|sort|arrange|tidy|clean\s+up|group|put\s+all)\b", low)
    )
    has_game_bucket = bool(re.search(r"\b(?:games?|game\s+files?)\b.*\b(?:one\s+(?:file|folder)|games?\s+folder|games?)\b", low))
    if not (has_org_verb or has_game_bucket):
        return None

    folder_key = "downloads"
    for candidate in ("downloads", "download", "desktop", "documents", "document", "pictures", "photos", "videos", "music"):
        if re.search(rf"\b{candidate}\b", low):
            folder_key = candidate
            break
    else:
        # Must mention folder/files/games explicitly if no specific allowlisted folder name was given
        if not re.search(r"\b(?:files?|folder|games?)\b", low):
            return None

    filter_kw: Optional[str] = None
    target_sub: Optional[str] = None
    if re.search(r"\b(?:games?|gaming)\b", low):
        filter_kw = "games"
        target_sub = "Games"

    try:
        preview = preview_organize(folder_key=folder_key, filter_keyword=filter_kw, target_subfolder=target_sub)
    except ValueError as exc:
        return {"handled": True, "executed": False, "mode": "failed", "reply": str(exc)}

    if not preview.get("has_changes"):
        return {
            "handled": True,
            "executed": False,
            "mode": "executed",
            "reply": preview["reply"],
        }

    moves = preview["moves"]
    preview_steps = [
        {
            "action": "open_folder",
            "target": preview["folder_key"],
            "display": f"Move {m['filename']} → {m['category']}/",
        }
        for m in moves[:6]
    ]
    if len(moves) > 6:
        preview_steps.append({
            "action": "open_folder",
            "target": preview["folder_key"],
            "display": f"...and {len(moves) - 6} more file(s) inside {preview['folder_display']}",
        })

    plan_id = preview["plan_id"]
    _PENDING_PLANS[plan_id] = {
        "kind": "organize_plan",
        "steps": preview_steps,
        "created_at": time.time(),
    }
    return {
        "handled": True,
        "executed": False,
        "mode": "plan_pending",
        "plan_id": plan_id,
        "steps": preview_steps,
        "reply": preview["reply"],
    }


def _detect_desktop_uia_intent(raw_cmd: str) -> Optional[Dict[str, Any]]:
    """
    Detect explicit user-typed window focus or UI control inspection intents
    matching live allowlisted Windows applications.
    """
    low = (raw_cmd or "").strip().lower()
    if not low or _SHELL_OR_PATH_RE.search(low):
        return None

    # 1) "list open windows" / "show allowlisted windows"
    if re.search(r"\b(?:list|show)\s+(?:open\s+|active\s+|allowlisted\s+)?windows\b", low):
        wins = list_allowlisted_windows(limit=15)
        if not wins:
            return {"handled": True, "executed": True, "mode": "executed", "reply": "No allowlisted visible windows detected right now."}
        lines = [f"Allowlisted open windows ({len(wins)}):"]
        for w in wins[:8]:
            lines.append(f"- {w['exe_name']} (HWND {w['hwnd']}, PID {w['pid']}): {w['title']}")
        return {"handled": True, "executed": True, "mode": "executed", "reply": "\n".join(lines)}

    # 2) "inspect <app> window" / "list controls in <app>"
    inspect_m = re.match(
        r"^(?:inspect|read\s+controls\s+(?:in|of)|list\s+controls\s+(?:in|of))\s+(?:the\s+)?([a-z0-9 ._-]+?)(?:\s+window)?$",
        low,
    )
    if inspect_m:
        app_hint = inspect_m.group(1).strip()
        wins = list_allowlisted_windows(limit=25)
        hit = next((w for w in wins if app_hint in w["exe_name"].lower() or app_hint in w["title"].lower()), None)
        if not hit:
            return {"handled": True, "executed": False, "mode": "failed", "reply": f"No visible allowlisted window matching '{app_hint}' is currently open."}
        try:
            res = inspect_window_controls(hit["hwnd"], max_controls=15)
            ctrls = res["controls"]
            preview_lines = [f"- {c['control_type']}: {c['name']}" for c in ctrls[:10]]
            return {
                "handled": True,
                "executed": True,
                "mode": "executed",
                "reply": (
                    f"Inspected {hit['exe_name']} ({hit['title']}) [ui_tree quarantined data, {res['controls_count']} controls]:\n"
                    + ("\n".join(preview_lines) if preview_lines else "No named controls exposed.")
                ),
            }
        except UIAAccessDeniedError as exc:
            return {"handled": True, "executed": False, "mode": "failed", "reply": str(exc)}

    # 3) "focus <app> window" / "switch to <app> window"
    focus_m = re.match(
        r"^(?:focus|switch\s+to|bring\s+to\s+front)\s+(?:the\s+)?([a-z0-9 ._-]+?)(?:\s+window)?$",
        low,
    )
    if focus_m:
        app_hint = focus_m.group(1).strip()
        wins = list_allowlisted_windows(limit=25)
        hit = next((w for w in wins if app_hint in w["exe_name"].lower() or app_hint in w["title"].lower()), None)
        if not hit:
            return {"handled": True, "executed": False, "mode": "failed", "reply": f"No visible allowlisted window matching '{app_hint}' found."}
        staged = stage_uia_action(hit["hwnd"], action="focus_window", input_source="user_typed")
        _PENDING_PLANS[staged["plan_id"]] = {
            "kind": "uia_plan",
            "steps": staged["steps"],
            "created_at": time.time(),
        }
        return staged

    return None


async def route_level2_message(message: str, input_source: str = "unknown") -> Dict[str, Any]:
    """
    Main Level 2 router executed BEFORE chat streaming.
    Handles typos, Hinglish, multi-step plans, single-card web permissions, and Level 3+ one-line blocks.
    """
    if input_source != "user_typed":
        return {"handled": False, "mode": "chat", "reason": "non_user_typed_input"}

    raw = " ".join((message or "").strip().split())
    if not raw:
        return {"handled": False, "mode": "chat"}

    # Strip polite conversational wrappers ("can you open...", "hey nexus please...")
    raw_cmd = _POLITE_PREFIX_RE.sub("", raw).strip() or raw
    low = raw_cmd.lower()
    if raw_cmd.endswith("?") or low.startswith(_QUESTION_STARTS):
        return {"handled": False, "mode": "chat"}

    org_intent = _detect_file_organizer_intent(raw_cmd)
    if org_intent is not None:
        return org_intent

    uia_intent = _detect_desktop_uia_intent(raw_cmd)
    if uia_intent is not None:
        return uia_intent

    # Direct YouTube auto-play / search (resolves exact watch?v=... URL when playing):
    yt_play_match = (
        re.match(
            r"^(?:open|launch|go\s+to)?\s*(?:youtube|you\s+tube|youtub|yt)\s+(?:(?:and|then)\s+)?(?:play|watch|search|sarch|find|chalao)\s+(?:for\s+)?(.+?)(?:\s+(?:and|then)\s+play(?:\s+it|\s+video|\s+song)?)?$",
            raw_cmd,
            flags=re.IGNORECASE,
        )
        or re.match(
            r"^(?:play|watch)\s+(?:video\s+|song\s+)?(.+?)\s+(?:on|in)\s+(?:youtube|you\s+tube|youtub|yt)$",
            raw_cmd,
            flags=re.IGNORECASE,
        )
    )
    if yt_play_match:
        yt_query = yt_play_match.group(1).strip(" \"'.,")
        if yt_query:
            yt_url = resolve_youtube_play_url(yt_query)
            try:
                _open_url_safely(yt_url)
                is_watch = "watch?v=" in yt_url
                reply = (
                    f"Opened & playing \"{yt_query}\" on YouTube."
                    if is_watch
                    else f"Opened YouTube search for \"{yt_query}\" (could not resolve direct video URL)."
                )
                log = record_action_log("open_url", yt_url, reply)
                return {
                    "handled": True,
                    "executed": True,
                    "mode": "executed",
                    "action": "open_url",
                    "target": yt_url,
                    "reply": reply,
                    "log": log,
                }
            except Exception as exc:
                return {
                    "handled": True,
                    "executed": False,
                    "mode": "failed",
                    "action": "open_url",
                    "target": yt_url,
                    "reply": f"Could not open YouTube: {exc}",
                }

    # Direct Spotify Web search / play (no .exe required):
    # e.g. "open spotify and search star boy and play song", "play star boy on spotify", "spotfy on web search star boy"
    spotify_match = (
        re.match(
            r"^(?:open|launch|go\s+to)?\s*(?:spot(?:i|y)?fy)(?:\s+on\s+(?:the\s+)?web|\s+web)?\s+(?:(?:and|then)\s+)?(?:search|sarch|find|play|listen(?:\s+to)?)\s+(?:for\s+)?(.+?)(?:\s+(?:and|then)\s+play(?:\s+(?:the\s+)?song|\s+it)?)?$",
            raw_cmd,
            flags=re.IGNORECASE,
        )
        or re.match(
            r"^(?:play|search|sarch|find|listen(?:\s+to)?)\s+(?:song\s+)?(.+?)\s+(?:on|in)\s+(?:spot(?:i|y)?fy)(?:\s+web)?$",
            raw_cmd,
            flags=re.IGNORECASE,
        )
    )
    if spotify_match:
        from urllib.parse import quote_plus
        song_query = spotify_match.group(1).strip(" \"'.,")
        if song_query:
            spotify_url = f"https://open.spotify.com/search/{quote_plus(song_query)}"
            try:
                _open_url_safely(spotify_url)
                reply = (
                    f"Opened Spotify Web search for \"{song_query}\". "
                    "Note: Spotify Web blocks URL-only auto-play (login/DRM) — "
                    f"say \"play {song_query} on youtube\" to auto-play right away."
                )
                log = record_action_log("open_url", spotify_url, reply)
                return {
                    "handled": True,
                    "executed": True,
                    "mode": "executed",
                    "action": "open_url",
                    "target": spotify_url,
                    "reply": reply,
                    "log": log,
                }
            except Exception as exc:
                return {
                    "handled": True,
                    "executed": False,
                    "mode": "failed",
                    "action": "open_url",
                    "target": spotify_url,
                    "reply": f"Could not open Spotify Web: {exc}",
                }

    # Keep 'open youtube and play <query>' together as a single online YouTube intent
    if re.match(r"^(?:open|launch)\s+(?:youtube|yt)\s+(?:(?:and|then)\s+)?(?:play|watch|search|chalao)\s+.+$", raw_cmd, flags=re.IGNORECASE):
        clauses = [raw_cmd]
    else:
        clauses = [c.strip() for c in _CLAUSE_SPLIT_RE.split(raw_cmd) if c and c.strip()]
    resolved_clauses = [_resolve_single_clause(c) for c in clauses]

    # Single-clause rejections / unsupported app / typo confirmation
    for item in resolved_clauses:
        if item["kind"] == "rejected":
            log = record_action_log("rejected", item["target"], item["reply"])
            return {
                "handled": True,
                "executed": False,
                "mode": "rejected",
                "action": "rejected",
                "target": item["target"],
                "reply": item["reply"],
                "log": log,
            }

    # If ANY clause asks for Level 3+ (typing, clicking, deleting, sending email): NEVER fall back to chat!
    blocked_items = [c for c in resolved_clauses if c["kind"] == "level3_blocked"]
    if blocked_items:
        cap = blocked_items[0]["capability"]
        remainder = blocked_items[0]["remainder"]
        valid_steps = [c["step"] for c in resolved_clauses if c["kind"] == "step"]
        has_browser = any(s["action"] == "open_app" and s["target"] in ("chrome", "edge") for s in valid_steps)

        if cap == "typing" and remainder and (has_browser or len(resolved_clauses) == 1):
            safe_steps = list(valid_steps)
            if not safe_steps:
                safe_steps.append({"action": "open_app", "target": "chrome", "display": "Open Chrome"})

            # If what the user wanted to type is a known safe site (e.g., "youtub" -> YouTube),
            # open that HTTPS URL directly in the browser instead of a generic search.
            rem_cleaned = _clean_phrase_key(remainder)
            site_key, site_score = _fuzzy_match_key(rem_cleaned, SITE_ALLOWLIST)
            if site_key and site_score >= FUZZY_AUTO_THRESHOLD:
                disp, site_url = SITE_ALLOWLIST[site_key]
                safe_steps.append({
                    "action": "open_url",
                    "target": site_url,
                    "display": f"Open {disp} ({site_url})",
                    "editable_query": site_url,
                    "search_engine": "url",
                })
                msg = f"I can't do {cap} yet. Click Approve below to open Chrome straight to {disp}."
            else:
                safe_steps.append({
                    "action": "open_url",
                    "target": _build_search_url(remainder, engine="google"),
                    "display": f"Search Google for \"{remainder}\"",
                    "editable_query": remainder,
                    "search_engine": "google",
                })
                msg = f"I can't do {cap} yet. Safe alternative ready below: search for \"{remainder}\" directly."

            plan_id = _store_pending_plan(safe_steps)
            log = record_action_log("rejected", f"{cap}: {remainder}", msg)
            return {
                "handled": True,
                "executed": False,
                "mode": "plan_pending",
                "plan_id": plan_id,
                "steps": safe_steps,
                "reply": msg,
                "log": log,
            }

        msg = f"I can't do {cap} yet. Use an allowed open command (Chrome, Edge, VS Code, Notepad, Downloads, or an HTTPS site)."
        log = record_action_log("rejected", blocked_items[0]["raw"][:120], msg)
        return {
            "handled": True,
            "executed": False,
            "mode": "blocked_level3",
            "reply": msg,
            "log": log,
        }

    # Unknown app / typo suggestion (single or compound)
    for item in resolved_clauses:
        if item["kind"] == "did_you_mean":
            log = record_action_log("rejected", item["target"], item["reply"])
            return {
                "handled": True,
                "executed": False,
                "mode": "needs_confirmation",
                "reply": item["reply"],
                "suggestion": {
                    "action": item["suggestion_action"],
                    "target": item["suggestion_target"],
                    "display": item["suggestion_display"],
                },
                "log": log,
            }
        if item["kind"] == "unsupported_app":
            log = record_action_log("rejected", item["target"], item["reply"])
            return {
                "handled": True,
                "executed": False,
                "mode": "unsupported_app",
                "target": item["target"],
                "reply": item["reply"],
                "log": log,
            }

    steps = [c["step"] for c in resolved_clauses if c["kind"] == "step"]
    unmatched = [c for c in resolved_clauses if c["kind"] == "unmatched"]

    # If ALL clauses matched valid Level 2 steps cleanly:
    if steps and not unmatched:
        needs_web_approval = any(s["action"] == "open_url" and not is_step_preapproved(s) for s in steps)
        if needs_web_approval:
            plan_id = _store_pending_plan(steps)
            step_summary = " → ".join(s["display"] for s in steps)
            return {
                "handled": True,
                "executed": False,
                "mode": "plan_pending",
                "plan_id": plan_id,
                "steps": steps,
                "reply": f"Ready to run: {step_summary}. Approve below to open.",
            }

        for step in steps:
            if step["action"] == "open_url" and step.get("search_engine") == "youtube_play":
                q = step.get("editable_query") or ""
                if q:
                    step["target"] = resolve_youtube_play_url(q)

        ok, labels, logs = _execute_validated_steps(steps)
        return {
            "handled": True,
            "executed": ok,
            "mode": "executed" if ok else "failed",
            "action": steps[0]["action"],
            "target": steps[0]["target"],
            "reply": _format_opened_summary(labels) if ok else labels[0],
            "log": logs[-1] if logs else None,
            "logs": logs,
        }

    # Unmatched: try bounded Stage B JSON classifier ONLY for unclear command-like phrases
    if _looks_like_unclear_command(raw):
        stage_b_steps = await _propose_stage_b_steps(raw)
        if stage_b_steps:
            has_web = any(s["action"] == "open_url" for s in stage_b_steps)
            if has_web:
                plan_id = _store_pending_plan(stage_b_steps)
                return {
                    "handled": True,
                    "executed": False,
                    "mode": "plan_pending",
                    "plan_id": plan_id,
                    "steps": stage_b_steps,
                    "reply": "Ready to run: " + " → ".join(s["display"] for s in stage_b_steps) + ".",
                }
            ok, labels, logs = _execute_validated_steps(stage_b_steps)
            return {
                "handled": True,
                "executed": ok,
                "mode": "executed" if ok else "failed",
                "reply": _format_opened_summary(labels) if ok else labels[0],
                "logs": logs,
            }

    return {"handled": False, "mode": "chat"}


def execute_pending_plan(
    plan_id: str,
    approved: bool,
    edited_query: Optional[str] = None,
    scope: str = "once",
) -> Dict[str, Any]:
    """Execute or deny a staged multi-step web plan cleanly with server-side re-validation."""
    if scope not in ("once", "session", "always"):
        raise ValueError("Approval scope must be 'once', 'session', or 'always'.")

    plan = _PENDING_PLANS.pop(plan_id, None)
    if not plan:
        raise KeyError("Plan not found or already executed.")

    plan_kind = plan.get("kind")
    if plan_kind == "organize_plan":
        res = execute_organize_plan(plan_id, approved=approved)
        return {
            "handled": True,
            "executed": bool(res.get("executed")),
            "mode": res.get("mode", "executed" if approved else "denied"),
            "reply": res.get("reply", ""),
            "batch_id": res.get("batch_id"),
            "approval_scope": "once",
        }
    if plan_kind == "uia_plan":
        res = execute_uia_plan(plan_id, approved=approved)
        return {
            "handled": True,
            "executed": bool(res.get("executed")),
            "mode": res.get("mode", "executed" if approved else "denied"),
            "reply": res.get("reply", ""),
            "approval_scope": "once",
        }
    if plan_kind == "undo_organize":
        if not approved:
            record_action_log("rejected", "undo_organize", "denied by user")
            return {"handled": True, "executed": False, "mode": "denied", "reply": "Cancelled undo."}
        try:
            res = undo_organize_batch()
            return {
                "handled": True,
                "executed": bool(res.get("undone")),
                "mode": "executed" if res.get("undone") else "failed",
                "reply": res.get("reply", "Restored files."),
                "batch_id": res.get("batch_id"),
                "approval_scope": "once",
            }
        except KeyError as exc:
            return {
                "handled": True,
                "executed": False,
                "mode": "failed",
                "reply": str(exc),
                "approval_scope": "once",
            }

    if not approved:
        record_action_log("open_url", plan_id, "denied by user")
        return {"handled": True, "executed": False, "mode": "denied", "reply": "Cancelled."}

    steps = [dict(s) for s in plan["steps"]]
    if edited_query is not None and edited_query.strip():
        clean_edit = edited_query.strip()
        for step in steps:
            if step["action"] == "open_url":
                engine = step.get("search_engine", "google")
                if engine == "url" or _DOMAIN_OR_URL_RE.match(clean_edit):
                    step["target"] = _validate_open_url(clean_edit)
                elif engine == "youtube_play":
                    step["editable_query"] = clean_edit
                    step["target"] = _build_search_url(clean_edit, engine="youtube")
                else:
                    step["target"] = _build_search_url(clean_edit, engine=engine)

    # For approved youtube_play steps, resolve exact auto-play watch?v=... URL cleanly
    for step in steps:
        if step["action"] == "open_url" and step.get("search_engine") == "youtube_play":
            q = step.get("editable_query") or ""
            if q:
                step["target"] = resolve_youtube_play_url(q)

    ok, labels, logs = _execute_validated_steps(steps)
    trusted_added: List[str] = []
    if ok and scope in ("session", "always"):
        for step in steps:
            if step["action"] == "open_url":
                host = grant_trusted_web_host(step["target"], scope)
                if host and host not in trusted_added:
                    trusted_added.append(host)

    return {
        "handled": True,
        "executed": ok,
        "mode": "executed" if ok else "failed",
        "reply": _format_opened_summary(labels) if ok else labels[0],
        "logs": logs,
        "approval_scope": scope,
        "trusted_hosts_added": trusted_added,
    }


def execute_confirmed_suggestion(action: str, target: str) -> Dict[str, Any]:
    """Execute a 'Did you mean ...?' suggestion explicitly confirmed by user click."""
    merged_apps, _ = _get_effective_app_catalog()
    if action == "open_app" and target in merged_apps:
        step = {"action": "open_app", "target": target}
    elif action == "open_folder" and target in ALLOWED_FOLDERS:
        step = {"action": "open_folder", "target": target}
    else:
        raise ValueError("Suggested target is not allowlisted.")

    ok, labels, logs = _execute_validated_steps([step])
    return {
        "handled": True,
        "executed": ok,
        "mode": "executed" if ok else "failed",
        "reply": _format_opened_summary(labels) if ok else labels[0],
        "log": logs[-1] if logs else None,
    }
