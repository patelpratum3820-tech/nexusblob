"""
Phase 2 Hybrid Deterministic-First Model Router & Transparent AI Decision Metadata.

Never replaces the deterministic Level 2 Action Router; only selects which chat-allowed
local model should handle an AI request while strictly respecting hardware admission
boundaries (`ResourceManager`) and user manual model overrides.
"""
import re
from typing import Any, Dict, List, Optional

from app.services.ai.benchmarks import (
    compute_auto_task_assignments,
    load_saved_benchmarks,
    load_task_assignments,
)
from app.services.ai.registry import DEFAULT_CHAT_MODEL, MODEL_REGISTRY, build_custom_model_spec
from app.services.resource_mgr import ResourceManager

_CODE_SIGNAL_RE = re.compile(
    r"(```|\bdef\s+\w+|\bclass\s+\w+|\bfunction\s+\w+|\bimport\s+\w+|\btraceback\b|\bstack\s*trace\b|"
    r"\brefactor\b|\bdebug\b|\btypescript\b|\bfastapi\b|\bsqlite\b|\belectron\b|\breact\b|"
    r"\.(?:py|ts|tsx|js|jsx|json|sql|css)\b)",
    re.IGNORECASE,
)

_REASONING_SIGNAL_RE = re.compile(
    r"(\barchitect\w*|\btrade[- ]?off\w*|\bcompare\b|\bdeep\s+analysis\b|\bdesign\s+review\b|"
    r"\bstep\s+by\s+step\b|\bsecurity\s+audit\b)",
    re.IGNORECASE,
)


def recommend_model_route(
    prompt: str,
    catalog_models: List[Dict[str, Any]],
    current_model: str = DEFAULT_CHAT_MODEL,
    auto_routing: bool = True,
    active_tab: str = "chat",
    has_code_context: bool = False,
    resource_mgr: Optional[ResourceManager] = None,
) -> Dict[str, Any]:
    """
    Deterministically select the optimal admitted local model and produce transparent
    provenance explaining why it was chosen and what telemetry/permission checks ran.
    """
    rm = resource_mgr or ResourceManager.get_instance()
    catalog_map = {m["name"]: m for m in catalog_models if isinstance(m, dict) and m.get("name")}
    installed_set = {name for name, m in catalog_map.items() if m.get("is_installed")}
    is_mock_catalog = any(m.get("is_mock") for m in catalog_models)

    def _spec_for(tag: str):
        if tag in MODEL_REGISTRY:
            return MODEL_REGISTRY[tag]
        entry = catalog_map.get(tag)
        if entry:
            return build_custom_model_spec(
                tag,
                size_gb=entry.get("size_gb"),
                show_capabilities=entry.get("show_capabilities"),
            )
        return None

    def _is_usable(tag: str) -> bool:
        spec = _spec_for(tag)
        if not spec or not spec.is_chat_allowed:
            return False
        if not is_mock_catalog and catalog_map and tag not in installed_set:
            return False
        return True

    def _admit_for(tag: str) -> tuple[bool, Optional[str]]:
        spec = _spec_for(tag)
        floor = spec.min_ram_gb if spec else 2.0
        return rm.check_inference_admission(min_ram_override_gb=floor)

    text = (prompt or "").strip()
    is_code = bool(has_code_context or active_tab == "projects" or _CODE_SIGNAL_RE.search(text))
    is_reasoning = bool(_REASONING_SIGNAL_RE.search(text)) and len(text.split()) >= 6

    metrics = rm.sample_metrics() if hasattr(rm, "sample_metrics") else {}
    tier_info = ResourceManager.detect_hardware_tier(
        metrics.get("ram_total_gb") if isinstance(metrics, dict) else None,
        metrics.get("ram_available_gb") if isinstance(metrics, dict) else None,
    )
    allows_heavy_auto = bool(tier_info.get("allows_heavy_auto"))

    chosen_spec = _spec_for(current_model)
    chosen = chosen_spec.tag if chosen_spec and chosen_spec.is_chat_allowed else DEFAULT_CHAT_MODEL
    chosen_disp = (_spec_for(chosen) or MODEL_REGISTRY[DEFAULT_CHAT_MODEL]).display_name
    route_category = "manual"
    reason = f"Manual model selection ({chosen_disp})."
    is_task_override = False

    if auto_routing:
        try:
            task_cfg = load_task_assignments()
            saved_bmarks = load_saved_benchmarks()
        except Exception:
            task_cfg = {"mode": "auto", "assignments": {}}
            saved_bmarks = {}

        is_manual_tasks = task_cfg.get("mode") == "manual"
        if is_code:
            task_slot = "coding"
        elif is_reasoning:
            task_slot = "reasoning"
        elif active_tab == "companion" or (not is_manual_tasks and len(text) <= 45):
            task_slot = "quick_chat"
        else:
            task_slot = "general_chat"

        manual_override = (
            task_cfg.get("assignments", {}).get(task_slot)
            if is_manual_tasks
            else None
        )
        if manual_override and _is_usable(manual_override):
            chosen = manual_override
            m_spec = _spec_for(chosen)
            route_category = f"task_{task_slot}"
            is_task_override = True
            reason = f"Settings Task Priority ({task_slot.replace('_', ' ')}) -> {m_spec.display_name if m_spec else chosen}."
        else:
            auto_plan = compute_auto_task_assignments(catalog_models, benchmarks_map=saved_bmarks, resource_mgr=rm)
            candidate = auto_plan["assignments"].get(task_slot)
            if candidate and _is_usable(candidate):
                chosen = candidate
                route_category = (
                    "coding_workstation" if (task_slot == "coding" and chosen == "qwen2.5-coder:7b") else
                    task_slot
                )
                reason = auto_plan["reasons"].get(task_slot, f"Criteria-ranked {task_slot} model.")
            elif is_code and _is_usable("qwen2.5-coder:1.5b"):
                chosen = "qwen2.5-coder:1.5b"
                route_category = "coding"
                reason = "Coding/project context detected -> Qwen 2.5 Coder 1.5B."
            else:
                chosen = DEFAULT_CHAT_MODEL if _is_usable(DEFAULT_CHAT_MODEL) else current_model
                route_category = "general_chat"
                reason = "General local assistant -> Gemma 3:1B (default low-latency)."

    admitted, admission_note = _admit_for(chosen)
    fallback_triggered = False
    fallback_reason_type: Optional[str] = None
    fallback_notification: Optional[str] = None

    if not admitted:
        note_low = (admission_note or "").lower()
        if "cpu" in note_low and "ram" in note_low:
            fallback_reason_type = "both"
        elif "cpu" in note_low:
            fallback_reason_type = "cpu"
        elif "ram" in note_low or "memory" in note_low:
            fallback_reason_type = "ram"
        else:
            fallback_reason_type = "resource"

        orig_spec = _spec_for(chosen) or MODEL_REGISTRY[DEFAULT_CHAT_MODEL]
        fallback_candidates: List[str] = []
        if is_code and chosen != "qwen2.5-coder:1.5b":
            fallback_candidates.append("qwen2.5-coder:1.5b")
        for c in (DEFAULT_CHAT_MODEL, "qwen2.5:0.5b"):
            if c != chosen and c not in fallback_candidates:
                fallback_candidates.append(c)

        for fb_tag in fallback_candidates:
            if not _is_usable(fb_tag):
                continue
            adm_fb, _ = _admit_for(fb_tag)
            if adm_fb:
                fb_spec = _spec_for(fb_tag) or MODEL_REGISTRY[DEFAULT_CHAT_MODEL]
                chosen = fb_tag
                admitted = True
                fallback_triggered = True
                prefix = (
                    "Not enough free RAM" if fallback_reason_type == "ram" else
                    "CPU utilization too high" if fallback_reason_type == "cpu" else
                    "System resources constrained"
                )
                fallback_notification = (
                    f"{prefix} for {orig_spec.display_name} ({admission_note or 'limit exceeded'}) "
                    f"— Auto switched to {fb_spec.display_name}."
                )
                admission_note = None
                reason = fallback_notification
                break

        if not admitted and admission_note:
            fallback_notification = admission_note

    spec = _spec_for(chosen) or MODEL_REGISTRY[DEFAULT_CHAT_MODEL]
    muted_flag = bool(getattr(rm, "mute_resource_notifications", False)) is True
    return {
        "selected_model": spec.tag,
        "display_name": spec.display_name,
        "route_category": route_category,
        "reason": reason,
        "admitted": admitted,
        "admission_note": admission_note,
        "fallback_triggered": fallback_triggered,
        "fallback_reason_type": fallback_reason_type,
        "fallback_notification": fallback_notification,
        "notifications_muted": muted_flag,
        "requires_confirmation": spec.requires_confirmation,
        "is_task_override": is_task_override,
        "capabilities": list(spec.capabilities),
        "hardware_tier": tier_info["hardware_tier"],
        "permissions_used": ["loopback_inference_only", f"min_ram_{spec.min_ram_gb:.1f}gb"],
    }


def recommend_vision_model(
    catalog_models: List[Dict[str, Any]],
    requested_model: Optional[str] = None,
    resource_mgr: Optional[ResourceManager] = None,
    reclaimable_ram_gb: float = 0.0,
) -> Dict[str, Any]:
    """
    Deterministically select a verified installed vision model using explicit request,
    saved Settings `vision` task slot, or hardware-scored auto ranking.
    """
    rm = resource_mgr or ResourceManager.get_instance()
    catalog_map = {m["name"]: m for m in catalog_models if isinstance(m, dict) and m.get("name")}
    installed_vision = [
        m for m in catalog_models
        if isinstance(m, dict)
        and m.get("name")
        and m.get("is_installed")
        and (
            m.get("supports_vision")
            or (MODEL_REGISTRY.get(m["name"]) and MODEL_REGISTRY[m["name"]].supports_vision)
        )
    ]

    if requested_model and requested_model.strip():
        tag = requested_model.strip()
        entry = catalog_map.get(tag)
        entry_family = str((entry or {}).get("family") or "").lower()
        entry_caps = list((entry or {}).get("show_capabilities") or [])
        if (entry and entry.get("supports_vision")) or ("vl" in entry_family) or ("vision" in entry_family):
            if "vision" not in [str(c).lower() for c in entry_caps]:
                entry_caps.append("vision")
        spec = MODEL_REGISTRY.get(tag) or build_custom_model_spec(
            tag,
            size_gb=(entry or {}).get("size_gb"),
            show_capabilities=entry_caps,
            user_verified_vision=bool(entry and entry.get("supports_vision")),
        )
        if not spec or not spec.supports_vision:
            raise ValueError(f"Model '{tag}' does not have verified vision capability.")
        admitted, note = rm.check_inference_admission(
            min_ram_override_gb=spec.min_ram_gb,
            reclaimable_ram_gb=reclaimable_ram_gb,
        )
        return {
            "selected_model": spec.tag,
            "display_name": spec.display_name,
            "admitted": admitted,
            "admission_note": note,
            "reason": f"Explicit vision selection: {spec.display_name}.",
            "requires_confirmation": spec.requires_confirmation,
            "runtime_num_ctx": spec.runtime_num_ctx,
            "language_support": spec.language_support,
        }

    if not installed_vision:
        raise ValueError(
            "No local vision model is installed yet. Open Settings -> Setup & Hardware to install a compatible vision model (e.g. qwen3-vl:2b)."
        )

    try:
        task_cfg = load_task_assignments()
        assigned_vision = (task_cfg.get("assignments") or {}).get("vision")
    except Exception:
        assigned_vision = None

    if assigned_vision and assigned_vision in {m["name"] for m in installed_vision}:
        tag = assigned_vision
        entry = catalog_map[tag]
        spec = MODEL_REGISTRY.get(tag) or build_custom_model_spec(
            tag, size_gb=entry.get("size_gb"), show_capabilities=entry.get("show_capabilities")
        )
        admitted, note = rm.check_inference_admission(
            min_ram_override_gb=spec.min_ram_gb,
            reclaimable_ram_gb=reclaimable_ram_gb,
        )
        if admitted:
            return {
                "selected_model": spec.tag,
                "display_name": spec.display_name,
                "admitted": True,
                "admission_note": None,
                "reason": f"Settings Vision task slot -> {spec.display_name}.",
                "requires_confirmation": spec.requires_confirmation,
                "runtime_num_ctx": spec.runtime_num_ctx,
                "language_support": spec.language_support,
            }

    # Auto rank installed vision models by compatibility & fit
    candidates = []
    for entry in installed_vision:
        tag = entry["name"]
        spec = MODEL_REGISTRY.get(tag) or build_custom_model_spec(
            tag, size_gb=entry.get("size_gb"), show_capabilities=entry.get("show_capabilities")
        )
        admitted, note = rm.check_inference_admission(
            min_ram_override_gb=spec.min_ram_gb,
            reclaimable_ram_gb=reclaimable_ram_gb,
        )
        size_gb = float(entry.get("size_gb") or spec.size_gb or 1.5)
        score = (200.0 if admitted else -200.0) - (size_gb * 5.0) - (30.0 if spec.requires_confirmation else 0.0)
        candidates.append((score, tag, spec, admitted, note))

    candidates.sort(key=lambda item: (-item[0], item[1]))
    _, tag, spec, admitted, note = candidates[0]
    return {
        "selected_model": spec.tag,
        "display_name": spec.display_name,
        "admitted": admitted,
        "admission_note": note,
        "reason": f"Auto-selected compatible vision model: {spec.display_name}.",
        "requires_confirmation": spec.requires_confirmation,
        "runtime_num_ctx": spec.runtime_num_ctx,
        "language_support": spec.language_support,
    }
