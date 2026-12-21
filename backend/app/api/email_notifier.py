"""
Read-Only Local Email Notifier API endpoints (/api/email/*).
Protected by HostValidationMiddleware and SessionAuthMiddleware (X-NEXUS-Token required).
"""
from typing import List, Optional
from fastapi import APIRouter, HTTPException
from pydantic import BaseModel

from app.services.email_notifier import (
    clear_email_credentials,
    get_email_notifier_status,
    mark_email_notification_seen,
    save_email_notifier_config,
    sync_email_notifications_once,
)

router = APIRouter(prefix="/api/email", tags=["EmailNotifier"])


class EmailConfigRequest(BaseModel):
    enabled: bool
    provider_preset: str = "gmail_app_password"
    imap_host: Optional[str] = None
    imap_port: int = 993
    username: str = ""
    app_password: Optional[str] = None
    webmail_base_url: Optional[str] = None
    company_domains: Optional[List[str]] = None
    payment_keywords: Optional[List[str]] = None
    confirm_risk: bool = False
    input_source: str = "unknown"


class EmailSyncRequest(BaseModel):
    max_messages: int = 25
    input_source: str = "unknown"


class EmailCredentialsDeleteRequest(BaseModel):
    input_source: str = "unknown"


def _require_user_source(input_source: str) -> None:
    if input_source != "user_typed":
        raise HTTPException(
            status_code=403,
            detail="Email Notifier changes and syncs require explicit user interaction.",
        )


@router.get("/status")
def email_status_endpoint():
    """Return non-secret config, Google policy note, vault status, and metadata-only notifications."""
    return get_email_notifier_status()


@router.post("/config")
def email_config_endpoint(req: EmailConfigRequest):
    _require_user_source(req.input_source)
    try:
        return save_email_notifier_config(
            enabled=req.enabled,
            provider_preset=req.provider_preset,
            imap_host=req.imap_host,
            imap_port=req.imap_port,
            username=req.username,
            app_password=req.app_password,
            webmail_base_url=req.webmail_base_url,
            company_domains=req.company_domains,
            payment_keywords=req.payment_keywords,
            confirm_risk=req.confirm_risk,
        )
    except ValueError as exc:
        raise HTTPException(status_code=400, detail=str(exc))
    except RuntimeError as exc:
        raise HTTPException(status_code=500, detail=str(exc))


@router.post("/sync")
def email_sync_endpoint(req: EmailSyncRequest):
    _require_user_source(req.input_source)
    try:
        return sync_email_notifications_once(max_messages=req.max_messages)
    except ValueError as exc:
        raise HTTPException(status_code=400, detail=str(exc))
    except RuntimeError as exc:
        raise HTTPException(status_code=502, detail=str(exc))


@router.post("/notifications/{notification_id}/seen")
def email_mark_seen_endpoint(notification_id: str):
    updated = mark_email_notification_seen(notification_id)
    if not updated:
        raise HTTPException(status_code=404, detail="Notification not found.")
    return {"marked_seen": True, "id": notification_id}


@router.delete("/credentials")
def email_credentials_delete_endpoint(input_source: str = "unknown"):
    _require_user_source(input_source)
    return clear_email_credentials()
