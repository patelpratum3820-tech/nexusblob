"""
Permission-Gated Legal & Technical Research endpoints.
"""
from fastapi import APIRouter, HTTPException
from pydantic import BaseModel
from app.services.research import PermissionedResearchService
from app.services.timeline import record_timeline_event

router = APIRouter(prefix="/api/research", tags=["PermissionedResearch"])


class StageResearchRequest(BaseModel):
    topic: str
    target_url: str
    mode: str = "legal_research"


class ApproveResearchRequest(BaseModel):
    approved: bool = False
    use_ai_summary: bool = True


@router.get("")
@router.get("/")
def list_research_requests():
    return PermissionedResearchService.list_requests()


@router.post("/request")
def stage_research_request(req: StageResearchRequest):
    """Stage a permission request without making any outbound network call."""
    try:
        return PermissionedResearchService.stage_request(
            topic=req.topic,
            target_url=req.target_url,
            mode=req.mode,
            resolve_dns=False,
        )
    except ValueError as exc:
        raise HTTPException(status_code=400, detail=str(exc))


@router.post("/{request_id}/approve")
async def approve_research_request(request_id: str, req: ApproveResearchRequest):
    try:
        result = await PermissionedResearchService.approve_and_execute(
            request_id=request_id,
            approved=req.approved,
            use_ai_summary=req.use_ai_summary,
        )
    except PermissionError as exc:
        raise HTTPException(status_code=403, detail=str(exc))
    except ValueError as exc:
        raise HTTPException(status_code=400, detail=str(exc))

    if not result:
        raise HTTPException(status_code=404, detail="Research request not found")
    record_timeline_event(
        event_type="research_fetch",
        action="research_fetch",
        target=result.get("target_domain") or result.get("target_url", request_id),
        result=result.get("permission_status", "completed"),
        undoable=False,
    )
    return result


@router.post("/{request_id}/deny")
def deny_research_request(request_id: str):
    result = PermissionedResearchService.deny_request(request_id)
    if not result:
        raise HTTPException(status_code=404, detail="Research request not found")
    record_timeline_event(
        event_type="research_fetch",
        action="research_fetch",
        target=result.get("target_domain") or result.get("target_url", request_id),
        result=result.get("permission_status", "completed"),
        undoable=False,
    )
    return result


@router.delete("/{request_id}")
def delete_research_request(request_id: str):
    if not PermissionedResearchService.delete_request(request_id):
        raise HTTPException(status_code=404, detail="Research request not found")
    return {"status": "deleted", "id": request_id}
