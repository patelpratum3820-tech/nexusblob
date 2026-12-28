"""
Enabled Folders, Local File Search, and Opt-In FTS5 Content Index endpoints (/api/files/*).
Protected by HostValidationMiddleware and SessionAuthMiddleware (X-NEXUS-Token required).
"""
import base64
from typing import Optional
from fastapi import APIRouter, HTTPException, Request
from pydantic import BaseModel

from app.services.document_extractor import MAX_EXTRACTED_CHARS, MAX_UPLOAD_BYTES, extract_document_text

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


class ExtractTextJsonRequest(BaseModel):
    filename: str
    data_base64: str
    max_chars: Optional[int] = MAX_EXTRACTED_CHARS


@router.post("/extract-text")
async def extract_text_endpoint(request: Request):
    """
    Extract plain text from uploaded .pdf, .docx, or text files strictly in memory.
    Zero SQLite persistence, zero disk leftovers, protected by X-NEXUS-Token.
    Supports either multipart/form-data (`file`) or JSON (`{ filename, data_base64 }`).
    """
    content_type = (request.headers.get("content-type") or "").lower()
    filename = "document"
    raw_bytes = b""
    max_chars = MAX_EXTRACTED_CHARS

    if "multipart/form-data" in content_type:
        form = await request.form()
        upload = form.get("file")
        if upload is None or not hasattr(upload, "read"):
            raise HTTPException(status_code=400, detail="Missing 'file' upload field.")
        filename = getattr(upload, "filename", None) or "document"
        raw_bytes = await upload.read(MAX_UPLOAD_BYTES + 1)
    else:
        try:
            body = await request.json()
            req = ExtractTextJsonRequest(**body)
        except Exception:
            raise HTTPException(status_code=400, detail="Invalid JSON payload; expected { filename, data_base64 }.")
        filename = req.filename
        if req.max_chars and req.max_chars > 0:
            max_chars = min(int(req.max_chars), MAX_EXTRACTED_CHARS)
        b64 = (req.data_base64 or "").strip()
        if "," in b64 and b64.lower().startswith("data:"):
            b64 = b64.split(",", 1)[1]
        try:
            raw_bytes = base64.b64decode(b64, validate=False)
        except Exception:
            raise HTTPException(status_code=400, detail="Invalid base64 document payload.")

    if not raw_bytes:
        raise HTTPException(status_code=400, detail="Uploaded file is empty.")
    if len(raw_bytes) > MAX_UPLOAD_BYTES:
        raise HTTPException(status_code=413, detail="File exceeds the 12 MB safe in-memory limit.")

    result = extract_document_text(filename=filename, raw_bytes=raw_bytes, max_chars=max_chars)
    return result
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
