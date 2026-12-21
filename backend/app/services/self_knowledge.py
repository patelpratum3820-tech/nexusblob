"""
Deterministic-First Self-Knowledge Router for NEXUS.

Answers questions about NEXUS's live state (active AI engine/models, free RAM/CPU headroom,
resource safety limits, recent Level 2 action logs, and app version) strictly from real
backend state — never delegating live system facts to an LLM.

Security & Trust Invariants:
- Runs only on `input_source == "user_typed"`.
- Zero background polling; reads telemetry/catalog strictly on-demand when asked.
- Stage A: deterministic regex matching. Stage B: optional strict-JSON `qwen2.5:0.5b`
  intent classification validated via Pydantic schema, failing closed to normal chat.
"""
import json
import os
import platform
import re
import shutil
from pathlib import Path
from typing import Any, Dict, List, Literal, Optional
from pydantic import BaseModel

from app.core.config import BASE_DIR
from app.services.resource_mgr import ResourceManager
from app.services.timeline import list_timeline_events

_ABOUT_FILE_PATH = BASE_DIR.parent / "docs" / "ABOUT_NEXUS.md"

_ENGINE_OR_MODEL_RE = re.compile(
    r"\b(?:what|which|show|check|list|tell\s+me)\b.*\b(?:"
    r"ai\s+engine|active\s+model|current\s+model|running\s+model|loaded\s+model|"
    r"local\s+models?|installed\s+models?|available\s+models?|model\s+is\s+(?:active|running|selected|loaded)|"
    r"models?\s+are\s+(?:active|installed|running|available)"
    r")\b",
    re.IGNORECASE,
)

_RESOURCES_RE = re.compile(
    r"(?:\bhow\s+much\s+(?:free\s+|available\s+)?(?:ram|memory|disk\s+space|storage(?:\s+space)?)\b|"
    r"\b(?:free|available|remaining|left)\s+(?:ram|memory|disk\s+space|storage(?:\s+space)?)\b|"
    r"\b(?:ram|memory|cpu|disk|storage)\s+(?:headroom|usage|utilization|free|available|status)\b|"
    r"\b(?:check|show)\s+(?:my\s+)?(?:cpu|ram|memory|disk(?:\s+space)?|storage|gpu|os(?:\s+version)?|pc\s+specs|system\s+resources|headroom)\b|"
    r"\b(?:what|which|show|check|tell\s+me)\b.*\b(?:os\s+version|windows\s+version|operating\s+system|cpu\s+(?:model|name|cores)|processor|gpu|graphics\s+card|disk\s+space|pc\s+specs|hardware\s+specs)\b|"
    r"\bwhat\s+(?:os|cpu|gpu|processor)\s+(?:do\s+i\s+have|is\s+(?:on\s+)?(?:this|my)\s+(?:pc|laptop|machine))\b)",
    re.IGNORECASE,
)

_LIMITS_RE = re.compile(
    r"\b(?:what\s+are\s+(?:the\s+|my\s+)?|check\s+|show\s+)?(?:"
    r"resource\s+limits|safety\s+limits|cpu\s+limit|max\s+cpu|ram\s+floor|min(?:imum)?\s+ram"
    r")\b",
    re.IGNORECASE,
)

_RECENT_ACTIONS_RE = re.compile(
    r"\b(?:recent\s+actions|action\s+log|activity\s+timeline|what\s+did\s+(?:you|nexus(?:blob)?)\s+(?:just\s+)?(?:open|run|do)|show\s+(?:actions|timeline))\b",
    re.IGNORECASE,
)

_ABOUT_NEXUS_RE = re.compile(
    r"(?:^\s*what\s+is\s+nexus(?:blob)?\b|\bwhat\s+kind\s+of\s+(?:software|app|program|assistant)\s+is\s+nexus(?:blob)?\b|"
    r"\bwhat\s+does\s+nexus(?:blob)?\s+do\b|\btell\s+me\s+about\s+nexus(?:blob)?\b|"
    r"\bnexus(?:blob)?\s+version\b|\babout\s+nexus(?:blob)?\b|\bcapabilities\s+are\s+active\b)",
    re.IGNORECASE,
)

_STAGE_B_HINT_RE = re.compile(
    r"\b(?:nexusblob|nexus|local\s+model|ai\s+engine|this\s+app|my\s+ram|my\s+cpu|headroom|running\s+now)\b",
    re.IGNORECASE,
)


class SelfKnowledgeProposal(BaseModel):
    intent: Literal["active_engine", "system_resources", "limits", "recent_actions", "about_nexus", "chat"]


def _classify_stage_a(message: str) -> Optional[str]:
    text = " ".join((message or "").strip().split())
    if not text:
        return None
    if _RECENT_ACTIONS_RE.search(text):
        return "recent_actions"
    if _LIMITS_RE.search(text):
        return "limits"
    if _ENGINE_OR_MODEL_RE.search(text):
        return "active_engine"
    if _RESOURCES_RE.search(text):
        return "system_resources"
    if _ABOUT_NEXUS_RE.search(text):
        return "about_nexus"
    return None


def _looks_like_ambiguous_self_question(message: str) -> bool:
    text = " ".join((message or "").strip().split())
    if not text or len(text.split()) > 14:
        return False
    return bool(_STAGE_B_HINT_RE.search(text))


def _validate_stage_b_intent(raw_text: str) -> Optional[str]:
    text = (raw_text or "").strip()
    start = text.find("{")
    end = text.rfind("}")
    if start == -1 or end <= start:
        return None
    try:
        parsed = json.loads(text[start : end + 1])
        model = SelfKnowledgeProposal(**parsed)
    except Exception:
        return None
    if model.intent == "chat":
        return None
    return model.intent


async def _propose_stage_b_intent(message: str, factory: Any, provider: Any) -> Optional[str]:
    if factory.coordinator.is_locked:
        return None
    active = await factory.get_active_provider()
    if getattr(active, "provider_id", "mock") == "mock":
        return None

    router_model = "gemma3:1b"
    try:
        cat = await provider.get_catalog_status()
        if any(m.get("name") == "qwen2.5:0.5b" and m.get("is_installed") for m in cat.get("models", [])):
            router_model = "qwen2.5:0.5b"
    except Exception:
        pass

    prompt = (
        "Classify the user message strictly as JSON with NO extra text.\n"
        'Schema: {"intent":"active_engine|system_resources|limits|recent_actions|about_nexus|chat"}\n'
        'Choose "chat" unless the user is asking about NEXUS\'s live status, active AI models, '
        "free RAM/CPU, resource limits, recent action logs, or NEXUS version.\n"
        f"Message: {message}"
    )
    try:
        res = await provider.generate_response(
            messages=[{"role": "user", "content": prompt}],
            model_name=router_model,
            temperature=0.0,
            max_tokens=32,
        )
    except Exception:
        return None
    return _validate_stage_b_intent(res.get("reply", ""))


def _read_cpu_brand() -> str:
    if os.name == "nt":
        try:
            import winreg

            with winreg.OpenKey(
                winreg.HKEY_LOCAL_MACHINE,
                r"HARDWARE\DESCRIPTION\System\CentralProcessor\0",
            ) as key:
                name, _ = winreg.QueryValueEx(key, "ProcessorNameString")
                if name and str(name).strip():
                    return " ".join(str(name).strip().split())
        except Exception:
            pass
    proc = (platform.processor() or "").strip()
    return proc or f"{platform.machine()} CPU"


def _collect_ephemeral_host_specs(provider: Any = None) -> Dict[str, Any]:
    """Read live OS, CPU, Disk, and GPU info on-demand (never persisted to memory)."""
    os_ver = f"{platform.system()} {platform.release()} (Build {platform.version()})"
    cpu_name = _read_cpu_brand()
    cpu_threads = os.cpu_count() or 1

    disk_root = Path(BASE_DIR.anchor or str(BASE_DIR))
    disk_free_gb: Optional[float] = None
    disk_total_gb: Optional[float] = None
    try:
        usage = shutil.disk_usage(str(disk_root))
        disk_free_gb = round(usage.free / (1024 ** 3), 1)
        disk_total_gb = round(usage.total / (1024 ** 3), 1)
    except Exception:
        pass

    return {
        "os_version": os_ver,
        "cpu_name": cpu_name,
        "cpu_threads": cpu_threads,
        "disk_drive": str(disk_root),
        "disk_free_gb": disk_free_gb,
        "disk_total_gb": disk_total_gb,
    }


def _read_about_nexus_text() -> str:
    try:
        if _ABOUT_FILE_PATH.is_file():
            raw = _ABOUT_FILE_PATH.read_text(encoding="utf-8").strip()
            lines = [ln.lstrip("# ").strip() for ln in raw.splitlines() if ln.strip()]
            if lines:
                return "\n".join(lines)
    except Exception:
        pass
    return (
        "NEXUS is a local-first personal AI desktop workspace for Windows laptops "
        "(127.0.0.1 loopback only, allowlisted OS actions, permissioned web research, and hardware guardrails)."
    )


async def _format_intent_answer(
    intent: str,
    factory: Any,
    provider: Any,
    resource_mgr: ResourceManager,
) -> Dict[str, Any]:
    if intent == "active_engine":
        status = await factory.get_status()
        catalog = await provider.get_catalog_status()
        models = catalog.get("models", [])
        installed = [
            f"{m.get('name')} ({m.get('provider', 'local')})"
            for m in models
            if isinstance(m, dict) and m.get("is_installed") and m.get("is_chat_allowed")
        ]
        loaded = catalog.get("nexus_managed_model") or status.get("active_generation_model") or "on-demand (idle)"
        selected = catalog.get("selected_model") or "gemma3:1b"
        engine_name = status.get("active_display_name") or status.get("active_provider_id", "local")
        lines = [
            f"Active Engine: {engine_name} (mode: {status.get('mode', 'auto')})",
            f"Selected Model: {selected} · Loaded in RAM: {loaded}",
            f"Runtimes: Ollama={'online' if status.get('ollama_available') else 'offline'}, Embedded GGUF={'ready' if status.get('embedded_available') else 'offline'}",
            f"Installed Chat Models ({len(installed)}): {', '.join(installed[:8]) if installed else 'None detected'}",
        ]
        return {
            "reply": "\n".join(lines),
            "data": {"status": status, "selected_model": selected, "loaded_model": loaded, "installed_count": len(installed)},
        }

    if intent == "system_resources":
        m = resource_mgr.sample_metrics()
        specs = _collect_ephemeral_host_specs(provider)
        gpu_name = "Integrated / Standard GPU"
        try:
            hw = await provider.detect_hardware()
            if isinstance(hw, dict) and hw.get("gpu_name"):
                gpu_name = str(hw["gpu_name"])
        except Exception:
            pass
        specs["gpu_name"] = gpu_name

        if not m.get("telemetry_available"):
            return {
                "reply": (
                    f"OS: {specs['os_version']}\n"
                    f"CPU: {specs['cpu_name']} ({specs['cpu_threads']} threads)\n"
                    f"GPU: {gpu_name}\n"
                    "System RAM/CPU load telemetry is currently unavailable from Windows kernel metrics."
                ),
                "data": {**m, **specs},
            }

        disk_line = (
            f"{specs['disk_free_gb']} GB free of {specs['disk_total_gb']} GB ({specs['disk_drive']})"
            if specs["disk_free_gb"] is not None
            else "Unavailable"
        )
        reply = (
            f"OS: {specs['os_version']}\n"
            f"CPU: {specs['cpu_name']} ({specs['cpu_threads']} threads) · Live Load: {m.get('cpu_percent')}%\n"
            f"RAM: {m.get('ram_available_gb')} GB free out of {m.get('ram_total_gb')} GB total ({m.get('ram_used_gb')} GB used)\n"
            f"Disk: {disk_line}\n"
            f"GPU: {gpu_name}\n"
            f"Status: {m.get('status')} · Tier: {m.get('hardware_tier_label', m.get('hardware_tier', 'balanced'))}"
        )
        return {"reply": reply, "data": {**m, **specs}}

    if intent == "limits":
        reply = (
            f"Safety Limits: Max CPU {resource_mgr.effective_max_cpu}% · "
            f"Min Free RAM Reserve {resource_mgr.effective_min_ram} GB · "
            f"Max Concurrent Tasks: {resource_mgr.max_concurrent_tasks}"
        )
        return {
            "reply": reply,
            "data": {
                "max_cpu_percent": resource_mgr.effective_max_cpu,
                "min_ram_gb": resource_mgr.effective_min_ram,
                "max_concurrent_tasks": resource_mgr.max_concurrent_tasks,
            },
        }

    if intent == "recent_actions":
        events = list_timeline_events(limit=5)
        if not events:
            return {"reply": "No NEXUS actions have been recorded yet.", "data": {"logs": []}}
        formatted = [
            f"- [{row['action']}] {row['target']} -> {row['result']} ({row['undo_label']}, {row['created_at']})"
            for row in events
        ]
        return {"reply": "Recent Activity:\n" + "\n".join(formatted), "data": {"logs": events}}

    # about_nexus
    status = await factory.get_status()
    m = resource_mgr.sample_metrics()
    about_txt = _read_about_nexus_text()
    reply = (
        f"NexusBlob v1.5.0\n"
        f"{about_txt}\n"
        f"Active Engine: {status.get('active_display_name')} · "
        f"Headroom: {m.get('ram_available_gb', '?')} GB RAM free, CPU {m.get('cpu_percent', '?')}%."
    )
    return {"reply": reply, "data": {"version": "1.5.0", "status": status, "about": about_txt}}


async def route_self_knowledge(
    message: str,
    input_source: str,
    factory: Any,
    provider: Any,
    resource_mgr: Optional[ResourceManager] = None,
) -> Dict[str, Any]:
    """
    Evaluate a user-typed question before chat streaming.
    Returns handled=True with verified system facts when asking about NEXUS itself.
    """
    if input_source != "user_typed":
        return {"handled": False, "intent": "chat", "reason": "non_user_typed_input"}

    raw = " ".join((message or "").strip().split())
    if not raw:
        return {"handled": False, "intent": "chat"}

    intent = _classify_stage_a(raw)
    stage = "stage_a"
    if not intent and _looks_like_ambiguous_self_question(raw):
        intent = await _propose_stage_b_intent(raw, factory, provider)
        stage = "stage_b"

    if not intent:
        return {"handled": False, "intent": "chat"}

    rm = resource_mgr or ResourceManager.get_instance()
    formatted = await _format_intent_answer(intent, factory, provider, rm)
    return {
        "handled": True,
        "intent": intent,
        "stage": stage,
        "reply": formatted["reply"],
        "data": formatted["data"],
    }
