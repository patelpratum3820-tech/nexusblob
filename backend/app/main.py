"""
Main FastAPI entrypoint for NEXUS.
"""
from fastapi import FastAPI
from fastapi.middleware.cors import CORSMiddleware
from contextlib import asynccontextmanager
from app.core.security import (
    ALLOWED_CORS_HEADERS,
    ALLOWED_CORS_METHODS,
    ALLOWED_CORS_ORIGINS,
    HostValidationMiddleware,
    SessionAuthMiddleware,
)
from app.db.database import init_db
from app.services.ai.factory import AIProviderFactory
from app.services.resource_mgr import ResourceManager
from app.services.voice import VoiceService
from app.api.system import router as system_router
from app.api.resources import router as resources_router
from app.api.discovery import router as discovery_router
from app.api.memory import router as memory_router
from app.api.projects import router as projects_router
from app.api.ai_provider import router as ai_router, shutdown_vision_task_manager
from app.api.conversations import router as conversations_router
from app.api.notes import router as notes_router
from app.api.workspace_files import router as workspace_router
from app.api.research import router as research_router
from app.api.actions import router as actions_router
from app.api.free_apis import router as free_apis_router
from app.api.voice import router as voice_router
from app.api.files import router as files_router
from app.api.skills import router as skills_router
from app.api.remote import router as remote_router
from app.api.email_notifier import router as email_router


@asynccontextmanager
async def lifespan(app: FastAPI):
    # Initialize SQLite database tables
    init_db()
    # Fail-closed startup recovery BEFORE exposing generation or lifecycle routes
    ai_factory = AIProviderFactory.get_instance()
    ai_factory.coordinator._recovery_completed = False
    await ai_factory.coordinator.recover_on_startup()
    # Start low-frequency resource protection monitor
    res_mgr = ResourceManager.get_instance()
    await res_mgr.start_background_monitoring()
    yield
    # Graceful shutdown: stop accepting vision ops, await cleanly without deleting unresolved DB markers
    await shutdown_vision_task_manager()
    VoiceService.get_instance().shutdown()
    await res_mgr.stop_background_monitoring()
    await ai_factory.embedded_provider.shutdown()


app = FastAPI(
    title="NEXUS Local-First AI OS Core",
    version="1.5.0",
    lifespan=lifespan
)

# Middleware stack (Starlette applies add_middleware in LIFO order):
# Outermost HostValidation -> Middle CORSMiddleware -> Innermost SessionAuthMiddleware
app.add_middleware(SessionAuthMiddleware)
app.add_middleware(
    CORSMiddleware,
    allow_origins=ALLOWED_CORS_ORIGINS,
    allow_credentials=False,
    allow_methods=ALLOWED_CORS_METHODS,
    allow_headers=ALLOWED_CORS_HEADERS,
)
app.add_middleware(HostValidationMiddleware)

app.include_router(system_router)
app.include_router(resources_router)
app.include_router(discovery_router)
app.include_router(memory_router)
app.include_router(projects_router)
app.include_router(ai_router)
app.include_router(conversations_router)
app.include_router(notes_router)
app.include_router(workspace_router)
app.include_router(research_router)
app.include_router(actions_router)
app.include_router(free_apis_router)
app.include_router(voice_router)
app.include_router(files_router)
app.include_router(skills_router)
app.include_router(remote_router)
app.include_router(email_router)


@app.get("/")
def root():
    return {
        "name": "NEXUS Core",
        "description": "Local-First Personal AI Operating System Backend",
        "status": "ready",
        "phase": 1
    }


if __name__ == "__main__":
    import uvicorn
    uvicorn.run("app.main:app", host="127.0.0.1", port=8765, reload=False, log_level="info")
