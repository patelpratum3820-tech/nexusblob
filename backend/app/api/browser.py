"""
Authenticated CDP Browser Automation API routes.

Protected by HostValidationMiddleware and SessionAuthMiddleware (X-NEXUS-Token).
"""
from fastapi import APIRouter, HTTPException
from pydantic import BaseModel, Field

from app.services.browser_agent import (
    DEFAULT_CDP_PORT,
    cdp_click,
    cdp_get_status,
    cdp_navigate,
    cdp_scroll,
    cdp_snapshot,
    cdp_type,
    ensure_browser_running,
    run_browser_goal,
    stop_owned_browser,
)

router = APIRouter(prefix="/api/browser", tags=["browser"])


class BrowserStartRequest(BaseModel):
    headless: bool = False
    port: int = Field(default=DEFAULT_CDP_PORT, ge=1024, le=65535)


class BrowserNavigateRequest(BaseModel):
    url: str = Field(..., min_length=8, max_length=2048)
    port: int = Field(default=DEFAULT_CDP_PORT, ge=1024, le=65535)


class BrowserClickRequest(BaseModel):
    index: int = Field(..., ge=0, le=200)
    port: int = Field(default=DEFAULT_CDP_PORT, ge=1024, le=65535)


class BrowserTypeRequest(BaseModel):
    index: int = Field(..., ge=0, le=200)
    text: str = Field(..., max_length=2000)
    press_enter: bool = False
    port: int = Field(default=DEFAULT_CDP_PORT, ge=1024, le=65535)


@router.get("/status")
async def browser_status(port: int = DEFAULT_CDP_PORT):
    return await cdp_get_status(port=port)


@router.post("/start")
async def browser_start(req: BrowserStartRequest):
    try:
        return await ensure_browser_running(port=req.port, headless=req.headless)
    except Exception as exc:
        raise HTTPException(status_code=500, detail=str(exc)) from exc


@router.post("/navigate")
async def browser_navigate(req: BrowserNavigateRequest):
    try:
        return await cdp_navigate(req.url, port=req.port)
    except ValueError as exc:
        raise HTTPException(status_code=400, detail=str(exc)) from exc
    except Exception as exc:
        raise HTTPException(status_code=500, detail=str(exc)) from exc


@router.get("/snapshot")
async def browser_snapshot(port: int = DEFAULT_CDP_PORT):
    try:
        return await cdp_snapshot(port=port)
    except Exception as exc:
        raise HTTPException(status_code=409, detail=str(exc)) from exc


@router.post("/click")
async def browser_click(req: BrowserClickRequest):
    try:
        return await cdp_click(req.index, port=req.port)
    except Exception as exc:
        raise HTTPException(status_code=409, detail=str(exc)) from exc


@router.post("/type")
async def browser_type(req: BrowserTypeRequest):
    try:
        return await cdp_type(req.index, req.text, press_enter=req.press_enter, port=req.port)
    except Exception as exc:
        raise HTTPException(status_code=409, detail=str(exc)) from exc


class BrowserScrollRequest(BaseModel):
    direction: str = Field(default="down", pattern="^(up|down)$")
    pixels: int = Field(default=500, ge=100, le=1500)
    port: int = Field(default=DEFAULT_CDP_PORT, ge=1024, le=65535)


class BrowserGoalRequest(BaseModel):
    goal: str = Field(..., min_length=2, max_length=500)
    start_url: str | None = Field(default=None, max_length=2048)
    max_steps: int = Field(default=6, ge=1, le=6)
    port: int = Field(default=DEFAULT_CDP_PORT, ge=1024, le=65535)


@router.post("/scroll")
async def browser_scroll(req: BrowserScrollRequest):
    try:
        return await cdp_scroll(req.direction, pixels=req.pixels, port=req.port)
    except Exception as exc:
        raise HTTPException(status_code=409, detail=str(exc)) from exc


@router.post("/run-goal")
async def browser_run_goal(req: BrowserGoalRequest):
    try:
        return await run_browser_goal(
            req.goal,
            start_url=req.start_url,
            max_steps=req.max_steps,
            port=req.port,
        )
    except ValueError as exc:
        raise HTTPException(status_code=400, detail=str(exc)) from exc
    except Exception as exc:
        raise HTTPException(status_code=500, detail=str(exc)) from exc


@router.post("/stop")
async def browser_stop():
    return stop_owned_browser()
