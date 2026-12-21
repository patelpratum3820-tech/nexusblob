"""
Optional Tailscale-Only Remote Access API endpoints (/api/remote/* & GET /remote).
Local desktop management requires X-NEXUS-Token; mobile routes require paired
per-device tokens and Tailscale private network checks (OFF by default).
"""
from typing import Any, Dict, Optional
from fastapi import APIRouter, HTTPException, Request
from fastapi.responses import HTMLResponse
from pydantic import BaseModel

from app.services.remote_access import (
    build_mobile_remote_html,
    create_pairing_qr,
    disable_remote_access_now,
    exchange_pairing_code,
    export_encrypted_db_backup,
    get_remote_status,
    revoke_remote_device,
    resolve_remote_approval,
    set_remote_access_config,
    stage_remote_approval,
)
from app.services.resource_mgr import ResourceManager

router = APIRouter(tags=["RemoteAccess"])


class RemoteConfigRequest(BaseModel):
    enabled: bool
    tailscale_ip: Optional[str] = None
    browser_profile_path: Optional[str] = None
    confirm_risk: bool = False


class RemoteQrRequest(BaseModel):
    port: int = 8765


class MobilePairRequest(BaseModel):
    pairing_code: str
    device_name: str = "Mobile Companion"


class RemoteApprovalStageRequest(BaseModel):
    action_kind: str
    title: str
    detail: str = ""
    payload: Optional[Dict[str, Any]] = None


class RemoteApprovalResolveRequest(BaseModel):
    approved: bool = False


class EncryptedBackupRequest(BaseModel):
    passphrase: str


@router.get("/remote", response_class=HTMLResponse)
def mobile_remote_page():
    """Minimal self-contained Mobile Status & Approval Card web page (no secrets/user data embedded)."""
    return HTMLResponse(content=build_mobile_remote_html())


@router.get("/api/remote/status")
def remote_status_endpoint():
    return get_remote_status()


@router.post("/api/remote/config")
def remote_config_endpoint(req: RemoteConfigRequest):
    try:
        return set_remote_access_config(
            enabled=req.enabled,
            tailscale_ip=req.tailscale_ip,
            browser_profile_path=req.browser_profile_path,
            confirm_risk=req.confirm_risk,
        )
    except ValueError as exc:
        raise HTTPException(status_code=400, detail=str(exc))


@router.post("/api/remote/disable-now")
def remote_disable_now_endpoint():
    """Instant kill switch disabling Tailscale remote access and burning pending pairing codes."""
    return disable_remote_access_now()


@router.post("/api/remote/pair/qr")
def remote_pair_qr_endpoint(req: RemoteQrRequest):
    try:
        return create_pairing_qr(port=req.port)
    except ValueError as exc:
        raise HTTPException(status_code=400, detail=str(exc))


@router.post("/api/remote/devices/{device_id}/revoke")
def revoke_device_endpoint(device_id: str):
    if not revoke_remote_device(device_id):
        raise HTTPException(status_code=404, detail="Device not found.")
    return {"revoked": True, "device_id": device_id}


@router.post("/api/remote/approvals/stage")
def stage_approval_endpoint(req: RemoteApprovalStageRequest):
    return stage_remote_approval(
        action_kind=req.action_kind,
        title=req.title,
        detail=req.detail,
        payload=req.payload,
    )


@router.post("/api/remote/approvals/{approval_id}")
def resolve_local_approval_endpoint(approval_id: str, req: RemoteApprovalResolveRequest):
    try:
        return resolve_remote_approval(approval_id=approval_id, approved=req.approved, resolved_by="desktop")
    except KeyError as exc:
        raise HTTPException(status_code=404, detail=str(exc))
    except ValueError as exc:
        raise HTTPException(status_code=400, detail=str(exc))


@router.post("/api/remote/db/encrypt-backup")
def encrypted_db_backup_endpoint(req: EncryptedBackupRequest):
    try:
        return export_encrypted_db_backup(req.passphrase)
    except ValueError as exc:
        raise HTTPException(status_code=400, detail=str(exc))
    except FileNotFoundError as exc:
        raise HTTPException(status_code=404, detail=str(exc))


@router.post("/api/remote/mobile/pair")
def mobile_pair_endpoint(req: MobilePairRequest, request: Request):
    client_ip = request.client.host if request.client else ""
    try:
        return exchange_pairing_code(
            pairing_code=req.pairing_code,
            device_name=req.device_name,
            client_ip=client_ip,
        )
    except RuntimeError as exc:
        raise HTTPException(status_code=429, detail=str(exc))
    except PermissionError as exc:
        raise HTTPException(status_code=403, detail=str(exc))


@router.get("/api/remote/mobile/status")
def mobile_status_endpoint():
    st = get_remote_status()
    m = ResourceManager.get_instance().sample_metrics()
    return {
        "metrics": {
            "cpu_percent": m.get("cpu_percent"),
            "ram_available_gb": m.get("ram_available_gb"),
            "ram_total_gb": m.get("ram_total_gb"),
            "status": m.get("status"),
        },
        "session_unlocked": st["session_unlocked"],
        "session_lock_warning": st["session_lock_warning"],
        "approvals": st["approvals"],
    }


@router.post("/api/remote/mobile/approvals/{approval_id}")
def mobile_resolve_approval_endpoint(approval_id: str, req: RemoteApprovalResolveRequest):
    try:
        return resolve_remote_approval(approval_id=approval_id, approved=req.approved, resolved_by="mobile_remote")
    except KeyError as exc:
        raise HTTPException(status_code=404, detail=str(exc))
    except ValueError as exc:
        raise HTTPException(status_code=400, detail=str(exc))
