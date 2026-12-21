"""
On-Demand PC Model Benchmarking & Criteria-Based Task Assignment Service for NEXUS.

Design rules:
- Zero silent benchmarking: only runs when the user explicitly triggers a benchmark in Settings.
- Single-model residence & ResourceManager admission apply identically to benchmarks.
- Auto task assignment is strictly deterministic (NEVER random): ranks installed chat models
  per task using (1) task specialty/capabilities, (2) hardware tier & RAM admission, and
  (3) measured local `tokens_per_second` benchmark results.
- Persists saved benchmarks and task assignments cleanly in SQLite `system_settings`.
"""
from datetime import datetime, timezone
import json
import time
from typing import Any, Dict, List, Optional

from app.db.database import get_setting, set_setting
from app.services.ai.registry import (
    DEFAULT_CHAT_MODEL,
    MODEL_REGISTRY,
    build_custom_model_spec,
    validate_chat_model,
)
from app.services.resource_mgr import ResourceManager

BENCHMARKS_SETTING_KEY = "ai_model_benchmarks_json"
TASK_ASSIGNMENTS_SETTING_KEY = "ai_task_assignments_json"

TASK_DEFINITIONS: List[Dict[str, str]] = [
    {
        "task": "general_chat",
        "label": "General Chat & Daily Q&A",
        "criteria": "Balances response speed, low RAM footprint, and conversational fluency.",
    },
    {
        "task": "quick_chat",
        "label": "Quick Prompts & Mini Blob",
        "criteria": "Prioritizes lowest latency and highest tok/s for short answers & pill queries.",
    },
    {
        "task": "coding",
        "label": "Coding & Project Helper",
        "criteria": "Matches code-specialized models first, scaled to available RAM/hardware tier.",
    },
    {
        "task": "reasoning",
        "label": "Deep Reasoning & Architecture",
        "criteria": "Prioritizes reasoning/JSON capability within verified RAM headroom.",
    },
    {
        "task": "vision",
        "label": "Vision & Screen Analysis",
        "criteria": "Selects verified multimodal vision-language models for screen captures within memory headroom.",
    },
]

_BENCHMARK_PROMPT = "Write a concise two-sentence technical summary of what a local SQLite database index does."


def load_saved_benchmarks() -> Dict[str, Dict[str, Any]]:
    try:
        raw = get_setting(BENCHMARKS_SETTING_KEY)
        if not raw:
            return {}
        data = json.loads(raw)
        if isinstance(data, dict):
            return {k: v for k, v in data.items() if isinstance(k, str) and isinstance(v, dict)}
    except Exception:
        pass
    return {}


def save_benchmarks(benchmarks: Dict[str, Dict[str, Any]]) -> None:
    set_setting(BENCHMARKS_SETTING_KEY, json.dumps(benchmarks))


def _default_task_config() -> Dict[str, Any]:
    return {
        "mode": "auto",
        "assignments": {},
        "reasons": {},
        "updated_at": None,
    }


def load_task_assignments() -> Dict[str, Any]:
    try:
        raw = get_setting(TASK_ASSIGNMENTS_SETTING_KEY)
        if not raw:
            return _default_task_config()
        data = json.loads(raw)
        if isinstance(data, dict):
            mode = data.get("mode", "auto")
            if mode not in ("auto", "manual"):
                mode = "auto"
            assignments = data.get("assignments") or {}
            reasons = data.get("reasons") or {}
            if not isinstance(assignments, dict):
                assignments = {}
            if not isinstance(reasons, dict):
                reasons = {}
            return {
                "mode": mode,
                "assignments": {str(k): str(v) for k, v in assignments.items() if k and v},
                "reasons": {str(k): str(v) for k, v in reasons.items() if k and v},
                "updated_at": data.get("updated_at"),
            }
    except Exception:
        pass
    return _default_task_config()


def save_task_assignments(config: Dict[str, Any]) -> Dict[str, Any]:
    mode = config.get("mode", "auto")
    if mode not in ("auto", "manual"):
        raise ValueError("Task assignment mode must be 'auto' or 'manual'.")
    clean_assign = {}
    valid_tasks = {t["task"] for t in TASK_DEFINITIONS}
    for task_key, model_tag in (config.get("assignments") or {}).items():
        if task_key in valid_tasks and isinstance(model_tag, str) and model_tag.strip():
            clean_assign[task_key] = model_tag.strip()

    clean_reasons = {
        str(k): str(v)
        for k, v in (config.get("reasons") or {}).items()
        if k in valid_tasks and isinstance(v, str)
    }
    payload = {
        "mode": mode,
        "assignments": clean_assign,
        "reasons": clean_reasons,
        "updated_at": datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
    }
    set_setting(TASK_ASSIGNMENTS_SETTING_KEY, json.dumps(payload))
    return payload


def _spec_for_catalog_entry(entry: Dict[str, Any]):
    tag = entry.get("name", "")
    if tag in MODEL_REGISTRY:
        return MODEL_REGISTRY[tag]
    return build_custom_model_spec(
        tag,
        size_gb=entry.get("size_gb"),
        show_capabilities=entry.get("show_capabilities"),
    )


def _score_model_for_task(
    task: str,
    entry: Dict[str, Any],
    benchmark: Optional[Dict[str, Any]],
    admitted: bool,
    allows_heavy_auto: bool,
) -> tuple[float, str]:
    """
    Deterministic criteria + benchmark scoring function (never random).
    Returns (score, explanation).
    """
    spec = _spec_for_catalog_entry(entry)
    caps = set(entry.get("capabilities") or spec.capabilities or ())
    tag_low = spec.tag.lower()
    size_gb = float(entry.get("size_gb") or 1.2)
    is_heavy = bool("heavy_ram" in caps or spec.min_ram_gb >= 4.0 or size_gb >= 2.2)

    if benchmark and benchmark.get("status") == "ok" and not benchmark.get("is_mock"):
        measured_tps = float(benchmark.get("tokens_per_second") or 0.0)
        speed_note = f"{measured_tps:.1f} tok/s measured"
    else:
        # Unbenchmarked deterministic speed proxy inversely proportional to weight size
        measured_tps = max(2.0, min(35.0, 28.0 / max(0.5, size_gb)))
        speed_note = f"~{size_gb:.1f} GB est. speed (not yet benchmarked)"

    score = 0.0
    specialty_tag = "general"

    if task == "coding":
        is_coder = ("coding" in caps) or ("coder" in tag_low) or ("codellama" in tag_low) or ("starcoder" in tag_low)
        if is_coder:
            score += 120.0
            specialty_tag = "coding specialty"
        else:
            score -= 60.0
            specialty_tag = "non-coder fallback"

        if is_heavy:
            score += 35.0 if (allows_heavy_auto and admitted) else -45.0
        else:
            score += 20.0

    elif task == "reasoning":
        if "reasoning" in caps or "structured_json" in caps:
            score += 110.0
            specialty_tag = "reasoning specialty"
        elif "coding" in caps:
            score += 45.0
            specialty_tag = "structured fallback"
        else:
            score += 20.0

        # Heavy confirmation-gated models stay strictly opt-in on explicit request unless workstation admitted
        if spec.requires_confirmation:
            score -= 85.0
        if 1.8 <= size_gb <= 3.6:
            score += 30.0
        elif size_gb > 3.6:
            score += 30.0 if (allows_heavy_auto and admitted) else -40.0

    elif task == "vision":
        has_vision = bool(entry.get("supports_vision") or spec.supports_vision or ("vision" in caps))
        if has_vision:
            score += 140.0
            specialty_tag = "verified vision-language model"
        else:
            score -= 250.0
            specialty_tag = "text-only (no vision support)"
        if is_heavy and not (allows_heavy_auto and admitted):
            score -= 40.0

    elif task == "quick_chat":
        if "ultra_light" in caps or size_gb <= 0.6:
            score += 130.0
            specialty_tag = "ultra-light router/chat"
        elif "fast_chat" in caps or size_gb <= 1.2:
            score += 105.0
            specialty_tag = "low-latency chat"
        elif size_gb <= 1.8:
            score += 55.0
        if is_heavy or spec.supports_vision:
            score -= 90.0

    else:  # general_chat
        if "general_chat" in caps or spec.tag == DEFAULT_CHAT_MODEL:
            score += 125.0
            specialty_tag = "general assistant (default)"
        elif "fast_chat" in caps:
            score += 85.0
            specialty_tag = "fast assistant"
        elif "coding" in caps:
            score += 30.0
        if size_gb >= 1.5 or is_heavy:
            score -= 45.0
        if (spec.supports_vision or entry.get("supports_vision")) and "general_chat" not in caps:
            score -= 40.0

    # Admission gate penalty so unrunnable models never win automatically
    if admitted:
        score += 40.0
        adm_note = "hardware admitted"
    else:
        score -= 220.0
        adm_note = f"needs >= {spec.min_ram_gb:.1f} GB free RAM"

    # Real benchmark speed contribution (deterministic, capped so speed enhances rather than overrides coding specialty)
    speed_bonus = min(45.0, measured_tps * 1.1) if task in ("quick_chat", "general_chat") else min(25.0, measured_tps * 0.6)
    score += speed_bonus

    reason = f"{spec.display_name}: {specialty_tag} · {speed_note} · {adm_note}"
    return round(score, 2), reason


def compute_auto_task_assignments(
    catalog_models: List[Dict[str, Any]],
    benchmarks_map: Optional[Dict[str, Dict[str, Any]]] = None,
    resource_mgr: Optional[ResourceManager] = None,
) -> Dict[str, Any]:
    """
    Deterministically assign installed chat models to each task slot using criteria specialty,
    measured benchmark speed, and host hardware tier (never random).
    """
    rm = resource_mgr or ResourceManager.get_instance()
    bmarks = benchmarks_map if benchmarks_map is not None else load_saved_benchmarks()

    metrics = rm.sample_metrics() if hasattr(rm, "sample_metrics") else {}
    tier_info = ResourceManager.detect_hardware_tier(
        metrics.get("ram_total_gb") if isinstance(metrics, dict) else None,
        metrics.get("ram_available_gb") if isinstance(metrics, dict) else None,
    )
    allows_heavy_auto = bool(tier_info.get("allows_heavy_auto"))

    usable = [
        m for m in catalog_models
        if isinstance(m, dict) and m.get("name") and m.get("is_installed") and m.get("is_chat_allowed")
    ]
    if not usable:
        usable = [
            {
                "name": spec.tag,
                "display_name": spec.display_name,
                "is_chat_allowed": spec.is_chat_allowed,
                "is_installed": True,
                "min_ram_gb": spec.min_ram_gb,
                "capabilities": list(spec.capabilities),
                "size_gb": 1.0,
            }
            for spec in MODEL_REGISTRY.values()
            if spec.is_chat_allowed
        ]

    assignments: Dict[str, str] = {}
    reasons: Dict[str, str] = {}

    for tdef in TASK_DEFINITIONS:
        task_key = tdef["task"]
        scored: List[tuple[float, str, str]] = []
        for entry in usable:
            tag = entry["name"]
            spec = _spec_for_catalog_entry(entry)
            if task_key == "vision" and not (entry.get("supports_vision") or spec.supports_vision):
                continue
            admitted, _ = rm.check_inference_admission(min_ram_override_gb=spec.min_ram_gb)
            sc, rsn = _score_model_for_task(
                task_key,
                entry,
                bmarks.get(tag),
                admitted=admitted,
                allows_heavy_auto=allows_heavy_auto,
            )
            # Tag tiebreak guarantees strict determinism
            scored.append((sc, tag, rsn))

        if not scored:
            assignments[task_key] = ""
            reasons[task_key] = (
                "No local vision model installed yet. Install a compatible vision model in Setup & Hardware."
                if task_key == "vision"
                else "No compatible local model installed."
            )
            continue

        scored.sort(key=lambda item: (-item[0], item[1]))
        best_score, best_tag, best_reason = scored[0]
        assignments[task_key] = best_tag
        reasons[task_key] = f"{best_reason} (score {best_score:.1f})"

    return {
        "mode": "auto",
        "assignments": assignments,
        "reasons": reasons,
        "hardware_tier": tier_info["hardware_tier"],
        "hardware_tier_label": tier_info["hardware_tier_label"],
    }


async def run_local_model_benchmarks(
    provider: Any,
    resource_mgr: ResourceManager,
    model_names: Optional[List[str]] = None,
) -> Dict[str, Any]:
    """
    Explicitly benchmark installed chat models on the user's PC (triggered ONLY on user click).
    Obeys single-model residence, ResourceManager admission gates, and lock checks.
    """
    catalog = await provider.get_catalog_status()
    catalog_models = catalog.get("models", [])
    catalog_map = {m["name"]: m for m in catalog_models if isinstance(m, dict) and m.get("name")}

    discovered_specs = {
        tag: _spec_for_catalog_entry(entry)
        for tag, entry in catalog_map.items()
        if entry.get("is_installed")
    }

    if model_names:
        targets = [m.strip() for m in model_names if isinstance(m, str) and m.strip()]
    else:
        targets = [
            m["name"] for m in catalog_models
            if isinstance(m, dict) and m.get("is_installed") and m.get("is_chat_allowed")
        ]

    if not targets:
        raise ValueError("No installed chat models were found to benchmark.")

    saved = load_saved_benchmarks()
    run_results: List[Dict[str, Any]] = []
    now_iso = datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")

    for tag in targets:
        entry = catalog_map.get(tag)
        try:
            spec = validate_chat_model(
                tag,
                is_explicit_confirmation=True,
                discovered_specs=discovered_specs,
            )
        except Exception as exc:
            run_results.append({
                "model": tag,
                "display_name": entry["display_name"] if entry else tag,
                "status": "skipped_invalid",
                "error": str(exc),
                "benchmarked_at": now_iso,
            })
            continue

        admitted, reason = resource_mgr.check_inference_admission(min_ram_override_gb=spec.min_ram_gb)
        if not admitted:
            rec = {
                "model": spec.tag,
                "display_name": spec.display_name,
                "status": "skipped_admission",
                "error": reason or "Resource admission floor not met.",
                "min_ram_gb": spec.min_ram_gb,
                "capabilities": list(spec.capabilities),
                "benchmarked_at": now_iso,
            }
            saved[spec.tag] = rec
            run_results.append(rec)
            continue

        t0 = time.perf_counter()
        try:
            res = await provider.generate_response(
                [{"role": "user", "content": _BENCHMARK_PROMPT}],
                model_name=spec.tag,
                temperature=0.1,
                max_tokens=24,
                is_explicit_confirmation=True,
            )
            elapsed_ms = round((time.perf_counter() - t0) * 1000.0, 1)
            usage = res.get("usage") or {}
            eval_count = int(
                res.get("completion_tokens")
                or res.get("eval_count")
                or usage.get("completion_tokens")
                or len((res.get("reply") or "").split())
            )
            tps = res.get("tokens_per_second") or usage.get("tokens_per_second")
            if tps is None or float(tps) <= 0.0:
                tps = round(eval_count / max(0.05, elapsed_ms / 1000.0), 2)
            else:
                tps = round(float(tps), 2)

            post_metrics = resource_mgr.sample_metrics()
            rec = {
                "model": spec.tag,
                "display_name": spec.display_name,
                "status": "ok",
                "tokens_per_second": tps,
                "elapsed_ms": elapsed_ms,
                "eval_count": eval_count,
                "provider": res.get("provider", "unknown"),
                "is_mock": bool(res.get("is_mock", False)),
                "ram_used_gb": post_metrics.get("ram_used_gb"),
                "ram_available_gb": post_metrics.get("ram_available_gb"),
                "size_gb": entry.get("size_gb") if entry else None,
                "capabilities": list(spec.capabilities),
                "benchmarked_at": now_iso,
            }
            saved[spec.tag] = rec
            run_results.append(rec)
        except Exception as exc:
            rec = {
                "model": spec.tag,
                "display_name": spec.display_name,
                "status": "failed",
                "error": str(exc),
                "benchmarked_at": now_iso,
            }
            saved[spec.tag] = rec
            run_results.append(rec)

    save_benchmarks(saved)

    # Recompute auto assignments if user is currently in auto mode
    current_cfg = load_task_assignments()
    auto_plan = compute_auto_task_assignments(catalog_models, benchmarks_map=saved, resource_mgr=resource_mgr)
    if current_cfg.get("mode") == "auto":
        save_task_assignments({
            "mode": "auto",
            "assignments": auto_plan["assignments"],
            "reasons": auto_plan["reasons"],
        })

    return {
        "results": run_results,
        "saved_benchmarks": saved,
        "auto_assignments": auto_plan,
    }
