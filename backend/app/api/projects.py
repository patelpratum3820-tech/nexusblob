"""
Project management endpoints.
"""
from fastapi import APIRouter, HTTPException
from pydantic import BaseModel
from typing import Optional, List, Dict, Any
import uuid
import json
from app.db.database import get_db_cursor
from app.services.project_advisor import generate_project_advice
from app.services.timeline import record_timeline_event

router = APIRouter(prefix="/api/projects", tags=["Projects"])


class ProjectCreateRequest(BaseModel):
    name: str
    description: Optional[str] = ""
    initial_spec: Optional[Dict[str, Any]] = None


class ProjectAdviseRequest(BaseModel):
    idea: str
    answers: Optional[Dict[str, str]] = None
    follow_up_question: Optional[str] = None
    constraints: Optional[str] = None
    model_name: Optional[str] = None
    use_ai: bool = True


@router.post("/advise")
async def advise_project(req: ProjectAdviseRequest):
    """Help a developer brainstorm project options, answer questions, compare trade-offs, and decide which option is better."""
    try:
        return await generate_project_advice(
            idea=req.idea,
            answers=req.answers,
            follow_up_question=req.follow_up_question,
            constraints=req.constraints,
            model_name=req.model_name,
            use_ai=req.use_ai,
        )
    except ValueError as e:
        raise HTTPException(status_code=400, detail=str(e))
    except Exception as e:
        raise HTTPException(status_code=500, detail=f"Project advisor failed: {str(e)}")


@router.get("/list")
def list_projects():
    with get_db_cursor() as cursor:
        cursor.execute("SELECT * FROM projects ORDER BY updated_at DESC")
        rows = cursor.fetchall()
        projects = []
        for r in rows:
            p = dict(r)
            try:
                p["spec"] = json.loads(p.get("spec_json") or "{}")
            except Exception:
                p["spec"] = {}
            projects.append(p)
        return projects


@router.post("/create")
def create_project(req: ProjectCreateRequest):
    project_id = f"proj_{uuid.uuid4().hex[:8]}"
    spec_json = json.dumps(req.initial_spec or {})

    with get_db_cursor() as cursor:
        cursor.execute(
            """
            INSERT INTO projects (id, name, description, status, spec_json)
            VALUES (?, ?, ?, 'planning', ?)
            """,
            (project_id, req.name, req.description, spec_json)
        )

    record_timeline_event(
        event_type="project_create",
        action="project_create",
        target=req.name,
        result="created",
        undoable=False,
    )

    return {
        "id": project_id,
        "name": req.name,
        "description": req.description,
        "status": "planning",
        "spec": req.initial_spec or {}
    }


@router.get("/{project_id}")
def get_project(project_id: str):
    with get_db_cursor() as cursor:
        cursor.execute("SELECT * FROM projects WHERE id = ?", (project_id,))
        row = cursor.fetchone()
        if not row:
            raise HTTPException(status_code=404, detail="Project not found")
        p = dict(row)
        try:
            p["spec"] = json.loads(p.get("spec_json") or "{}")
        except Exception:
            p["spec"] = {}
        return p


@router.post("/{project_id}/approve")
def approve_project_spec(project_id: str):
    with get_db_cursor() as cursor:
        cursor.execute("SELECT * FROM projects WHERE id = ?", (project_id,))
        row = cursor.fetchone()
        if not row:
            raise HTTPException(status_code=404, detail="Project not found")

        cursor.execute(
            "UPDATE projects SET status = 'active', updated_at = CURRENT_TIMESTAMP WHERE id = ?",
            (project_id,)
        )
    return {"status": "approved", "project_id": project_id, "new_state": "active"}
