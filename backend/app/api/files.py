"""
Enabled Folders, Local File Search, and Opt-In FTS5 Content Index endpoints (/api/files/*).
Protected by HostValidationMiddleware and SessionAuthMiddleware (X-NEXUS-Token required).
"""
from typing import Optional
from fastapi import APIRouter, HTTPException
from pydantic import BaseModel

from app.services.desktop_agent.finder import (
    add_custom_folder,
    index_enabled_folder,
    list_enabled_folders,
    remove_custom_folder,
    search_enabled_files,
    set_folder_content_index,
    toggle_preset_folder,
)

router = APIRouter(prefix="/api/files", tags=["FileFinder"])


class ToggleFolderRequest(BaseModel):
    folder_key: str
    enabled: bool
    content_index_enabled: Optional[bool] = None


class AddCustomFolderRequest(BaseModel):
    folder_path: str
    display_name: Optional[str] = None
    content_index_enabled: bool = False


class ContentIndexToggleRequest(BaseModel):
    content_index_enabled: bool


class FileSearchRequest(BaseModel):
    query: str = ""
    file_type: str = ""
    folder_id: Optional[str] = None
    min_size_kb: Optional[float] = None
    max_size_kb: Optional[float] = None
    modified_after: Optional[str] = None
    modified_before: Optional[str] = None
    use_content_index: bool = False
    limit: int = 100


@router.get("/folders")
def get_folders():
    return list_enabled_folders(include_disabled=True)


@router.post("/folders/toggle")
def toggle_folder(req: ToggleFolderRequest):
    try:
        return toggle_preset_folder(
            folder_key=req.folder_key,
            enabled=req.enabled,
            content_index_enabled=req.content_index_enabled,
        )
    except KeyError as exc:
        raise HTTPException(status_code=404, detail=str(exc))
    except ValueError as exc:
        raise HTTPException(status_code=400, detail=str(exc))


@router.post("/folders/add")
def register_custom_folder(req: AddCustomFolderRequest):
    try:
        return add_custom_folder(
            folder_path=req.folder_path,
            display_name=req.display_name,
            content_index_enabled=req.content_index_enabled,
        )
    except ValueError as exc:
        raise HTTPException(status_code=400, detail=str(exc))


@router.post("/folders/{folder_id}/content-index")
def update_content_index_flag(folder_id: str, req: ContentIndexToggleRequest):
    try:
        return set_folder_content_index(folder_id=folder_id, content_index_enabled=req.content_index_enabled)
    except KeyError as exc:
        raise HTTPException(status_code=404, detail=str(exc))


@router.delete("/folders/{folder_id}")
def delete_folder(folder_id: str):
    if not remove_custom_folder(folder_id):
        raise HTTPException(status_code=404, detail="Folder not found.")
    return {"status": "removed", "id": folder_id}


@router.post("/index/{folder_id}")
def trigger_folder_index(folder_id: str):
    try:
        return index_enabled_folder(folder_id=folder_id)
    except KeyError as exc:
        raise HTTPException(status_code=404, detail=str(exc))
    except ValueError as exc:
        raise HTTPException(status_code=400, detail=str(exc))


@router.post("/search")
def search_files(req: FileSearchRequest):
    try:
        return search_enabled_files(
            query=req.query,
            file_type=req.file_type,
            folder_id=req.folder_id,
            min_size_kb=req.min_size_kb,
            max_size_kb=req.max_size_kb,
            modified_after=req.modified_after,
            modified_before=req.modified_before,
            use_content_index=req.use_content_index,
            limit=req.limit,
        )
    except ValueError as exc:
        raise HTTPException(status_code=400, detail=str(exc))
