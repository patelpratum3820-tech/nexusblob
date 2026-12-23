"""
Authenticated Screen Observation & Offline Windows OCR API routes.

Protected by HostValidationMiddleware and SessionAuthMiddleware (X-NEXUS-Token).
"""
from fastapi import APIRouter
from pydantic import BaseModel, Field

from app.services.screen_observe import get_active_window_info, observe_screen

router = APIRouter(prefix="/api/observe", tags=["observe"])


class ScreenObserveRequest(BaseModel):
    query: str | None = Field(default=None, max_length=200)
    max_blocks: int = Field(default=80, ge=1, le=200)


@router.get("/window")
async def observe_window():
    return get_active_window_info()


@router.post("/screen")
async def observe_screen_endpoint(req: ScreenObserveRequest):
    return observe_screen(query=req.query, max_blocks=req.max_blocks)
