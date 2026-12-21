"""
Read-Only Local Email Notifier Service (Master Plan Batch 11).

Security & Privacy Architecture:
- Read-only IMAP over TLS (App Password stored exclusively in Windows Credential
  Manager via `win32cred`, or user-supplied BYO local credentials).
- Public desktop apps requesting Google's restricted Gmail OAuth scopes require
  OAuth Verification + annual third-party CASA security audit, so NEXUS does not
  ship restricted Gmail OAuth tokens.
- Processes message snippets strictly in RAM and persists ONLY `sender`,
  `subject`, `category`, `message_link`, and timestamp (never email bodies).
- Every parsed email object is explicitly tagged `input_source="email_untrusted"`
  and NEVER routes to action execution, file access, or desktop automation.
- Notifies solely on `payment` and `company` categories with a safe HTTPS link
  built by code (never trusting links extracted from email HTML/body text).
"""
from __future__ import annotations

import email
from email.header import decode_header
from email.utils import parseaddr
import hashlib
import imaplib
import json
import re
from typing import Any, Callable, Dict, List, Optional, Tuple
from urllib.parse import quote_plus, urlparse
import uuid

from app.core.scrubber import redact_secrets
from app.db.database import get_db_cursor
from app.services.timeline import record_timeline_event

try:
    import win32cred  # type: ignore
except ImportError:  # pragma: no cover - fallback only on non-Windows test hosts
    win32cred = None


MAX_EMAIL_NOTIFICATION_ROWS = 200
MAX_SYNC_MESSAGES = 25
CRED_TARGET_PREFIX = "NEXUS/EmailNotifier/"

GOOGLE_GMAIL_POLICY_NOTE = (
    "Google's restricted Gmail API scopes (gmail.readonly, gmail.metadata, gmail.modify) "
    "require OAuth App Verification plus an annual third-party CASA security audit for public apps. "
    "NEXUS keeps things simple and private: use read-only IMAP with an App Password stored in "
    "Windows Credential Manager, or supply your own local BYO credentials."
)

PROVIDER_PRESETS: Dict[str, Dict[str, Any]] = {
    "gmail_app_password": {
        "label": "Gmail (App Password via Windows Vault)",
        "imap_host": "imap.gmail.com",
        "imap_port": 993,
        "webmail_base_url": "https://mail.google.com/mail/u/0/#search/",
    },
    "outlook_imap": {
        "label": "Outlook / Microsoft 365 (IMAP)",
        "imap_host": "outlook.office365.com",
        "imap_port": 993,
        "webmail_base_url": "https://outlook.live.com/mail/0/",
    },
    "byo_custom_imap": {
        "label": "Bring-Your-Own IMAP Credentials",
        "imap_host": "",
        "imap_port": 993,
        "webmail_base_url": "https://mail.google.com/mail/u/0/#search/",
    },
}

DEFAULT_PAYMENT_KEYWORDS = (
    "invoice",
    "receipt",
    "payment",
    "paid",
    "billing",
    "transaction",
    "debited",
    "credited",
    "refund",
    "statement",
    "subscription",
    "upi",
    "payout",
    "tax invoice",
    "wire transfer",
)

DEFAULT_COMPANY_KEYWORDS = (
    "offer letter",
    "interview",
    "onboarding",
    "payroll",
    "payslip",
    "hr ",
    "human resources",
    "recruiter",
    "contract",
    "nda",
    "employer",
    "timesheet",
    "standup",
    "company update",
)

AUTOMATED_NO_REPLY_HINTS = ("noreply@", "no-reply@", "billing@", "payments@", "receipts@")


def _vault_target_name(username: str) -> str:
    clean_user = (username or "default").strip().lower()
    return f"{CRED_TARGET_PREFIX}{clean_user}"


def store_app_password(username: str, app_password: str, cred_backend: Any = None) -> bool:
    """Persist IMAP app password securely in Windows Credential Manager (never SQLite)."""
    backend = cred_backend or win32cred
    if backend is None:
        raise RuntimeError("Windows Credential Manager (win32cred) is unavailable on this host.")
    clean_user = (username or "").strip()
    if not clean_user:
        raise ValueError("Email username is required before storing an App Password.")
    secret = (app_password or "").strip()
    if len(secret) < 8:
        raise ValueError("App Password must be at least 8 characters.")

    cred = {
        "Type": getattr(backend, "CRED_TYPE_GENERIC", 1),
        "TargetName": _vault_target_name(clean_user),
        "UserName": clean_user,
        "CredentialBlob": secret,
        "Comment": "NEXUS Read-Only Email Notifier App Password",
        "Persist": getattr(backend, "CRED_PERSIST_LOCAL_MACHINE", 2),
    }
    try:
        backend.CredWrite(cred, 0)
    except Exception as first_exc:
        try:
            backend.CredDelete(
                _vault_target_name(clean_user),
                getattr(backend, "CRED_TYPE_GENERIC", 1),
                0,
            )
        except Exception:
            pass
        try:
            backend.CredWrite(cred, 0)
        except Exception as exc:
            raise RuntimeError(f"Could not save App Password in Windows Credential Manager: {exc or first_exc}") from exc
    return True


def read_app_password(username: str, cred_backend: Any = None) -> Optional[str]:
    """Read IMAP app password from Windows Credential Manager strictly in memory."""
    backend = cred_backend or win32cred
    clean_user = (username or "").strip()
    if backend is None or not clean_user:
        return None
    try:
        data = backend.CredRead(
            _vault_target_name(clean_user),
            getattr(backend, "CRED_TYPE_GENERIC", 1),
            0,
        )
    except Exception:
        return None
    blob = data.get("CredentialBlob") if isinstance(data, dict) else None
    if isinstance(blob, bytes):
        return blob.decode("utf-16-le", errors="ignore").rstrip("\x00")
    if isinstance(blob, str):
        return blob
    return None


def delete_app_password(username: str, cred_backend: Any = None) -> bool:
    """Delete stored App Password from Windows Credential Manager."""
    backend = cred_backend or win32cred
    clean_user = (username or "").strip()
    if backend is None or not clean_user:
        return False
    try:
        backend.CredDelete(
            _vault_target_name(clean_user),
            getattr(backend, "CRED_TYPE_GENERIC", 1),
            0,
        )
        return True
    except Exception:
        return False


def _validate_https_webmail_base(url: str) -> str:
    candidate = (url or "").strip() or "https://mail.google.com/mail/u/0/#search/"
    parsed = urlparse(candidate)
    if parsed.scheme != "https" or not parsed.netloc:
        raise ValueError("webmail_base_url must be a valid https:// URL.")
    return candidate


def _decode_mime_header(value: Optional[str]) -> str:
    if not value:
        return ""
    parts: List[str] = []
    for chunk, encoding in decode_header(value):
        if isinstance(chunk, bytes):
            parts.append(chunk.decode(encoding or "utf-8", errors="replace"))
        else:
            parts.append(str(chunk))
    return re.sub(r"\s+", " ", "".join(parts)).strip()


def build_safe_message_link(webmail_base_url: str, subject: str, message_id: str = "") -> str:
    """
    Construct a code-validated HTTPS webmail search link.
    Never extracts or follows arbitrary URLs contained inside untrusted email bodies.
    """
    base = _validate_https_webmail_base(webmail_base_url)
    clean_msg_id = (message_id or "").strip().strip("<>")
    if "mail.google.com" in base and clean_msg_id and re.match(r"^[A-Za-z0-9._@+-]{4,180}$", clean_msg_id):
        return f"{base.rstrip('/')}/{quote_plus('rfc822msgid:' + clean_msg_id)}"
    if "mail.google.com" in base:
        query = re.sub(r"\s+", " ", (subject or "inbox").strip())[:80]
        return f"{base.rstrip('/')}/{quote_plus(query)}"
    return base


def classify_untrusted_email(
    sender: str,
    subject: str,
    body_preview: str = "",
    company_domains: Optional[List[str]] = None,
    payment_keywords: Optional[List[str]] = None,
) -> str:
    """
    Classify an email locally in memory as 'payment', 'company', or 'other'.
    Treats all fields strictly as untrusted passive text (`input_source='email_untrusted'`).
    """
    sender_l = (sender or "").lower()
    subject_l = (subject or "").lower()
    # Scrub body preview in memory before inspecting tokens; never store body_preview anywhere.
    preview_l = redact_secrets(body_preview or "")[:600].lower()
    combined = f"{sender_l} {subject_l} {preview_l}"

    extra_pay = tuple(k.strip().lower() for k in (payment_keywords or []) if k.strip())
    for kw in DEFAULT_PAYMENT_KEYWORDS + extra_pay:
        if kw in combined:
            return "payment"

    _, email_addr = parseaddr(sender_l)
    sender_domain = email_addr.split("@", 1)[1].strip() if "@" in email_addr else ""
    allowed_domains = [d.strip().lower().lstrip("@") for d in (company_domains or []) if d.strip()]
    if sender_domain and any(sender_domain == dom or sender_domain.endswith(f".{dom}") for dom in allowed_domains):
        return "company"

    if any(kw in combined for kw in DEFAULT_COMPANY_KEYWORDS):
        return "company"

    return "other"


def _load_config_row() -> Dict[str, Any]:
    with get_db_cursor() as cursor:
        cursor.execute(
            """
            SELECT enabled, provider_preset, imap_host, imap_port, username,
                   webmail_base_url, company_domains_json, payment_keywords_json,
                   last_sync_at, last_error, updated_at
            FROM email_notifier_config
            WHERE id = 1
            """
        )
        row = cursor.fetchone()
    if row is None:
        return {
            "enabled": False,
            "provider_preset": "gmail_app_password",
            "imap_host": "imap.gmail.com",
            "imap_port": 993,
            "username": "",
            "webmail_base_url": "https://mail.google.com/mail/u/0/#search/",
            "company_domains": [],
            "payment_keywords": [],
            "last_sync_at": None,
            "last_error": "",
            "updated_at": None,
        }
    return {
        "enabled": bool(row["enabled"]),
        "provider_preset": row["provider_preset"],
        "imap_host": row["imap_host"],
        "imap_port": int(row["imap_port"] or 993),
        "username": row["username"] or "",
        "webmail_base_url": row["webmail_base_url"],
        "company_domains": json.loads(row["company_domains_json"] or "[]"),
        "payment_keywords": json.loads(row["payment_keywords_json"] or "[]"),
        "last_sync_at": row["last_sync_at"],
        "last_error": row["last_error"] or "",
        "updated_at": row["updated_at"],
    }


def list_email_notifications(
    limit: int = 50,
    only_notified: bool = True,
    unread_only: bool = False,
) -> List[Dict[str, Any]]:
    capped = max(1, min(int(limit), MAX_EMAIL_NOTIFICATION_ROWS))
    clauses: List[str] = []
    if only_notified:
        clauses.append("notified = 1")
    if unread_only:
        clauses.append("seen = 0")
    where_sql = f"WHERE {' AND '.join(clauses)}" if clauses else ""
    with get_db_cursor() as cursor:
        cursor.execute(
            f"""
            SELECT id, sender, subject, category, message_link, input_source,
                   notified, seen, received_at, created_at
            FROM email_notifications
            {where_sql}
            ORDER BY created_at DESC, rowid DESC
            LIMIT ?
            """,
            (capped,),
        )
        rows = cursor.fetchall()
    return [
        {
            "id": r["id"],
            "sender": r["sender"],
            "subject": r["subject"],
            "category": r["category"],
            "message_link": r["message_link"],
            "input_source": r["input_source"],
            "notified": bool(r["notified"]),
            "seen": bool(r["seen"]),
            "received_at": r["received_at"] or "",
            "created_at": r["created_at"],
        }
        for r in rows
    ]


def get_email_notifier_status(cred_backend: Any = None) -> Dict[str, Any]:
    cfg = _load_config_row()
    has_pw = bool(read_app_password(cfg["username"], cred_backend=cred_backend))
    notifications = list_email_notifications(limit=30, only_notified=True, unread_only=False)
    unread_count = sum(1 for item in notifications if not item["seen"])
    return {
        **cfg,
        "has_app_password": has_pw,
        "vault_available": (cred_backend or win32cred) is not None,
        "read_only": True,
        "stores_body": False,
        "google_policy_note": GOOGLE_GMAIL_POLICY_NOTE,
        "provider_presets": PROVIDER_PRESETS,
        "unread_count": unread_count,
        "notifications": notifications,
    }


def save_email_notifier_config(
    enabled: bool,
    provider_preset: str = "gmail_app_password",
    imap_host: Optional[str] = None,
    imap_port: int = 993,
    username: str = "",
    app_password: Optional[str] = None,
    webmail_base_url: Optional[str] = None,
    company_domains: Optional[List[str]] = None,
    payment_keywords: Optional[List[str]] = None,
    confirm_risk: bool = False,
    cred_backend: Any = None,
) -> Dict[str, Any]:
    preset_key = provider_preset if provider_preset in PROVIDER_PRESETS else "byo_custom_imap"
    preset = PROVIDER_PRESETS[preset_key]

    clean_user = (username or "").strip()
    clean_host = ((imap_host if imap_host is not None else preset["imap_host"]) or "").strip()
    port = int(imap_port or preset["imap_port"] or 993)
    if port < 1 or port > 65535:
        raise ValueError("IMAP port must be between 1 and 65535.")
    if not clean_host or any(ch.isspace() for ch in clean_host):
        raise ValueError("A valid IMAP hostname (for example imap.gmail.com) is required.")

    safe_webmail = _validate_https_webmail_base(webmail_base_url or preset["webmail_base_url"])

    if enabled and not clean_user:
        raise ValueError("Email username is required before enabling Email Notifier.")
    if enabled and not confirm_risk:
        raise ValueError("Please confirm the read-only local email processing notice before enabling.")

    if app_password and app_password.strip():
        clean_pw = re.sub(r"\s+", "", app_password) if preset_key == "gmail_app_password" else app_password.strip()
        store_app_password(clean_user, clean_pw, cred_backend=cred_backend)

    clean_domains = [
        d.strip().lower().lstrip("@")[:100]
        for d in (company_domains or [])
        if d and d.strip()
    ][:25]
    clean_keywords = [k.strip().lower()[:60] for k in (payment_keywords or []) if k and k.strip()][:25]

    with get_db_cursor() as cursor:
        cursor.execute(
            """
            UPDATE email_notifier_config
            SET enabled = ?,
                provider_preset = ?,
                imap_host = ?,
                imap_port = ?,
                username = ?,
                webmail_base_url = ?,
                company_domains_json = ?,
                payment_keywords_json = ?,
                last_error = '',
                updated_at = CURRENT_TIMESTAMP
            WHERE id = 1
            """,
            (
                1 if enabled else 0,
                preset_key,
                clean_host,
                port,
                clean_user,
                safe_webmail,
                json.dumps(clean_domains),
                json.dumps(clean_keywords),
            ),
        )

    record_timeline_event(
        event_type="email",
        action="email_config",
        target=f"{clean_host}:{port}",
        result="Email Notifier enabled (read-only)." if enabled else "Email Notifier disabled.",
        undoable=False,
    )
    return get_email_notifier_status(cred_backend=cred_backend)


def clear_email_credentials(cred_backend: Any = None) -> Dict[str, Any]:
    cfg = _load_config_row()
    removed = delete_app_password(cfg["username"], cred_backend=cred_backend)
    with get_db_cursor() as cursor:
        cursor.execute(
            "UPDATE email_notifier_config SET enabled = 0, updated_at = CURRENT_TIMESTAMP WHERE id = 1"
        )
    record_timeline_event(
        event_type="email",
        action="email_credentials_removed",
        target="Windows Credential Manager",
        result="App password removed and Email Notifier disabled." if removed else "Email Notifier disabled.",
        undoable=False,
    )
    return {"removed": removed, "status": get_email_notifier_status(cred_backend=cred_backend)}


def mark_email_notification_seen(notification_id: str) -> bool:
    with get_db_cursor() as cursor:
        cursor.execute(
            "UPDATE email_notifications SET seen = 1 WHERE id = ?",
            (notification_id,),
        )
        return cursor.rowcount > 0


def _extract_body_snippet_for_ram_classifier(msg: email.message.Message) -> str:
    """Extract short plain-text snippet strictly in RAM for local keyword matching; never persisted."""
    chunks: List[str] = []
    if msg.is_multipart():
        for part in msg.walk():
            if part.get_content_type() == "text/plain" and "attachment" not in str(part.get("Content-Disposition") or "").lower():
                payload = part.get_payload(decode=True)
                if isinstance(payload, bytes):
                    charset = part.get_content_charset() or "utf-8"
                    chunks.append(payload.decode(charset, errors="replace")[:800])
                    break
    else:
        payload = msg.get_payload(decode=True)
        if isinstance(payload, bytes):
            charset = msg.get_content_charset() or "utf-8"
            chunks.append(payload.decode(charset, errors="replace")[:800])
    return " ".join(chunks)[:800]


def process_raw_email_bytes(
    raw_bytes: bytes,
    webmail_base_url: str,
    company_domains: Optional[List[str]] = None,
    payment_keywords: Optional[List[str]] = None,
) -> Dict[str, Any]:
    """
    Parse raw RFC822 message in RAM, classify locally, and return metadata-only dict.
    Never returns email body text; marks output `input_source='email_untrusted'`.
    """
    msg = email.message_from_bytes(raw_bytes)
    sender_raw = _decode_mime_header(msg.get("From"))
    name, addr = parseaddr(sender_raw)
    clean_sender = redact_secrets(f"{name} <{addr}>".strip() if name and addr else (addr or sender_raw or "Unknown"))[:180]
    clean_subject = redact_secrets(_decode_mime_header(msg.get("Subject")) or "(No Subject)")[:240]
    received_at = _decode_mime_header(msg.get("Date"))[:80]
    message_id = _decode_mime_header(msg.get("Message-ID"))[:180]

    # Inspect snippet transiently in RAM only; delete reference immediately after classification.
    body_snippet = _extract_body_snippet_for_ram_classifier(msg)
    category = classify_untrusted_email(
        sender=clean_sender,
        subject=clean_subject,
        body_preview=body_snippet,
        company_domains=company_domains,
        payment_keywords=payment_keywords,
    )
    del body_snippet

    notified = category in ("payment", "company")
    safe_link = build_safe_message_link(webmail_base_url, clean_subject, message_id=message_id)
    dedupe_basis = f"{message_id}|{clean_sender}|{clean_subject}|{received_at}".encode("utf-8", errors="ignore")
    dedupe_key = hashlib.sha256(dedupe_basis).hexdigest()

    return {
        "dedupe_key": dedupe_key,
        "sender": clean_sender,
        "subject": clean_subject,
        "category": category,
        "message_link": safe_link,
        "input_source": "email_untrusted",
        "notified": notified,
        "received_at": received_at,
    }


def _default_imap_factory(host: str, port: int) -> imaplib.IMAP4_SSL:
    return imaplib.IMAP4_SSL(host, port, timeout=10)


def sync_email_notifications_once(
    max_messages: int = MAX_SYNC_MESSAGES,
    cred_backend: Any = None,
    imap_factory: Optional[Callable[[str, int], Any]] = None,
) -> Dict[str, Any]:
    """
    Execute a single read-only IMAP check on demand (no background polling when disabled).
    Persists strictly metadata (`sender`, `subject`, `category`, `message_link`, `received_at`).
    """
    cfg = _load_config_row()
    if not cfg["enabled"]:
        raise ValueError("Email Notifier is disabled. Enable it in Settings before checking mail.")
    app_pw = read_app_password(cfg["username"], cred_backend=cred_backend)
    if not app_pw:
        raise ValueError("No App Password found in Windows Credential Manager for this account.")

    cap = max(1, min(int(max_messages), MAX_SYNC_MESSAGES))
    factory = imap_factory or _default_imap_factory
    client = None
    checked = 0
    new_notifications: List[Dict[str, Any]] = []

    try:
        client = factory(cfg["imap_host"], cfg["imap_port"])
        client.login(cfg["username"], app_pw)
        status, _ = client.select("INBOX", readonly=True)
        if status != "OK":
            raise RuntimeError("Could not open INBOX in read-only mode.")

        search_status, msg_nums = client.search(None, "UNSEEN")
        raw_ids = msg_nums[0].split() if search_status == "OK" and msg_nums and msg_nums[0] else []
        scan_mode = "unseen"
        if not raw_ids:
            all_status, all_nums = client.search(None, "ALL")
            all_ids = all_nums[0].split() if all_status == "OK" and all_nums and all_nums[0] else []
            target_ids = all_ids[-min(cap, 10):]
            scan_mode = "recent"
        else:
            target_ids = raw_ids[-cap:]

        for msg_num in target_ids:
            fetch_status, fetched = client.fetch(msg_num, "(BODY.PEEK[])")
            if fetch_status != "OK" or not fetched:
                continue
            raw_bytes = None
            for part in fetched:
                if isinstance(part, tuple) and len(part) >= 2 and isinstance(part[1], (bytes, bytearray)):
                    raw_bytes = bytes(part[1])
                    break
            if not raw_bytes:
                continue

            checked += 1
            parsed = process_raw_email_bytes(
                raw_bytes,
                webmail_base_url=cfg["webmail_base_url"],
                company_domains=cfg["company_domains"],
                payment_keywords=cfg["payment_keywords"],
            )
            if not parsed["notified"]:
                continue

            notif_id = f"mail_{uuid.uuid4().hex[:12]}"
            with get_db_cursor() as cursor:
                cursor.execute(
                    """
                    INSERT OR IGNORE INTO email_notifications
                    (id, dedupe_key, sender, subject, category, message_link, input_source, notified, seen, received_at)
                    VALUES (?, ?, ?, ?, ?, ?, 'email_untrusted', 1, 0, ?)
                    """,
                    (
                        notif_id,
                        parsed["dedupe_key"],
                        parsed["sender"],
                        parsed["subject"],
                        parsed["category"],
                        parsed["message_link"],
                        parsed["received_at"],
                    ),
                )
                if cursor.rowcount > 0:
                    new_notifications.append(
                        {
                            "id": notif_id,
                            "sender": parsed["sender"],
                            "subject": parsed["subject"],
                            "category": parsed["category"],
                            "message_link": parsed["message_link"],
                            "input_source": "email_untrusted",
                            "notified": True,
                            "seen": False,
                            "received_at": parsed["received_at"],
                        }
                    )

        with get_db_cursor() as cursor:
            cursor.execute(
                "DELETE FROM email_notifications WHERE id NOT IN "
                "(SELECT id FROM email_notifications ORDER BY created_at DESC, rowid DESC LIMIT ?)",
                (MAX_EMAIL_NOTIFICATION_ROWS,),
            )
            cursor.execute(
                "UPDATE email_notifier_config SET last_sync_at = CURRENT_TIMESTAMP, last_error = '' WHERE id = 1"
            )
    except Exception as exc:
        raw_err = redact_secrets(str(exc))
        if "AUTHENTICATIONFAILED" in raw_err.upper():
            safe_err = (
                "Gmail rejected the credentials (AUTHENTICATIONFAILED). Use a 16-letter Google App Password "
                "(not your regular Gmail password; no Google API key needed), click 'Save & Enable Read-Only', "
                "and check that IMAP is enabled in Gmail settings."
            )
        else:
            safe_err = raw_err[:200]
        with get_db_cursor() as cursor:
            cursor.execute(
                "UPDATE email_notifier_config SET last_error = ? WHERE id = 1",
                (safe_err,),
            )
        raise RuntimeError(safe_err) from exc
    finally:
        if client is not None:
            try:
                client.logout()
            except Exception:
                pass

    record_timeline_event(
        event_type="email",
        action="email_sync",
        target=cfg["imap_host"],
        result=f"Checked {checked} {scan_mode} email(s); {len(new_notifications)} new payment/company alert(s).",
        undoable=False,
    )

    return {
        "checked": checked,
        "scan_mode": scan_mode,
        "new_count": len(new_notifications),
        "new_notifications": new_notifications,
        "status": get_email_notifier_status(cred_backend=cred_backend),
    }
