"""
Unified NexusBlob Task Orchestrator.

Single entry point for Chat, Voice, and MINI BLOB that routes every direct
user-typed request through the safest, fastest execution layer:

  1. Permission & Safety Gateway (blocks untrusted triggers & shell commands)
  2. Layer 1 — Fast Deterministic Router (apps, folders, sites, YouTube auto-play)
  3. Layer 2 — Direct Mouse & Keyboard (returns structured Win32 SendInput intent
               so the Rust primary backend enforces Emergency Stop & HWND binding)
  4. Layer 3 — Chrome/Edge CDP Browser Agent (compact JSON loop tuned for 3B+ models)
  5. Fallback — Conversational Chat LLM (`handled: False, layer: "chat"`)

Every result uses a single normalized `steps` + `verified` audit envelope.
"""
from __future__ import annotations

import re
from typing import Any, Dict, List, Optional
from urllib.parse import urlparse

from app.services.actions import route_level2_message
from app.services.browser_agent import run_browser_goal, validate_https_url
from app.services.screen_observe import observe_screen

_BROWSER_GOAL_PREFIX_RE = re.compile(
    r"^(?:browse|web\s+agent|browser)\s+(?:to\s+)?(.+)$",
    re.IGNORECASE,
)
_URL_IN_TEXT_RE = re.compile(r"https://[^\s\"'<>]+", re.IGNORECASE)
_SHELL_BLOCK_RE = re.compile(
    r"(?:^|\s)(?:rm\s+-rf|del\s+/f|format\s+[a-z]:|powershell\b|cmd\.exe\b|reg\s+delete\b)",
    re.IGNORECASE,
)

_SCROLL_RE = re.compile(r"^(?:please\s+)?scroll\s+(up|down)(?:\s+(\d{1,2}))?$", re.IGNORECASE)
_MOVE_RE = re.compile(
    r"^(?:please\s+)?move\s+(?:the\s+)?(?:mouse|cursor)\s+(?:to\s+)?(\d{1,5})\s*[, ]\s*(\d{1,5})$",
    re.IGNORECASE,
)
_DBL_CLICK_RE = re.compile(
    r"^(?:please\s+)?double[\s-]click(?:\s+at)?\s+(\d{1,5})\s*[, ]\s*(\d{1,5})$",
    re.IGNORECASE,
)
_CLICK_RE = re.compile(
    r"^(?:please\s+)?(?:(left|right|middle)\s+)?click(?:\s+at)?\s+(\d{1,5})\s*[, ]\s*(\d{1,5})$",
    re.IGNORECASE,
)
_KEY_RE = re.compile(r"^(?:please\s+)?(?:press|hotkey|shortcut)\s+([a-z0-9+,\s-]+)$", re.IGNORECASE)
_TYPE_RE = re.compile(r"^(?:please\s+)?type\s+(.+)$", re.IGNORECASE)
_OCR_CLICK_RE = re.compile(
    r"^(?:please\s+)?(?:(left|right|middle|double)[\s-]+)?click(?:\s+(?:on|the|button))?\s+([\"']?)(.+?)\2$",
    re.IGNORECASE,
)
_OCR_FIND_RE = re.compile(
    r"^(?:please\s+)?find\s+(.+?)\s+on\s+(?:the\s+)?screen$",
    re.IGNORECASE,
)


def parse_computer_intent(raw_text: str) -> Optional[Dict[str, Any]]:
    """Parse direct user-typed Win32 mouse/keyboard commands deterministically."""
    text = (raw_text or "").strip()
    if not text:
        return None

    m = _SCROLL_RE.match(text)
    if m:
        direction = m.group(1).lower()
        steps = max(1, min(10, int(m.group(2)) if m.group(2) else 3))
        delta = (1 if direction == "up" else -1) * steps * 120
        return {
            "label": f"Scroll {direction} ({steps})",
            "command": {"MouseScroll": {"delta_y": delta}},
        }

    m = _MOVE_RE.match(text)
    if m:
        x, y = int(m.group(1)), int(m.group(2))
        return {
            "label": f"Move mouse to ({x}, {y})",
            "command": {"MouseMove": {"x": x, "y": y}},
        }

    m = _DBL_CLICK_RE.match(text)
    if m:
        x, y = int(m.group(1)), int(m.group(2))
        return {
            "label": f"Double-click ({x}, {y})",
            "command": {"MouseDoubleClick": {"x": x, "y": y}},
        }

    m = _CLICK_RE.match(text)
    if m:
        btn_raw = (m.group(1) or "left").lower()
        btn = "Right" if btn_raw == "right" else ("Middle" if btn_raw == "middle" else "Left")
        x, y = int(m.group(2)), int(m.group(3))
        return {
            "label": f"{btn}-click ({x}, {y})",
            "command": {"MouseClick": {"x": x, "y": y, "button": btn}},
        }

    m = _KEY_RE.match(text)
    if m:
        keys = [k.strip() for k in re.split(r"[+,\s]+", m.group(1)) if k.strip()]
        if 1 <= len(keys) <= 4:
            return {
                "label": f"Press {'+'.join(keys)}",
                "command": {"Hotkey": {"keys": keys}},
            }

    m = _TYPE_RE.match(text)
    if m:
        payload = m.group(1).strip()
        if len(payload) >= 2 and payload[0] == payload[-1] and payload[0] in ('"', "'"):
            payload = payload[1:-1]
        if payload:
            return {
                "label": f"Type {len(payload)} chars",
                "command": {"TypeText": {"text": payload}},
            }

    return None


def _extract_safe_start_url(text: str) -> Optional[str]:
    match = _URL_IN_TEXT_RE.search(text or "")
    if not match:
        return None
    candidate = match.group(0).rstrip(".,;)")
    try:
        validated = validate_https_url(candidate)
        parsed = urlparse(validated)
        return validated if parsed.netloc else None
    except ValueError:
        return None


def _looks_like_browser_goal(text: str) -> bool:
    if _BROWSER_GOAL_PREFIX_RE.match(text):
        return True
    if _URL_IN_TEXT_RE.search(text) and re.search(
        r"\b(?:find|click|search|read|open\s+and|fill|compare|download|play)\b",
        text,
        re.IGNORECASE,
    ):
        return True
    return False


async def orchestrate_user_request(
    message: str,
    input_source: str = "user_typed",
    start_url: Optional[str] = None,
    max_browser_steps: int = 6,
) -> Dict[str, Any]:
    """
    Unified orchestrator returning a single structured plan/result envelope.
    """
    raw = (message or "").strip()
    if not raw:
        return {
            "handled": False,
            "layer": "chat",
            "ok": False,
            "reply": "Empty message.",
            "steps": [],
            "needs_confirmation": False,
        }

    # 0. Permission & Safety Gateway (prompt-injection + raw shell block)
    if input_source != "user_typed":
        return {
            "handled": True,
            "layer": "gateway_blocked",
            "ok": False,
            "reply": "Blocked by safety gateway: only direct user-typed instructions may trigger actions.",
            "steps": [
                {
                    "layer": "gateway",
                    "action": "permission_check",
                    "target": input_source,
                    "verified": True,
                    "detail": "Rejected non-user-typed input source.",
                }
            ],
            "needs_confirmation": False,
        }

    if _SHELL_BLOCK_RE.search(raw):
        return {
            "handled": True,
            "layer": "gateway_blocked",
            "ok": False,
            "reply": "Blocked by safety gateway: raw shell or destructive OS commands are not permitted.",
            "steps": [
                {
                    "layer": "gateway",
                    "action": "shell_block",
                    "target": raw[:80],
                    "verified": True,
                    "detail": "Rejected shell/destructive pattern.",
                }
            ],
            "needs_confirmation": False,
        }

    # 1. Layer 2 — Direct structured Win32 mouse/keyboard intent (executed via Rust /api/computer/act)
    computer_intent = parse_computer_intent(raw)
    if computer_intent is not None:
        return {
            "handled": True,
            "layer": "desktop_input",
            "ok": True,
            "reply": f"Ready to execute: {computer_intent['label']}.",
            "computer_command": computer_intent["command"],
            "steps": [
                {
                    "layer": "desktop_input",
                    "action": next(iter(computer_intent["command"].keys())),
                    "target": computer_intent["label"],
                    "verified": False,
                    "detail": "Validated intent; dispatch through Rust /api/computer/act.",
                }
            ],
            "needs_confirmation": False,
        }

    # 1b. OCR-grounded screen locate / click (finds exact text via Windows.Media.Ocr BEFORE clicking)
    find_match = _OCR_FIND_RE.match(raw)
    if find_match:
        target_text = find_match.group(1).strip(" \"'.,")
        obs = observe_screen(query=target_text)
        found = obs.get("match")
        if found:
            return {
                "handled": True,
                "layer": "fast_router",
                "ok": True,
                "reply": (
                    f"Found \"{found['text']}\" on screen at "
                    f"({found['center_x']}, {found['center_y']})."
                ),
                "steps": [
                    {
                        "layer": "screen_observe",
                        "action": "ocr_locate",
                        "target": found["text"],
                        "verified": True,
                        "detail": f"Located at ({found['center_x']}, {found['center_y']}).",
                    }
                ],
                "needs_confirmation": False,
            }
        return {
            "handled": True,
            "layer": "gateway_blocked" if not obs.get("ok") else "fast_router",
            "ok": False,
            "reply": obs.get("error") or f"Could not find \"{target_text}\" on the visible screen.",
            "steps": [
                {
                    "layer": "screen_observe",
                    "action": "ocr_locate",
                    "target": target_text,
                    "verified": False,
                    "detail": obs.get("error") or "No matching OCR block found.",
                }
            ],
            "needs_confirmation": False,
        }

    ocr_click = _OCR_CLICK_RE.match(raw)
    if ocr_click:
        kind = (ocr_click.group(1) or "left").lower()
        target_text = ocr_click.group(3).strip(" \"'.,")
        # Skip numeric coordinate clicks (already handled by parse_computer_intent)
        if target_text and not re.match(r"^\d{1,5}\s*[, ]\s*\d{1,5}$", target_text):
            obs = observe_screen(query=target_text)
            if not obs.get("ok"):
                return {
                    "handled": True,
                    "layer": "gateway_blocked",
                    "ok": False,
                    "reply": obs.get("error") or "Screen observation failed or was blocked.",
                    "steps": [
                        {
                            "layer": "screen_observe",
                            "action": "ocr_click",
                            "target": target_text,
                            "verified": False,
                            "detail": obs.get("error") or "Observation blocked.",
                        }
                    ],
                    "needs_confirmation": False,
                }
            found = obs.get("match")
            if not found:
                return {
                    "handled": True,
                    "layer": "gateway_blocked",
                    "ok": False,
                    "reply": f"Did not click: could not find \"{target_text}\" on screen.",
                    "steps": [
                        {
                            "layer": "screen_observe",
                            "action": "ocr_click",
                            "target": target_text,
                            "verified": False,
                            "detail": "Text not found via Windows OCR; refused to guess coordinates.",
                        }
                    ],
                    "needs_confirmation": False,
                }
            cx, cy = int(found["center_x"]), int(found["center_y"])
            if kind == "double":
                cmd: Dict[str, Any] = {"MouseDoubleClick": {"x": cx, "y": cy}}
                label = f"Double-click \"{found['text']}\" at ({cx}, {cy})"
            else:
                btn = "Right" if kind == "right" else ("Middle" if kind == "middle" else "Left")
                cmd = {"MouseClick": {"x": cx, "y": cy, "button": btn}}
                label = f"{btn}-click \"{found['text']}\" at ({cx}, {cy})"
            return {
                "handled": True,
                "layer": "desktop_input",
                "ok": True,
                "reply": f"Ready to execute: {label}.",
                "computer_command": cmd,
                "steps": [
                    {
                        "layer": "screen_observe",
                        "action": "ocr_locate",
                        "target": found["text"],
                        "verified": True,
                        "detail": f"Located at ({cx}, {cy}).",
                    },
                    {
                        "layer": "desktop_input",
                        "action": next(iter(cmd.keys())),
                        "target": label,
                        "verified": False,
                        "detail": "Dispatch through Rust /api/computer/act.",
                    },
                ],
                "needs_confirmation": False,
            }

    # 2. Layer 3 — Explicit multi-step CDP Browser Agent goal
    if _looks_like_browser_goal(raw):
        effective_url = start_url or _extract_safe_start_url(raw)
        if effective_url:
            validate_https_url(effective_url)
        goal_match = _BROWSER_GOAL_PREFIX_RE.match(raw)
        clean_goal = goal_match.group(1).strip() if goal_match else raw
        browser_res = await run_browser_goal(
            goal=clean_goal,
            start_url=effective_url,
            max_steps=max(1, min(6, int(max_browser_steps))),
        )
        normalized_steps: List[Dict[str, Any]] = [
            {
                "layer": "browser_cdp",
                "action": str(s.get("action", "step")),
                "target": str(s.get("index", browser_res.get("final_url", ""))),
                "verified": bool(s.get("ok", True)),
                "detail": str(s.get("reply") or s.get("error") or s.get("result") or ""),
            }
            for s in (browser_res.get("steps") or [])
        ]
        return {
            "handled": True,
            "layer": "browser_cdp",
            "ok": bool(browser_res.get("ok", True)),
            "reply": str(browser_res.get("reply", "Browser task finished.")),
            "final_url": browser_res.get("final_url", ""),
            "final_title": browser_res.get("final_title", ""),
            "steps": normalized_steps,
            "needs_confirmation": False,
        }

    # 3. Layer 1 — Fast Deterministic Router (apps, folders, sites, YouTube auto-play, Spotify search)
    action_res = await route_level2_message(raw, input_source="user_typed")
    if action_res.get("handled"):
        mode = str(action_res.get("mode", "executed"))
        return {
            "handled": True,
            "layer": "fast_router",
            "ok": bool(action_res.get("executed", mode == "executed")),
            "mode": mode,
            "reply": str(action_res.get("reply", "Done.")),
            "plan_id": action_res.get("plan_id"),
            "needs_confirmation": mode in ("plan_pending", "needs_confirmation"),
            "steps": [
                {
                    "layer": "fast_router",
                    "action": str(action_res.get("action", "route")),
                    "target": str(action_res.get("target", "")),
                    "verified": bool(action_res.get("executed", False)),
                    "detail": str(action_res.get("reply", "")),
                }
            ],
            "raw": action_res,
        }

    # 4. Fallback to conversational Chat LLM
    return {
        "handled": False,
        "layer": "chat",
        "ok": True,
        "reply": "",
        "steps": [],
        "needs_confirmation": False,
    }
