"""
Memory management endpoints (Phase 1 Hybrid Search + Non-Silent Suggestions).
"""
from typing import Optional
from fastapi import APIRouter, HTTPException
from pydantic import BaseModel

from app.core.scrubber import SecretDetectedError
from app.services.embeddings import generate_local_embedding, index_text_safely
from app.services.memory import MemoryService
from app.services.timeline import record_timeline_event

router = APIRouter(prefix="/api/memory", tags=["Memory"])
service = MemoryService()


class MemoryCreateRequest(BaseModel):
    category: str
    key: str
    content: str
    project_id: Optional[str] = None
    source: str = "user"
    confidence: float = 1.0


class MemoryUpdateRequest(BaseModel):
    content: str
    confidence: float = 1.0


class MemorySearchRequest(BaseModel):
    query: str = ""
    category: Optional[str] = None
    project_id: Optional[str] = None
    use_semantic: bool = True
    limit: int = 20


class MemorySuggestRequest(BaseModel):
    text: str


@router.get("/list")
def list_memories(
    category: Optional[str] = None,
    project_id: Optional[str] = None,
    query: Optional[str] = None,
):
    return service.list_memories(category=category, project_id=project_id, query=query)


@router.post("/search")
async def search_memories_hybrid(req: MemorySearchRequest):
    query_vec = None
    if req.use_semantic and req.query.strip():
        try:
            query_vec = await generate_local_embedding(req.query)
        except SecretDetectedError as exc:
            raise HTTPException(status_code=400, detail=str(exc))
    return service.hybrid_search(
        query=req.query,
        category=req.category,
        project_id=req.project_id,
        query_vector=query_vec,
        limit=max(1, min(req.limit, 50)),
    )


@router.post("/add")
async def add_memory(req: MemoryCreateRequest):
    try:
        res = service.add_memory(
            category=req.category,
            key=req.key,
            content=req.content,
            project_id=req.project_id,
            source=req.source,
            confidence=req.confidence,
        )
    except ValueError as e:
        raise HTTPException(status_code=400, detail=str(e))

    # Best-effort semantic indexing AFTER assert_no_secrets succeeded inside add_memory
    try:
        idx_res = await index_text_safely(
            source_type="memory",
            source_id=res["id"],
            text=f"{req.key}: {req.content}",
            title=req.key,
            project_id=req.project_id,
        )
        res["indexed_semantic"] = bool(idx_res.get("indexed"))
    except Exception:
        res["indexed_semantic"] = False
    record_timeline_event(
        event_type="memory_add",
        action="save_memory",
        target=req.key,
        result=f"Saved in {req.category}",
        undoable=True,
        undo_kind="memory_create",
        undo_ref=res["id"],
    )
    return res


@router.post("/index-active")
async def index_active_memories():
    rows = service.list_memories()
    indexed = 0
    skipped = 0
    for row in rows[:100]:
        try:
            res = await index_text_safely(
                source_type="memory",
                source_id=row["id"],
                text=f"{row['key']}: {row['content']}",
                title=row["key"],
                project_id=row.get("project_id"),
            )
            if res.get("indexed"):
                indexed += 1
            else:
                skipped += 1
        except SecretDetectedError:
            skipped += 1
    return {"total": len(rows), "indexed": indexed, "skipped": skipped}


@router.post("/suggest-extract")
def suggest_memory_candidates(req: MemorySuggestRequest):
    return {"candidates": service.suggest_memory_candidates(req.text)}


@router.put("/{memory_id}")
async def update_memory(memory_id: str, req: MemoryUpdateRequest):
    try:
        success = service.update_memory(memory_id, req.content, req.confidence)
    except ValueError as e:
        raise HTTPException(status_code=400, detail=str(e))
    if not success:
        raise HTTPException(status_code=404, detail="Memory not found or inactive")
    return {"status": "updated", "id": memory_id}


@router.delete("/{memory_id}")
def delete_memory(memory_id: str):
    success = service.delete_memory(memory_id)
    if not success:
        raise HTTPException(status_code=404, detail="Memory not found")
    return {"status": "deleted", "id": memory_id}
