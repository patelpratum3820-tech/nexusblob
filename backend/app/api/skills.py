"""
Declarative Skills Management API endpoints (/api/skills/*).
Protected by HostValidationMiddleware and SessionAuthMiddleware (X-NEXUS-Token required).
"""
from typing import Any, Dict
from fastapi import APIRouter, HTTPException
from pydantic import BaseModel

from app.services.skills import (
    install_skill,
    list_skills,
    run_skill_action,
    toggle_skill,
    uninstall_skill,
)

router = APIRouter(prefix="/api/skills", tags=["DeclarativeSkills"])


class InstallSkillRequest(BaseModel):
    manifest: Dict[str, Any]
    approved: bool = False
    input_source: str = "unknown"


class ToggleSkillRequest(BaseModel):
    enabled: bool


class RunSkillActionRequest(BaseModel):
    action_id: str
    approved: bool = False
    input_source: str = "unknown"


@router.get("")
@router.get("/")
def get_skills():
    """List installed declarative skills, versioned schema metadata, and sandbox notice."""
    return list_skills()


@router.post("/install")
def install_skill_endpoint(req: InstallSkillRequest):
    try:
        return install_skill(manifest=req.manifest, approved=req.approved, input_source=req.input_source)
    except PermissionError as exc:
        raise HTTPException(status_code=403, detail=str(exc))
    except ValueError as exc:
        raise HTTPException(status_code=400, detail=str(exc))


@router.post("/{skill_id}/toggle")
def toggle_skill_endpoint(skill_id: str, req: ToggleSkillRequest):
    try:
        return toggle_skill(skill_id=skill_id, enabled=req.enabled)
    except KeyError as exc:
        raise HTTPException(status_code=404, detail=str(exc))


@router.post("/{skill_id}/run")
def run_skill_endpoint(skill_id: str, req: RunSkillActionRequest):
    try:
        return run_skill_action(
            skill_id=skill_id,
            action_id=req.action_id,
            approved=req.approved,
            input_source=req.input_source,
        )
    except PermissionError as exc:
        raise HTTPException(status_code=403, detail=str(exc))
    except KeyError as exc:
        raise HTTPException(status_code=404, detail=str(exc))
    except ValueError as exc:
        raise HTTPException(status_code=400, detail=str(exc))


@router.delete("/{skill_id}")
def uninstall_skill_endpoint(skill_id: str):
    if not uninstall_skill(skill_id):
        raise HTTPException(status_code=404, detail="Skill not found.")
    return {"uninstalled": True, "id": skill_id}
