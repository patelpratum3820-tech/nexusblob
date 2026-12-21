"""
Conversation History, Revision Branching, Message Management & SQLite FTS5 Search endpoints for NEXUS.
"""
from fastapi import APIRouter, HTTPException, Query
from pydantic import BaseModel
from typing import Any, Dict, Optional
from app.services.conversations import ConversationService

router = APIRouter(prefix="/api/conversations", tags=["Conversations"])


class CreateConversationRequest(BaseModel):
    title: str = "New Chat"
    project_id: Optional[str] = None
    model_name: Optional[str] = None


class AppendMessageRequest(BaseModel):
    role: str
    content: str
    model_name: Optional[str] = None
    provider: Optional[str] = None
    tokens_per_second: Optional[float] = None
    eval_count: Optional[int] = None
    branch_id: Optional[str] = None
    parent_message_id: Optional[int] = None
    status: str = "completed"
    context_meta: Optional[Dict[str, Any]] = None


class EditMessageRequest(BaseModel):
    content: str


class UpdateConversationRequest(BaseModel):
    title: Optional[str] = None
    archived: Optional[bool] = None


@router.get("/search")
def search_conversations(
    q: str = Query(..., min_length=1),
    limit: int = Query(25, ge=1, le=100),
):
    """Instant SQLite FTS5 search across saved conversations and active message content."""
    return ConversationService.search_conversations(q, limit=limit)


@router.get("")
@router.get("/")
def list_conversations(
    limit: int = Query(50, ge=1, le=200),
    include_archived: bool = False,
    project_id: Optional[str] = None,
):
    return ConversationService.list_conversations(
        limit=limit,
        include_archived=include_archived,
        project_id=project_id,
    )


@router.post("")
@router.post("/")
def create_conversation(req: CreateConversationRequest):
    return ConversationService.create_conversation(
        title=req.title,
        project_id=req.project_id,
        model_name=req.model_name,
    )


@router.get("/{conversation_id}")
def get_conversation(conversation_id: str, branch_id: Optional[str] = None):
    conv = ConversationService.get_conversation(conversation_id, branch_id=branch_id)
    if not conv:
        raise HTTPException(status_code=404, detail="Conversation not found")
    return conv


@router.post("/{conversation_id}/messages")
def append_message(conversation_id: str, req: AppendMessageRequest):
    try:
        msg = ConversationService.append_message(
            conversation_id=conversation_id,
            role=req.role,
            content=req.content,
            model_name=req.model_name,
            provider=req.provider,
            tokens_per_second=req.tokens_per_second,
            eval_count=req.eval_count,
            branch_id=req.branch_id,
            parent_message_id=req.parent_message_id,
            status=req.status,
            context_meta=req.context_meta,
        )
    except ValueError as exc:
        raise HTTPException(status_code=400, detail=str(exc))

    if not msg:
        raise HTTPException(status_code=404, detail="Conversation not found")
    return msg


@router.post("/{conversation_id}/messages/{message_id}/edit")
def edit_message(conversation_id: str, message_id: int, req: EditMessageRequest):
    try:
        res = ConversationService.edit_user_message(conversation_id, message_id, req.content)
    except ValueError as exc:
        raise HTTPException(status_code=400, detail=str(exc))
    if not res:
        raise HTTPException(status_code=404, detail="Conversation or message not found")
    return res


@router.post("/{conversation_id}/messages/{message_id}/regenerate")
def regenerate_message(conversation_id: str, message_id: int):
    res = ConversationService.prepare_regenerate(conversation_id, message_id)
    if not res:
        raise HTTPException(status_code=404, detail="Conversation or message not found")
    return res


@router.delete("/{conversation_id}/messages/{message_id}")
def delete_message(conversation_id: str, message_id: int):
    res = ConversationService.delete_message(conversation_id, message_id)
    if not res:
        raise HTTPException(status_code=404, detail="Conversation or message not found")
    return {"status": "deleted", "message_id": message_id, "conversation": res}


@router.post("/{conversation_id}/branches/{branch_id}/select")
def select_branch(conversation_id: str, branch_id: str):
    conv = ConversationService.switch_branch(conversation_id, branch_id)
    if not conv:
        raise HTTPException(status_code=404, detail="Conversation or branch not found")
    return conv


@router.patch("/{conversation_id}")
def update_conversation(conversation_id: str, req: UpdateConversationRequest):
    updated = ConversationService.update_conversation(
        conversation_id=conversation_id,
        title=req.title,
        archived=req.archived,
    )
    if not updated:
        raise HTTPException(status_code=404, detail="Conversation not found")
    return updated


@router.delete("/{conversation_id}")
def delete_conversation(conversation_id: str):
    if not ConversationService.delete_conversation(conversation_id):
        raise HTTPException(status_code=404, detail="Conversation not found")
    return {"status": "deleted", "id": conversation_id}
