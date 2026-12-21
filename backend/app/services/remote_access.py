"""
Optional Tailscale-Only Remote Access Service (Master Plan Batch 10).

Security & Privacy Guarantees:
- OFF by default (`remote_access_enabled = false`) with clear security warnings.
- Restricted strictly to Tailscale private CGNAT IPv4 range (`100.64.0.0/10`);
  never binds public or LAN Wi-Fi interfaces.
- One-time QR pairing (`120s` TTL) exchanging a single-use code for a per-device
  revocable SHA-256-hashed token (`nxdev_...`).
- Sliding rate limiting + lockout (`5` failures -> `300s` lockout) and bounded audit log.
- Instant "Disable Remote Access Now" kill switch.
- Honest optional SQLCipher availability check + optional passphrase-encrypted DB backup.
- Desktop clicking warns clearly when Windows session is locked.
- Dedicated secondary browser profile guidance (AI never reads or types passwords).
"""
from __future__ import annotations

import base64
from datetime import datetime, timedelta, timezone
import hashlib
import importlib.util
import io
import ipaddress
import json
import os
from pathlib import Path
import secrets
import socket
import threading
import time
from typing import Any, Dict, List, Optional, Tuple
import uuid

from app.core.config import BASE_DIR
from app.db.database import get_db_cursor, get_db_path, get_setting, set_setting
from app.services.desktop_agent.finder import validate_safe_user_folder
from app.services.desktop_agent.uia_agent import is_windows_session_unlocked
from app.services.timeline import record_timeline_event

_TAILSCALE_NET = ipaddress.ip_network("100.64.0.0/10")

REMOTE_ENABLED_KEY = "remote_access_enabled"
REMOTE_IP_KEY = "remote_tailscale_ip"
REMOTE_BROWSER_PROFILE_KEY = "remote_browser_profile_path"
MAX_AUDIT_ROWS = 500


def is_tailscale_ipv4(raw_ip: Optional[str]) -> bool:
    """Return True iff `raw_ip` parses as a Tailscale CGNAT IPv4 address (100.64.0.0/10)."""
    try:
        ip_obj = ipaddress.ip_address((raw_ip or "").strip())
    except ValueError:
        return False
    return isinstance(ip_obj, ipaddress.IPv4Address) and ip_obj in _TAILSCALE_NET


def detect_tailscale_ips() -> List[str]:
    """Inspect local host interface addresses for any active Tailscale 100.64.0.0/10 IPv4."""
    found: List[str] = []
    try:
        infos = socket.getaddrinfo(socket.gethostname(), None, family=socket.AF_INET)
        for info in infos:
            addr = info[4][0]
            if is_tailscale_ipv4(addr) and addr not in found:
                found.append(addr)
    except OSError:
        pass
    return found


def is_remote_access_enabled() -> bool:
    return (get_setting(REMOTE_ENABLED_KEY) or "").strip().lower() in ("1", "true", "yes")


def get_configured_tailscale_ip() -> str:
    raw = (get_setting(REMOTE_IP_KEY) or "").strip()
    return raw if is_tailscale_ipv4(raw) else ""


def _hash_secret(raw: str) -> str:
    return hashlib.sha256((raw or "").encode("utf-8")).hexdigest()


class RemoteRateLimiter:
    """Thread-safe failure counter enforcing temporary lockout after repeated auth/pair misses."""

    def __init__(self, max_failures: int = 5, window_sec: int = 300, lockout_sec: int = 300):
        self.max_failures = max_failures
        self.window_sec = window_sec
        self.lockout_sec = lockout_sec
        self._lock = threading.Lock()
        self._failures: Dict[str, List[float]] = {}
        self._locked_until: Dict[str, float] = {}

    def check_locked(self, client_key: str) -> Tuple[bool, int]:
        now = time.monotonic()
        with self._lock:
            until = self._locked_until.get(client_key, 0.0)
            if until > now:
                return True, max(1, int(until - now))
            if client_key in self._locked_until:
                del self._locked_until[client_key]
            return False, 0

    def record_failure(self, client_key: str) -> bool:
        now = time.monotonic()
        with self._lock:
            recent = [t for t in self._failures.get(client_key, []) if now - t <= self.window_sec]
            recent.append(now)
            self._failures[client_key] = recent
            if len(recent) >= self.max_failures:
                self._locked_until[client_key] = now + self.lockout_sec
                self._failures[client_key] = []
                return True
            return False

    def clear(self, client_key: str) -> None:
        with self._lock:
            self._failures.pop(client_key, None)
            self._locked_until.pop(client_key, None)


_RATE_LIMITER = RemoteRateLimiter()


def reset_rate_limiter() -> None:
    """Clear in-memory failure counters cleanly (used in test setup/lockout tests)."""
    global _RATE_LIMITER
    _RATE_LIMITER = RemoteRateLimiter()


def record_remote_audit(
    endpoint: str,
    outcome: str,
    detail: str = "",
    device_id: Optional[str] = None,
    client_ip: str = "",
) -> None:
    try:
        with get_db_cursor() as cursor:
            cursor.execute(
                """
                INSERT INTO remote_audit_log (device_id, client_ip, endpoint, outcome, detail)
                VALUES (?, ?, ?, ?, ?)
                """,
                (device_id, client_ip[:64], endpoint[:120], outcome[:40], detail[:240]),
            )
            cursor.execute(
                "DELETE FROM remote_audit_log WHERE id NOT IN (SELECT id FROM remote_audit_log ORDER BY id DESC LIMIT ?)",
                (MAX_AUDIT_ROWS,),
            )
    except Exception:
        pass


def get_sqlcipher_status() -> Dict[str, Any]:
    """Report honest native SQLCipher driver status plus passphrase backup capability."""
    has_sqlcipher = bool(
        importlib.util.find_spec("sqlcipher3") or importlib.util.find_spec("pysqlcipher3")
    )
    has_cryptography = importlib.util.find_spec("cryptography") is not None
    return {
        "sqlcipher_driver_installed": has_sqlcipher,
        "encrypted_backup_available": has_cryptography,
        "note": (
            "SQLCipher native driver ready for DB encryption."
            if has_sqlcipher
            else "Native sqlcipher3 driver is not installed; live DB stays standard SQLite, with passphrase-encrypted backup export available via cryptography."
        ),
    }


def export_encrypted_db_backup(passphrase: str) -> Dict[str, Any]:
    """Create a passphrase-encrypted copy of nexus.db using PBKDF2 + Fernet (`cryptography`)."""
    pw = (passphrase or "").strip()
    if len(pw) < 10:
        raise ValueError("Encryption passphrase must be at least 10 characters.")

    from cryptography.fernet import Fernet
    from cryptography.hazmat.primitives import hashes
    from cryptography.hazmat.primitives.kdf.pbkdf2 import PBKDF2HMAC

    db_path = get_db_path()
    if not db_path.exists():
        raise FileNotFoundError("Active SQLite database file not found.")

    salt = secrets.token_bytes(16)
    kdf = PBKDF2HMAC(algorithm=hashes.SHA256(), length=32, salt=salt, iterations=390000)
    key = base64.urlsafe_b64encode(kdf.derive(pw.encode("utf-8")))
    token = Fernet(key).encrypt(db_path.read_bytes())

    backup_dir = db_path.parent / "backups"
    backup_dir.mkdir(parents=True, exist_ok=True)
    ts = datetime.now(timezone.utc).strftime("%Y%m%d_%H%M%S")
    out_path = backup_dir / f"nexus_encrypted_{ts}.nxenc"
    payload = b"NXENC1" + salt + token
    out_path.write_bytes(payload)

    record_remote_audit("/api/remote/db/encrypt-backup", "success", f"Exported {out_path.name}")
    return {"exported": True, "backup_name": out_path.name, "bytes": len(payload)}


def set_remote_access_config(
    enabled: bool,
    tailscale_ip: Optional[str] = None,
    browser_profile_path: Optional[str] = None,
    confirm_risk: bool = False,
) -> Dict[str, Any]:
    if enabled:
        if not confirm_risk:
            raise ValueError("Please acknowledge the remote-access security warning before enabling.")
        detected = detect_tailscale_ips()
        chosen_ip = (tailscale_ip or "").strip() or (detected[0] if detected else get_configured_tailscale_ip())
        if not is_tailscale_ipv4(chosen_ip):
            raise ValueError(
                "A valid Tailscale CGNAT IPv4 address (100.64.0.0/10) is required. LAN/public IPs are blocked."
            )
        set_setting(REMOTE_IP_KEY, chosen_ip)
        set_setting(REMOTE_ENABLED_KEY, "true")
        record_remote_audit("/api/remote/config", "enabled", f"Tailscale IP {chosen_ip}")
        record_timeline_event(
            event_type="remote_access",
            action="remote_enable",
            target=chosen_ip,
            result="Enabled Tailscale-only remote access",
            undoable=False,
        )
    else:
        disable_remote_access_now()

    if browser_profile_path is not None:
        clean_bp = browser_profile_path.strip()
        if clean_bp:
            resolved = validate_safe_user_folder(clean_bp)
            set_setting(REMOTE_BROWSER_PROFILE_KEY, str(resolved))
        else:
            set_setting(REMOTE_BROWSER_PROFILE_KEY, "")

    return get_remote_status()


def disable_remote_access_now() -> Dict[str, Any]:
    """Immediate kill switch: disables remote access and invalidates pending QR pairing codes."""
    set_setting(REMOTE_ENABLED_KEY, "false")
    with get_db_cursor() as cursor:
        cursor.execute("UPDATE remote_pairing_codes SET used = 1 WHERE used = 0")
    record_remote_audit("/api/remote/disable-now", "disabled", "Kill switch activated")
    record_timeline_event(
        event_type="remote_access",
        action="remote_disable",
        target="tailscale_listener",
        result="Disabled remote access immediately",
        undoable=False,
    )
    return {"enabled": False, "disabled_at": datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")}


def _render_qr_svg(content: str) -> str:
    try:
        import qrcode
        import qrcode.image.svg

        img = qrcode.make(content, image_factory=qrcode.image.svg.SvgPathImage)
        buf = io.BytesIO()
        img.save(buf)
        return buf.getvalue().decode("utf-8", errors="replace")
    except Exception:
        return ""


def create_pairing_qr(port: int = 8765) -> Dict[str, Any]:
    if not is_remote_access_enabled():
        raise ValueError("Enable Tailscale-only Remote Access before generating a pairing QR code.")
    ts_ip = get_configured_tailscale_ip()
    if not is_tailscale_ipv4(ts_ip):
        raise ValueError("No valid Tailscale IP configured.")

    raw_code = secrets.token_urlsafe(12)
    code_hash = _hash_secret(raw_code)
    expires_at = (datetime.now(timezone.utc) + timedelta(seconds=120)).strftime("%Y-%m-%d %H:%M:%S")
    pair_id = f"pair_{uuid.uuid4().hex[:8]}"

    with get_db_cursor() as cursor:
        cursor.execute("UPDATE remote_pairing_codes SET used = 1 WHERE used = 0")
        cursor.execute(
            "INSERT INTO remote_pairing_codes (id, code_hash, expires_at, used) VALUES (?, ?, ?, 0)",
            (pair_id, code_hash, expires_at),
        )

    pair_url = f"http://{ts_ip}:{int(port)}/remote?code={raw_code}"
    qr_svg = _render_qr_svg(pair_url)
    record_remote_audit("/api/remote/pair/qr", "created", f"120s single-use code for {ts_ip}")
    return {
        "pair_id": pair_id,
        "pairing_code": raw_code,
        "pairing_url": pair_url,
        "qr_svg": qr_svg,
        "expires_in_sec": 120,
    }


def exchange_pairing_code(
    pairing_code: str,
    device_name: str,
    client_ip: str = "",
) -> Dict[str, Any]:
    if not is_remote_access_enabled():
        raise PermissionError("Remote access is disabled.")

    rate_key = client_ip or "remote_pair"
    locked, rem = _RATE_LIMITER.check_locked(rate_key)
    if locked:
        record_remote_audit("/api/remote/mobile/pair", "lockout", f"Locked {rem}s", client_ip=client_ip)
        raise RuntimeError(f"Too many failed pairing attempts. Locked out for {rem}s.")

    code_hash = _hash_secret((pairing_code or "").strip())
    now_str = datetime.now(timezone.utc).strftime("%Y-%m-%d %H:%M:%S")

    with get_db_cursor() as cursor:
        cursor.execute(
            """
            SELECT id, expires_at, used FROM remote_pairing_codes
            WHERE code_hash = ?
            """,
            (code_hash,),
        )
        row = cursor.fetchone()
        if not row or row["used"] or str(row["expires_at"]) < now_str:
            just_locked = _RATE_LIMITER.record_failure(rate_key)
            record_remote_audit(
                "/api/remote/mobile/pair",
                "lockout" if just_locked else "rejected",
                "Too many failed pairing attempts" if just_locked else "Invalid/expired code",
                client_ip=client_ip,
            )
            if just_locked:
                raise RuntimeError("Too many failed attempts; device locked out for 300s.")
            raise PermissionError("Invalid or expired one-time pairing code.")

        cursor.execute("UPDATE remote_pairing_codes SET used = 1 WHERE id = ?", (row["id"],))
        dev_id = f"dev_{uuid.uuid4().hex[:10]}"
        raw_token = f"nxdev_{secrets.token_hex(24)}"
        clean_name = " ".join((device_name or "Mobile Device").strip().split())[:48] or "Mobile Device"
        cursor.execute(
            """
            INSERT INTO remote_devices (id, device_name, token_hash, token_prefix, revoked)
            VALUES (?, ?, ?, ?, 0)
            """,
            (dev_id, clean_name, _hash_secret(raw_token), raw_token[:10]),
        )

    _RATE_LIMITER.clear(rate_key)
    record_remote_audit("/api/remote/mobile/pair", "paired", f"Paired {clean_name}", device_id=dev_id, client_ip=client_ip)
    return {"device_id": dev_id, "device_name": clean_name, "device_token": raw_token}


def verify_remote_device_token(
    raw_token: str,
    client_ip: str = "",
    endpoint: str = "/api/remote/mobile",
) -> Dict[str, Any]:
    if not is_remote_access_enabled():
        raise PermissionError("Remote access is currently disabled.")

    rate_key = client_ip or "remote_auth"
    locked, rem = _RATE_LIMITER.check_locked(rate_key)
    if locked:
        record_remote_audit(endpoint, "lockout", f"Locked {rem}s", client_ip=client_ip)
        raise RuntimeError(f"Too many failed attempts. Locked out for {rem}s.")

    tok = (raw_token or "").strip()
    if not tok:
        _RATE_LIMITER.record_failure(rate_key)
        record_remote_audit(endpoint, "unauthorized", "Missing device token", client_ip=client_ip)
        raise PermissionError("Valid paired device token required.")

    tok_hash = _hash_secret(tok)
    with get_db_cursor() as cursor:
        cursor.execute(
            "SELECT id, device_name, revoked FROM remote_devices WHERE token_hash = ?",
            (tok_hash,),
        )
        row = cursor.fetchone()
        if not row or row["revoked"]:
            just_locked = _RATE_LIMITER.record_failure(rate_key)
            record_remote_audit(
                endpoint,
                "lockout" if just_locked else "unauthorized",
                "Locked after repeated auth failures" if just_locked else "Unknown or revoked token",
                client_ip=client_ip,
            )
            if just_locked:
                raise RuntimeError("Too many failed attempts; locked out for 300s.")
            raise PermissionError("Invalid or revoked device token.")
        cursor.execute("UPDATE remote_devices SET last_seen_at = CURRENT_TIMESTAMP WHERE id = ?", (row["id"],))
        dev = dict(row)

    _RATE_LIMITER.clear(rate_key)
    record_remote_audit(endpoint, "ok", dev["device_name"], device_id=dev["id"], client_ip=client_ip)
    return dev


def revoke_remote_device(device_id: str) -> bool:
    with get_db_cursor() as cursor:
        cursor.execute("UPDATE remote_devices SET revoked = 1 WHERE id = ?", (device_id,))
        changed = cursor.rowcount > 0
    if changed:
        record_remote_audit("/api/remote/devices/revoke", "revoked", device_id, device_id=device_id)
    return changed


def stage_remote_approval(
    action_kind: str,
    title: str,
    detail: str = "",
    payload: Optional[Dict[str, Any]] = None,
    requested_by: str = "local",
) -> Dict[str, Any]:
    app_id = f"rap_{uuid.uuid4().hex[:10]}"
    with get_db_cursor() as cursor:
        cursor.execute(
            """
            INSERT INTO remote_approvals (id, action_kind, title, detail, payload_json, status, requested_by)
            VALUES (?, ?, ?, ?, ?, 'pending', ?)
            """,
            (app_id, action_kind[:40], title[:140], detail[:300], json.dumps(payload or {}), requested_by[:40]),
        )
        cursor.execute("SELECT * FROM remote_approvals WHERE id = ?", (app_id,))
        row = dict(cursor.fetchone())
    row["payload"] = json.loads(row.pop("payload_json", "{}") or "{}")
    return row


def resolve_remote_approval(
    approval_id: str,
    approved: bool,
    resolved_by: str = "mobile",
) -> Dict[str, Any]:
    with get_db_cursor() as cursor:
        cursor.execute("SELECT * FROM remote_approvals WHERE id = ?", (approval_id,))
        row = cursor.fetchone()
        if not row:
            raise KeyError("Approval item not found.")
        item = dict(row)

    if item["status"] != "pending":
        raise ValueError("Approval item already resolved.")

    unlocked, lock_msg = is_windows_session_unlocked()
    warning: Optional[str] = None
    if approved and item["action_kind"] == "desktop_click" and not unlocked:
        warning = lock_msg
        new_status = "denied"
    else:
        new_status = "approved" if approved else "denied"

    with get_db_cursor() as cursor:
        cursor.execute(
            """
            UPDATE remote_approvals
            SET status = ?, resolved_by = ?, resolved_at = CURRENT_TIMESTAMP
            WHERE id = ?
            """,
            (new_status, resolved_by[:48], approval_id),
        )
        cursor.execute("SELECT * FROM remote_approvals WHERE id = ?", (approval_id,))
        updated = dict(cursor.fetchone())

    updated["payload"] = json.loads(updated.pop("payload_json", "{}") or "{}")
    if warning:
        updated["warning"] = warning
    record_remote_audit(
        f"/api/remote/approvals/{approval_id}",
        new_status,
        warning or item["title"],
    )
    return updated


def get_remote_status() -> Dict[str, Any]:
    unlocked, lock_msg = is_windows_session_unlocked()
    with get_db_cursor() as cursor:
        cursor.execute(
            "SELECT id, device_name, token_prefix, revoked, last_seen_at, created_at FROM remote_devices ORDER BY datetime(created_at) DESC"
        )
        devices = [dict(r) for r in cursor.fetchall()]
        cursor.execute(
            "SELECT * FROM remote_approvals ORDER BY CASE WHEN status='pending' THEN 0 ELSE 1 END, datetime(created_at) DESC LIMIT 30"
        )
        approvals = []
        for r in cursor.fetchall():
            d = dict(r)
            d["payload"] = json.loads(d.pop("payload_json", "{}") or "{}")
            approvals.append(d)
        cursor.execute(
            "SELECT id, device_id, client_ip, endpoint, outcome, detail, created_at FROM remote_audit_log ORDER BY id DESC LIMIT 40"
        )
        audit_logs = [dict(r) for r in cursor.fetchall()]

    for d in devices:
        d["revoked"] = bool(d["revoked"])

    return {
        "enabled": is_remote_access_enabled(),
        "warning": (
            "Remote access exposes status & approval controls strictly over your Tailscale private network. Keep OFF unless needed."
        ),
        "tailscale_ip": get_configured_tailscale_ip(),
        "detected_tailscale_ips": detect_tailscale_ips(),
        "browser_profile_path": get_setting(REMOTE_BROWSER_PROFILE_KEY) or "",
        "browser_profile_note": (
            "Use a separate secondary browser profile logged into a dedicated account. AI never reads or types passwords."
        ),
        "session_unlocked": unlocked,
        "session_lock_warning": None if unlocked else lock_msg,
        "sqlcipher": get_sqlcipher_status(),
        "devices": devices,
        "approvals": approvals,
        "audit_logs": audit_logs,
    }


def build_mobile_remote_html() -> str:
    return """<!DOCTYPE html>
<html lang="en">
<head>
  <meta charset="UTF-8" />
  <meta name="viewport" content="width=device-width, initial-scale=1.0" />
  <title>NEXUS Remote — Status & Approvals</title>
  <style>
    body { margin: 0; font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", sans-serif; background: #0f172a; color: #f1f5f9; padding: 16px; }
    .wrap { max-width: 520px; margin: 0 auto; display: flex; flex-direction: column; gap: 14px; }
    .card { background: rgba(30, 41, 59, 0.9); border: 1px solid rgba(255,255,255,0.12); border-radius: 18px; padding: 14px; }
    h1 { font-size: 18px; margin: 0 0 4px; }
    .muted { font-size: 12px; color: #94a3b8; }
    input, button { font: inherit; border-radius: 999px; border: 1px solid rgba(255,255,255,0.18); padding: 8px 14px; }
    input { background: rgba(15,23,42,0.8); color: #f8fafc; width: 100%; box-sizing: border-box; margin-top: 6px; }
    button { background: #38bdf8; color: #0f172a; font-weight: 600; cursor: pointer; margin-top: 8px; }
    .danger { background: #f43f5e; color: #fff; }
    .row { display: flex; gap: 8px; flex-wrap: wrap; }
  </style>
</head>
<body>
  <div class="wrap">
    <div class="card">
      <h1>NEXUS Remote (Tailscale Only)</h1>
      <div class="muted">Status &amp; Risky Approval Cards first. Pair once with your 120s code or enter device token.</div>
      <input id="codeInput" placeholder="One-time pairing code (or leave blank if already paired)" />
      <input id="devName" placeholder="Device name (e.g. Pixel Phone)" value="Mobile Companion" />
      <button onclick="pairDevice()">Pair Device</button>
    </div>
    <div id="statusCard" class="card"><div class="muted">Not connected yet.</div></div>
    <div id="approvalsCard" class="card"><div class="muted">Pending approvals will appear here once paired.</div></div>
  </div>
  <script>
    const qs = new URLSearchParams(location.search);
    if (qs.get('code')) document.getElementById('codeInput').value = qs.get('code');
    let devToken = '';
    async function pairDevice() {
      const code = document.getElementById('codeInput').value.trim();
      const device_name = document.getElementById('devName').value.trim() || 'Mobile';
      const r = await fetch('/api/remote/mobile/pair', {
        method: 'POST', headers: {'Content-Type': 'application/json'},
        body: JSON.stringify({ pairing_code: code, device_name })
      });
      const d = await r.json();
      if (!r.ok) { alert(d.detail || 'Pairing failed'); return; }
      devToken = d.device_token;
      await refreshMobile();
    }
    async function refreshMobile() {
      if (!devToken) return;
      const r = await fetch('/api/remote/mobile/status', { headers: { 'X-NEXUS-Device-Token': devToken } });
      const d = await r.json();
      if (!r.ok) { document.getElementById('statusCard').textContent = d.detail || 'Unauthorized'; return; }
      document.getElementById('statusCard').innerHTML =
        '<strong>Host Status:</strong> CPU ' + d.metrics.cpu_percent + '% · Free RAM ' + d.metrics.ram_available_gb + ' GB' +
        '<div class="muted">' + (d.session_unlocked ? 'Windows Session: Unlocked' : ('WARNING: ' + d.session_lock_warning)) + '</div>';
      const pend = (d.approvals || []).filter(a => a.status === 'pending');
      document.getElementById('approvalsCard').innerHTML = pend.length ? pend.map(a =>
        '<div style="margin-bottom:8px"><strong>' + a.title + '</strong><div class="muted">' + a.detail + '</div>' +
        '<div class="row"><button onclick="actApproval(\\'' + a.id + '\\', true)">Approve</button>' +
        '<button class="danger" onclick="actApproval(\\'' + a.id + '\\', false)">Deny</button></div></div>'
      ).join('') : '<div class="muted">No pending approvals.</div>';
    }
    async function actApproval(id, approved) {
      await fetch('/api/remote/mobile/approvals/' + encodeURIComponent(id), {
        method: 'POST',
        headers: { 'Content-Type': 'application/json', 'X-NEXUS-Device-Token': devToken },
        body: JSON.stringify({ approved })
      });
      await refreshMobile();
    }
  </script>
</body>
</html>"""
