"""
Unified NexusBlob Orchestrator API route.

Protected by HostValidationMiddleware and SessionAuthMiddleware (X-NEXUS-Token).
"""
from fastapi import APIRouter, HTTPException
from pydantic import BaseModel, Field

from app.services.orchestrator import orchestrate_user_request

router = APIRouter(prefix="/api/orchestrator", tags=["orchestrator"])


class OrchestratorRequest(BaseModel):
    message: str = Field(..., min_length=1, max_length=2000)
    input_source: str = Field(default="user_typed", max_length=64)
    start_url: str | None = Field(default=None, max_length=2048)
    max_browser_steps: int = Field(default=6, ge=1, le=6)


@router.post("/run")
async def run_orchestrator(req: OrchestratorRequest):
    try:
        return await orchestrate_user_request(
            message=req.message,
            input_source=req.input_source,
            start_url=req.start_url,
            max_browser_steps=req.max_browser_steps,
        )
    except ValueError as exc:
        raise HTTPException(status_code=400, detail=str(exc)) from exc
    except Exception as exc:
        raise HTTPException(status_code=500, detail=str(exc)) from exc
