"""
Declarative Versioned Skills Registry Service (Master Plan Batch 9).

Security & Sandbox Guarantees:
- Versioned manifest schema (`schema_version == 1`).
- Strictly declarative: arbitrary executable code plugins (`script`, `code`, `entrypoint`,
  `command`, arbitrary shell strings) are blocked until a separate sandbox process with
  permission prompts and an "unreviewed" warning is designed and approved.
- Permissions and declared actions are validated against NEXUS allowlists at install and run time.
"""
from __future__ import annotations

import json
import re
from typing import Any, Dict, List, Literal, Optional
import uuid

from pydantic import BaseModel, Field

from app.db.database import get_db_cursor
from app.services.actions import _execute_validated_steps
from app.services.routines import validate_routine_steps
from app.services.timeline import record_timeline_event

SUPPORTED_SCHEMA_VERSION = 1

ALLOWLISTED_SKILL_PERMISSIONS = (
    "level2_open_app",
    "level2_open_folder",
    "level2_open_url",
    "read_workspace",
    "free_tool_query",
    "memory_read",
)

FORBIDDEN_CODE_KEYS = {
    "entrypoint",
    "script",
    "code",
    "exec",
    "command",
    "shell",
    "python",
    "js",
    "wasm",
    "binary",
    "plugin_code",
}

_NAME_RE = re.compile(r"^[a-z0-9][a-z0-9_-]{1,47}$")
_SEMVER_RE = re.compile(r"^\d+\.\d+\.\d+(?:-[A-Za-z0-9.-]+)?$")

BUILTIN_SKILL_TEMPLATES: List[Dict[str, Any]] = [
    {
        "schema_version": 1,
        "name": "coding-launch-pack",
        "display_name": "Coding Workspace Pack",
        "version": "1.0.0",
        "author": "nexus-builtin",
        "description": "Declarative shortcuts to launch VS Code or inspect local docs URLs.",
        "permissions": ["level2_open_app", "level2_open_url"],
        "actions": [
            {
                "id": "open_vscode",
                "label": "Open VS Code",
                "action": "open_app",
                "target": "vscode",
            },
            {
                "id": "open_python_docs",
                "label": "Open Python 3 Docs",
                "action": "open_url",
                "target": "https://docs.python.org/3/",
            },
        ],
    },
    {
        "schema_version": 1,
        "name": "daily-desk-pack",
        "display_name": "Daily Desk Shortcuts",
        "version": "1.0.0",
        "author": "nexus-builtin",
        "description": "Quickly open Downloads or Notepad using Level 2 allowlisted launchers.",
        "permissions": ["level2_open_app", "level2_open_folder"],
        "actions": [
            {
                "id": "open_downloads",
                "label": "Open Downloads Folder",
                "action": "open_folder",
                "target": "downloads",
            },
            {
                "id": "open_notepad",
                "label": "Open Notepad",
                "action": "open_app",
                "target": "notepad",
            },
        ],
    },
]


class SkillActionManifest(BaseModel):
    id: str
    label: str
    action: Literal["open_app", "open_folder", "open_url"]
    target: str


class SkillManifestV1(BaseModel):
    schema_version: int = 1
    name: str
    display_name: str
    version: str
    description: str = ""
    author: str = "community"
    permissions: List[str] = Field(default_factory=list)
    actions: List[SkillActionManifest] = Field(default_factory=list)


def _scan_forbidden_code_keys(obj: Any) -> Optional[str]:
    if isinstance(obj, dict):
        for k, v in obj.items():
            if str(k).strip().lower() in FORBIDDEN_CODE_KEYS:
                return str(k)
            nested = _scan_forbidden_code_keys(v)
            if nested:
                return nested
    elif isinstance(obj, list):
        for item in obj:
            nested = _scan_forbidden_code_keys(item)
            if nested:
                return nested
    return None


def validate_skill_manifest(raw_manifest: Dict[str, Any]) -> Dict[str, Any]:
    """Validate declarative v1 skill manifest schema, permissions, and allowlisted actions."""
    if not isinstance(raw_manifest, dict):
        raise ValueError("Skill manifest must be a JSON object.")

    forbidden_key = _scan_forbidden_code_keys(raw_manifest)
    if forbidden_key:
        raise ValueError(
            f"Rejected arbitrary code field '{forbidden_key}': code plugins are disabled until "
            "an isolated sandbox process with permission prompts is designed and approved."
        )

    sv = raw_manifest.get("schema_version")
    if sv != SUPPORTED_SCHEMA_VERSION:
        raise ValueError(
            f"Unsupported skill schema_version '{sv}'. Expected version {SUPPORTED_SCHEMA_VERSION}."
        )

    try:
        parsed = SkillManifestV1(**raw_manifest)
    except Exception as exc:
        raise ValueError(f"Invalid skill manifest fields: {exc}") from exc

    clean_name = parsed.name.strip().lower()
    if not _NAME_RE.match(clean_name):
        raise ValueError("Skill name must be lowercase alphanumeric/hyphen/underscore (2-48 chars).")
    if not _SEMVER_RE.match(parsed.version.strip()):
        raise ValueError("Skill version must follow semantic versioning (e.g. 1.0.0).")

    clean_perms: List[str] = []
    for p in parsed.permissions:
        perm = str(p).strip()
        if perm not in ALLOWLISTED_SKILL_PERMISSIONS:
            raise ValueError(f"Permission '{perm}' is not in the allowlisted declarative skill permissions.")
        if perm not in clean_perms:
            clean_perms.append(perm)

    if not parsed.actions:
        raise ValueError("Declarative skill must declare at least one allowlisted action.")
    if len(parsed.actions) > 10:
        raise ValueError("Skills may declare at most 10 actions.")

    raw_steps = [{"action": a.action, "target": a.target} for a in parsed.actions]
    validated_steps = validate_routine_steps(raw_steps)

    # Ensure manifest explicitly requests the permission required for each declared action
    req_perm_map = {
        "open_app": "level2_open_app",
        "open_folder": "level2_open_folder",
        "open_url": "level2_open_url",
    }
    norm_actions: List[Dict[str, str]] = []
    seen_ids: set[str] = set()
    for orig, val_step in zip(parsed.actions, validated_steps):
        aid = re.sub(r"[^a-z0-9_-]+", "", orig.id.strip().lower())[:40]
        if not aid or aid in seen_ids:
            raise ValueError(f"Duplicate or invalid skill action id '{orig.id}'.")
        seen_ids.add(aid)
        needed = req_perm_map[val_step["action"]]
        if needed not in clean_perms:
            raise ValueError(f"Skill action '{aid}' requires permission '{needed}' to be declared.")
        norm_actions.append({
            "id": aid,
            "label": " ".join(orig.label.strip().split())[:64] or val_step["display"],
            "action": val_step["action"],
            "target": val_step["target"],
            "display": val_step["display"],
        })

    return {
        "schema_version": SUPPORTED_SCHEMA_VERSION,
        "name": clean_name,
        "display_name": " ".join(parsed.display_name.strip().split())[:64] or clean_name,
        "version": parsed.version.strip(),
        "description": " ".join(parsed.description.strip().split())[:220],
        "author": " ".join(parsed.author.strip().split())[:64] or "community",
        "permissions": clean_perms,
        "actions": norm_actions,
    }


def _row_to_skill(row: Any) -> Dict[str, Any]:
    d = dict(row)
    try:
        d["permissions"] = json.loads(d.pop("permissions_json", "[]") or "[]")
    except Exception:
        d["permissions"] = []
    try:
        d["manifest"] = json.loads(d.pop("manifest_json", "{}") or "{}")
    except Exception:
        d["manifest"] = {}
    d["enabled"] = bool(d.get("enabled", 1))
    d["actions"] = d["manifest"].get("actions", [])
    return d


def list_skills() -> Dict[str, Any]:
    with get_db_cursor() as cursor:
        cursor.execute(
            """
            SELECT id, skill_name, version, schema_version, display_name, description,
                   author, permissions_json, manifest_json, enabled, trust_level, installed_at, updated_at
            FROM installed_skills
            ORDER BY datetime(installed_at) DESC
            """
        )
        rows = [_row_to_skill(r) for r in cursor.fetchall()]

    return {
        "skills": rows,
        "templates": BUILTIN_SKILL_TEMPLATES,
        "schema_version": SUPPORTED_SCHEMA_VERSION,
        "arbitrary_code_plugins_allowed": False,
        "sandbox_notice": (
            "Declarative allowlisted skills only (v1 schema). Arbitrary code plugins remain "
            "disabled until an isolated sandbox process with permission prompts is designed and approved."
        ),
    }


def install_skill(
    manifest: Dict[str, Any],
    approved: bool,
    input_source: str,
) -> Dict[str, Any]:
    if input_source != "user_typed":
        raise ValueError("Skill installation requires explicit user action inside the NEXUS UI.")
    if not approved:
        raise PermissionError("Explicit user approval is required before installing a skill.")

    normalized = validate_skill_manifest(manifest)
    perms_json = json.dumps(normalized["permissions"])
    manifest_json = json.dumps(normalized)

    with get_db_cursor() as cursor:
        cursor.execute("SELECT id FROM installed_skills WHERE skill_name = ?", (normalized["name"],))
        existing = cursor.fetchone()
        if existing:
            skill_id = existing["id"]
            cursor.execute(
                """
                UPDATE installed_skills
                SET version = ?, schema_version = ?, display_name = ?, description = ?,
                    author = ?, permissions_json = ?, manifest_json = ?, enabled = 1,
                    updated_at = CURRENT_TIMESTAMP
                WHERE id = ?
                """,
                (
                    normalized["version"],
                    normalized["schema_version"],
                    normalized["display_name"],
                    normalized["description"],
                    normalized["author"],
                    perms_json,
                    manifest_json,
                    skill_id,
                ),
            )
        else:
            skill_id = f"skl_{uuid.uuid4().hex[:10]}"
            cursor.execute(
                """
                INSERT INTO installed_skills (
                    id, skill_name, version, schema_version, display_name, description,
                    author, permissions_json, manifest_json, enabled, trust_level
                ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, 1, 'declarative_verified')
                """,
                (
                    skill_id,
                    normalized["name"],
                    normalized["version"],
                    normalized["schema_version"],
                    normalized["display_name"],
                    normalized["description"],
                    normalized["author"],
                    perms_json,
                    manifest_json,
                ),
            )
        cursor.execute(
            """
            SELECT id, skill_name, version, schema_version, display_name, description,
                   author, permissions_json, manifest_json, enabled, trust_level, installed_at, updated_at
            FROM installed_skills WHERE id = ?
            """,
            (skill_id,),
        )
        saved = _row_to_skill(cursor.fetchone())

    record_timeline_event(
        event_type="skill",
        action="skill_install",
        target=f"{normalized['name']}@{normalized['version']}",
        result=f"Installed declarative skill ({len(normalized['permissions'])} perms)",
        undoable=False,
    )
    return saved


def toggle_skill(skill_id: str, enabled: bool) -> Dict[str, Any]:
    with get_db_cursor() as cursor:
        cursor.execute("SELECT id, skill_name FROM installed_skills WHERE id = ?", (skill_id,))
        row = cursor.fetchone()
        if not row:
            raise KeyError("Skill not found.")
        cursor.execute(
            "UPDATE installed_skills SET enabled = ?, updated_at = CURRENT_TIMESTAMP WHERE id = ?",
            (1 if enabled else 0, skill_id),
        )
        cursor.execute(
            """
            SELECT id, skill_name, version, schema_version, display_name, description,
                   author, permissions_json, manifest_json, enabled, trust_level, installed_at, updated_at
            FROM installed_skills WHERE id = ?
            """,
            (skill_id,),
        )
        updated = _row_to_skill(cursor.fetchone())

    record_timeline_event(
        event_type="skill",
        action="skill_toggle",
        target=row["skill_name"],
        result="enabled" if enabled else "disabled",
        undoable=False,
    )
    return updated


def run_skill_action(
    skill_id: str,
    action_id: str,
    approved: bool,
    input_source: str,
) -> Dict[str, Any]:
    if input_source != "user_typed":
        raise ValueError("Running a skill action requires explicit user interaction inside NEXUS.")
    if not approved:
        raise PermissionError("Explicit approval is required to run a skill action.")

    with get_db_cursor() as cursor:
        cursor.execute(
            """
            SELECT id, skill_name, version, schema_version, display_name, description,
                   author, permissions_json, manifest_json, enabled, trust_level, installed_at, updated_at
            FROM installed_skills WHERE id = ?
            """,
            (skill_id,),
        )
        row = cursor.fetchone()
    if not row:
        raise KeyError("Skill not found.")
    skill = _row_to_skill(row)
    if not skill["enabled"]:
        raise PermissionError(f"Skill '{skill['skill_name']}' is currently disabled.")

    action_entry = next((a for a in skill["actions"] if a.get("id") == action_id), None)
    if not action_entry:
        raise KeyError(f"Skill action '{action_id}' not found.")

    validated = validate_routine_steps([{"action": action_entry["action"], "target": action_entry["target"]}])
    ok, labels, step_logs = _execute_validated_steps(validated)
    reply = (
        f"Skill \"{skill['display_name']}\" ran {labels[0]}."
        if ok
        else (labels[0] if labels else "Skill action failed.")
    )
    record_timeline_event(
        event_type="skill",
        action="skill_run",
        target=f"{skill['skill_name']}:{action_id}",
        result="success" if ok else f"failed: {reply}",
        undoable=False,
    )
    return {
        "executed": ok,
        "skill_id": skill_id,
        "action_id": action_id,
        "reply": reply,
        "logs": step_logs,
    }


def uninstall_skill(skill_id: str) -> bool:
    with get_db_cursor() as cursor:
        cursor.execute("SELECT skill_name FROM installed_skills WHERE id = ?", (skill_id,))
        row = cursor.fetchone()
        if not row:
            return False
        cursor.execute("DELETE FROM installed_skills WHERE id = ?", (skill_id,))
        name = row["skill_name"]

    record_timeline_event(
        event_type="skill",
        action="skill_uninstall",
        target=name,
        result="Uninstalled cleanly",
        undoable=False,
    )
    return True
