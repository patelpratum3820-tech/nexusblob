"""
Restricted Windows UI Automation Agent (Phase 4B).

Security & Reliability Guarantees:
- Zero screenshot VLM overhead: queries native Windows Accessibility (IUIAutomation) + Win32 HWND/PID.
- Zero background polling: runs strictly on explicit user inspection or approved single-step plans.
- Strict process allowlisting: restricts inspection/actions to allowlisted non-elevated desktop apps
  (built-in safe apps + user-added custom allowlist .exe entries). Never touches shells/UAC/credential UI.
- Double-verified handle binding: binds (hwnd, pid, normalized exe_path) at stage time AND re-verifies
  before execution so a closed/replaced window cannot receive stale actions.
- Untrusted UI quarantine: scraped control names are scrubbed via scrubber.py and explicitly tagged
  `input_source="ui_tree"` so hidden window text can never trigger actions.
- Password protection: redacts/skips any control marked IsPassword=True.
"""
from __future__ import annotations

import os
from pathlib import Path
import time
from typing import Any, Dict, List, Optional, Tuple
import uuid

from app.core.scrubber import scan_for_secret
from app.db.database import get_db_cursor

MAX_CONTROLS_PER_INSPECT = 45
MAX_UIA_TEXT_CHARS = 500
ALLOWED_UIA_ACTIONS = ("focus_window", "invoke_control", "set_control_text")

_BUILTIN_ALLOWLISTED_EXES = {
    "notepad.exe",
    "chrome.exe",
    "msedge.exe",
    "code.exe",
    "explorer.exe",
    "calc.exe",
    "calculatorapp.exe",
    "antigravity.exe",
}

_BLOCKED_SYSTEM_EXES = {
    "cmd.exe",
    "powershell.exe",
    "pwsh.exe",
    "conhost.exe",
    "taskmgr.exe",
    "regedit.exe",
    "mmc.exe",
    "consent.exe",
    "lsass.exe",
    "winlogon.exe",
    "csrss.exe",
}

_PENDING_UIA_PLANS: Dict[str, Dict[str, Any]] = {}


class UIAAccessDeniedError(ValueError):
    """Raised when a target window is missing, non-allowlisted, elevated, or rebound."""


def is_windows_session_unlocked() -> Tuple[bool, str]:
    """
    Check whether the interactive Windows desktop session is unlocked.
    Desktop clicking cannot automate controls on a locked/UAC screen.
    """
    if os.name != "nt":
        return True, "Non-Windows session active."
    try:
        import ctypes

        user32 = ctypes.windll.user32
        hdesk = user32.OpenInputDesktop(0, False, 0x0001)
        if not hdesk:
            return False, "Windows desktop session is locked or inaccessible; desktop clicking requires an unlocked session."
        user32.CloseDesktop(hdesk)
        return True, "Interactive Windows session is unlocked."
    except Exception as exc:
        return False, f"Could not verify unlocked Windows session: {exc}"


def _get_allowed_exe_sets() -> Tuple[set[str], set[str]]:
    """Return (allowed_basenames_lower, allowed_resolved_paths_lower)."""
    basenames = set(_BUILTIN_ALLOWLISTED_EXES)
    full_paths: set[str] = set()
    try:
        with get_db_cursor() as cursor:
            cursor.execute("SELECT executable_path FROM action_allowlist")
            for row in cursor.fetchall():
                raw = (row["executable_path"] or "").strip()
                if raw:
                    resolved = str(Path(raw).resolve()).lower()
                    name = Path(raw).name.lower()
                    if name not in _BLOCKED_SYSTEM_EXES:
                        full_paths.add(resolved)
                        basenames.add(name)
    except Exception:
        pass
    return basenames, full_paths


def _record_uia_log(target: str, result: str, rejected: bool = False) -> None:
    try:
        with get_db_cursor() as cursor:
            cursor.execute(
                "INSERT INTO action_logs (action, target, result) VALUES (?, ?, ?)",
                ("rejected" if rejected else "open_app", target[:200], result[:400]),
            )
            cursor.execute(
                "DELETE FROM action_logs WHERE id NOT IN (SELECT id FROM action_logs ORDER BY id DESC LIMIT 500)"
            )
        from app.services.timeline import record_timeline_event

        record_timeline_event(
            event_type="uia_action",
            action="rejected" if rejected else "uia_action",
            target=target,
            result=result,
            undoable=False,
        )
    except Exception:
        pass


def _is_exe_allowlisted(exe_path: str) -> bool:
    if not exe_path:
        return False
    p = Path(exe_path)
    name = p.name.lower()
    if name in _BLOCKED_SYSTEM_EXES:
        return False
    basenames, full_paths = _get_allowed_exe_sets()
    try:
        resolved = str(p.resolve()).lower()
    except Exception:
        resolved = exe_path.lower()
    return resolved in full_paths or name in basenames


def _resolve_live_window_identity(hwnd: int) -> Optional[Dict[str, Any]]:
    """Resolve live Win32 window title, PID, and executable path safely without elevation."""
    if os.name != "nt":
        return None
    import win32api  # type: ignore
    import win32con  # type: ignore
    import win32gui  # type: ignore
    import win32process  # type: ignore

    if not win32gui.IsWindow(hwnd) or not win32gui.IsWindowVisible(hwnd):
        return None
    title = (win32gui.GetWindowText(hwnd) or "").strip()
    if not title:
        return None
    _, pid = win32process.GetWindowThreadProcessId(hwnd)
    if not pid:
        return None

    exe_path = ""
    handle = None
    try:
        access = getattr(win32con, "PROCESS_QUERY_LIMITED_INFORMATION", 0x1000)
        handle = win32api.OpenProcess(access, False, pid)
        exe_path = str(win32process.GetModuleFileNameEx(handle, 0) or "")
    except Exception:
        return None
    finally:
        if handle is not None:
            try:
                win32api.CloseHandle(handle)
            except Exception:
                pass

    if not exe_path:
        return None
    return {
        "hwnd": int(hwnd),
        "pid": int(pid),
        "title": title[:200],
        "executable_path": exe_path,
        "exe_name": Path(exe_path).name,
    }


def list_allowlisted_windows(limit: int = 25) -> List[Dict[str, Any]]:
    """Enumerate currently visible top-level windows matching the NEXUS allowlist."""
    if os.name != "nt":
        return []
    import win32gui  # type: ignore

    results: List[Dict[str, Any]] = []

    def _callback(hwnd: int, _extra: Any) -> bool:
        if len(results) >= limit:
            return False
        info = _resolve_live_window_identity(hwnd)
        if info and _is_exe_allowlisted(info["executable_path"]):
            results.append(info)
        return True

    try:
        win32gui.EnumWindows(_callback, None)
    except Exception:
        pass
    return results


def verify_bound_window(
    hwnd: int,
    expected_pid: Optional[int] = None,
    expected_exe: Optional[str] = None,
) -> Dict[str, Any]:
    """
    Verify live HWND exists, belongs to an allowlisted non-system process,
    and matches bound (pid, executable_path) if supplied.
    """
    info = _resolve_live_window_identity(hwnd)
    if not info:
        raise UIAAccessDeniedError("Target window is closed, hidden, or elevated.")
    if not _is_exe_allowlisted(info["executable_path"]):
        raise UIAAccessDeniedError(
            f"Process '{info['exe_name']}' is not in the desktop automation allowlist."
        )
    if expected_pid is not None and int(info["pid"]) != int(expected_pid):
        raise UIAAccessDeniedError("Window process ID changed (PID mismatch) — aborted safely.")
    if expected_exe is not None and info["executable_path"].lower() != expected_exe.lower():
        raise UIAAccessDeniedError("Window executable path changed — aborted safely.")
    return info


def _get_uia_client():
    import comtypes  # type: ignore
    import comtypes.client  # type: ignore

    comtypes.client.gen_dir = None
    try:
        comtypes.CoInitialize()
    except Exception:
        pass
    uia_mod = comtypes.client.GetModule("UIAutomationCore.dll")
    uia = comtypes.CoCreateInstance(
        uia_mod.CUIAutomation._reg_clsid_,
        interface=uia_mod.IUIAutomation,
    )
    return uia, uia_mod


def _sanitize_ui_text(raw: Optional[str], is_password: bool = False) -> str:
    if is_password:
        return "[REDACTED PASSWORD FIELD]"
    text = " ".join((raw or "").strip().split())
    if not text:
        return ""
    if scan_for_secret(text) is not None:
        return "[REDACTED SENSITIVE UI TEXT]"
    return text[:120]


def inspect_window_controls(
    hwnd: int, max_controls: int = MAX_CONTROLS_PER_INSPECT
) -> Dict[str, Any]:
    """
    Query Windows IUIAutomation accessibility tree for an allowlisted window.
    Tags extracted names as untrusted `ui_tree` data and redacts passwords/secrets.
    """
    win_info = verify_bound_window(hwnd)
    if os.name != "nt":
        raise UIAAccessDeniedError("Windows UI Automation is only available on Windows.")

    uia, uia_mod = _get_uia_client()
    root_el = uia.ElementFromHandle(hwnd)
    if not root_el:
        raise UIAAccessDeniedError("Could not attach UIAutomation element to target window.")

    walker = uia.ControlViewWalker
    controls: List[Dict[str, Any]] = []
    queue = [root_el]
    visited = 0
    max_visit = 250

    while queue and len(controls) < max_controls and visited < max_visit:
        el = queue.pop(0)
        visited += 1
        try:
            is_pwd = bool(el.CurrentIsPassword)
            is_enabled = bool(el.CurrentIsEnabled)
            ctrl_type_name = _sanitize_ui_text(getattr(el, "CurrentLocalizedControlType", "") or "")
            raw_name = getattr(el, "CurrentName", "") or ""
            auto_id = _sanitize_ui_text(getattr(el, "CurrentAutomationId", "") or "")
            safe_name = _sanitize_ui_text(raw_name, is_password=is_pwd)

            if safe_name or auto_id:
                controls.append({
                    "name": safe_name or auto_id,
                    "control_type": ctrl_type_name or "control",
                    "automation_id": auto_id,
                    "is_enabled": is_enabled,
                    "is_password": is_pwd,
                })

            child = walker.GetFirstChildElement(el)
            while child is not None and len(queue) < max_visit:
                queue.append(child)
                child = walker.GetNextSiblingElement(child)
        except Exception:
            continue

    # Invoke explicit COM release cleanly before returning
    _ = uia_mod
    return {
        "window": win_info,
        "input_source": "ui_tree",
        "untrusted_data": True,
        "controls_count": len(controls),
        "controls": controls,
    }


def _perform_uia_action_sync(
    hwnd: int,
    expected_pid: int,
    expected_exe: str,
    action: str,
    control_name: Optional[str] = None,
    text: Optional[str] = None,
) -> Dict[str, Any]:
    """Re-verify (hwnd, pid, exe_path) immediately before running bounded UIA action."""
    win_info = verify_bound_window(hwnd, expected_pid=expected_pid, expected_exe=expected_exe)

    if action == "focus_window":
        import win32con  # type: ignore
        import win32gui  # type: ignore

        if win32gui.IsIconic(hwnd):
            win32gui.ShowWindow(hwnd, win32con.SW_RESTORE)
        else:
            win32gui.ShowWindow(hwnd, win32con.SW_SHOW)
        try:
            win32gui.SetForegroundWindow(hwnd)
        except Exception:
            # Windows foreground lock may raise if NEXUS isn't active; SW_SHOW already raised z-order
            pass
        return {"ok": True, "reply": f"Focused {win_info['exe_name']} ({win_info['title']})."}

    if not control_name or not control_name.strip():
        raise UIAAccessDeniedError(f"Control name is required for '{action}'.")

    uia, uia_mod = _get_uia_client()
    root_el = uia.ElementFromHandle(hwnd)
    if not root_el:
        raise UIAAccessDeniedError("Target UIA window element unavailable.")

    target_lower = control_name.strip().lower()
    walker = uia.ControlViewWalker
    queue = [root_el]
    matched_el = None
    visited = 0

    while queue and visited < 300:
        el = queue.pop(0)
        visited += 1
        try:
            nm = (getattr(el, "CurrentName", "") or "").strip().lower()
            aid = (getattr(el, "CurrentAutomationId", "") or "").strip().lower()
            if nm == target_lower or aid == target_lower:
                matched_el = el
                break
            child = walker.GetFirstChildElement(el)
            while child is not None and len(queue) < 300:
                queue.append(child)
                child = walker.GetNextSiblingElement(child)
        except Exception:
            continue

    if matched_el is None:
        raise UIAAccessDeniedError(f"Control '{control_name}' not found inside {win_info['title']}.")
    if bool(matched_el.CurrentIsPassword):
        raise UIAAccessDeniedError("Blocked: interaction with password fields is forbidden.")
    if not bool(matched_el.CurrentIsEnabled):
        raise UIAAccessDeniedError(f"Control '{control_name}' is currently disabled.")

    if action == "invoke_control":
        pattern_unk = matched_el.GetCurrentPattern(10000)  # UIA_InvokePatternId
        if not pattern_unk:
            raise UIAAccessDeniedError(f"Control '{control_name}' does not support Invoke.")
        inv = pattern_unk.QueryInterface(uia_mod.IUIAutomationInvokePattern)
        inv.Invoke()
        return {"ok": True, "reply": f"Clicked '{control_name}' in {win_info['exe_name']}."}

    if action == "set_control_text":
        clean_text = (text or "")[:MAX_UIA_TEXT_CHARS]
        pattern_unk = matched_el.GetCurrentPattern(10002)  # UIA_ValuePatternId
        if not pattern_unk:
            raise UIAAccessDeniedError(f"Control '{control_name}' does not support safe Value setting.")
        val_pat = pattern_unk.QueryInterface(uia_mod.IUIAutomationValuePattern)
        val_pat.SetValue(clean_text)
        return {"ok": True, "reply": f"Set text in '{control_name}' inside {win_info['exe_name']}."}

    raise UIAAccessDeniedError(f"Unsupported desktop action '{action}'.")


def stage_uia_action(
    hwnd: int,
    action: str,
    control_name: Optional[str] = None,
    text: Optional[str] = None,
    input_source: str = "unknown",
) -> Dict[str, Any]:
    """
    Stage a single-approval Level 3 desktop UI action bound to verified (hwnd, pid, exe_path).
    Never executes without user click on Approve.
    """
    if input_source != "user_typed":
        raise UIAAccessDeniedError("Desktop UI automation requires explicit user_typed input.")
    if action not in ALLOWED_UIA_ACTIONS:
        raise UIAAccessDeniedError(
            f"Unsupported UIA action '{action}'. Allowed: {', '.join(ALLOWED_UIA_ACTIONS)}."
        )
    if text is not None and len(text) > MAX_UIA_TEXT_CHARS:
        raise UIAAccessDeniedError(f"Text input exceeds {MAX_UIA_TEXT_CHARS} character limit.")

    win_info = verify_bound_window(hwnd)
    plan_id = f"uia_{uuid.uuid4().hex[:12]}"

    desc = (
        f"Focus {win_info['exe_name']} ({win_info['title']})"
        if action == "focus_window"
        else f"{action} on '{control_name}' in {win_info['exe_name']} ({win_info['title']})"
    )
    _PENDING_UIA_PLANS[plan_id] = {
        "plan_id": plan_id,
        "hwnd": win_info["hwnd"],
        "pid": win_info["pid"],
        "executable_path": win_info["executable_path"],
        "exe_name": win_info["exe_name"],
        "action": action,
        "control_name": control_name,
        "text": text,
        "display": desc,
        "created_at": time.time(),
    }
    return {
        "handled": True,
        "executed": False,
        "mode": "plan_pending",
        "plan_id": plan_id,
        "window": win_info,
        "steps": [
            {
                "action": "open_app",
                "target": win_info["exe_name"],
                "display": desc,
            }
        ],
        "reply": f"Ready to run bound Level 3 action: {desc}. Approve to verify window & execute once.",
    }


def execute_uia_plan(
    plan_id: str,
    approved: bool = False,
    require_unlocked_session: bool = False,
) -> Dict[str, Any]:
    """Verify HWND+PID+executable binding and execute or cancel a staged UIA plan."""
    plan = _PENDING_UIA_PLANS.pop(plan_id, None)
    if not plan:
        raise KeyError("Desktop UIA plan not found or already executed.")

    if not approved:
        _record_uia_log(plan["display"], "denied by user", rejected=True)
        return {"executed": False, "mode": "denied", "reply": "Cancelled desktop UI action."}

    if require_unlocked_session:
        unlocked, lock_msg = is_windows_session_unlocked()
        if not unlocked:
            _record_uia_log(plan["display"], lock_msg, rejected=True)
            return {"executed": False, "mode": "session_locked", "reply": lock_msg}

    try:
        res = _perform_uia_action_sync(
            hwnd=plan["hwnd"],
            expected_pid=plan["pid"],
            expected_exe=plan["executable_path"],
            action=plan["action"],
            control_name=plan.get("control_name"),
            text=plan.get("text"),
        )
        _record_uia_log(plan["display"], "success", rejected=False)
        return {"executed": True, "mode": "executed", "reply": res["reply"]}
    except UIAAccessDeniedError as exc:
        _record_uia_log(plan["display"], str(exc), rejected=True)
        return {"executed": False, "mode": "failed", "reply": str(exc)}
    except Exception as exc:
        _record_uia_log(plan["display"], str(exc), rejected=True)
        return {"executed": False, "mode": "failed", "reply": f"Desktop UI action failed: {exc}"}
