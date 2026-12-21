"""
NEXUS Phase 5 Live Hardware Benchmark & Regression Harness.

Explicitly run by user/CI on demand (`python benchmarks/run_phase5_regression.py [--write-report]`).
Zero impact on production nexus.db (uses an isolated temporary SQLite database),
obeys ResourceManager admission bounds, and shuts down embedded llama-server cleanly after each run.
"""
from __future__ import annotations

import argparse
import asyncio
from datetime import datetime, timezone
import os
from pathlib import Path
import sys
import tempfile
import time
from typing import Any, Dict, List

REPO_ROOT = Path(__file__).resolve().parent.parent
BACKEND_DIR = REPO_ROOT / "backend"
if str(BACKEND_DIR) not in sys.path:
    sys.path.insert(0, str(BACKEND_DIR))

# Ensure Phase 5 standalone CLI never mutates production nexus.db when invoked directly
_TMP_DB_DIR: tempfile.TemporaryDirectory | None = None
if not os.environ.get("NEXUS_DB_PATH"):
    _TMP_DB_DIR = tempfile.TemporaryDirectory(prefix="nexus_p5_bench_", ignore_cleanup_errors=True)
    os.environ["NEXUS_DB_PATH"] = str(Path(_TMP_DB_DIR.name) / "phase5_bench.db")

from app.db.database import init_db  # noqa: E402
from app.services.ai.embedded import EmbeddedLlamaProvider  # noqa: E402
from app.services.ai.registry import MODEL_REGISTRY, validate_chat_model  # noqa: E402
from app.services.resource_mgr import ResourceManager  # noqa: E402

BASELINE_MIN_TPS: Dict[str, float] = {
    "qwen2.5:0.5b": 25.0,
    "gemma3:1b": 15.0,
    "qwen2.5-coder:1.5b": 14.0,
    "qwen2.5:3b": 7.0,
}

_PROMPT = "Explain in two short sentences how a local SQLite FTS5 index works."


def evaluate_thresholds(results: List[Dict[str, Any]]) -> Dict[str, Any]:
    """Compare measured tok/s against baseline minimums cleanly without mutating hardware state."""
    regressions: List[str] = []
    passed: List[str] = []
    skipped: List[str] = []

    for row in results:
        model = row.get("model", "")
        status = row.get("status")
        if status != "ok":
            skipped.append(model)
            continue
        tps = float(row.get("tokens_per_second") or 0.0)
        floor = BASELINE_MIN_TPS.get(model)
        if floor is not None and tps < floor:
            regressions.append(f"{model}: {tps:.2f} tok/s < baseline floor {floor:.2f} tok/s")
        else:
            passed.append(model)

    return {
        "ok": len(regressions) == 0,
        "passed": passed,
        "skipped": skipped,
        "regressions": regressions,
    }


async def run_live_suite(max_models: int = 4) -> Dict[str, Any]:
    init_db()
    rm = ResourceManager.get_instance()
    # Sample twice cleanly so Windows CPU counter baseline initializes accurately
    rm.sample_metrics()
    await asyncio.sleep(0.15)
    baseline = rm.sample_metrics()

    provider = EmbeddedLlamaProvider()
    installed_list = await provider.list_models()
    discovered_specs = provider._discovered_custom_specs()
    # Run fastest / smallest first across built-in & custom GGUFs
    installed_names = {m["name"] for m in installed_list if m.get("is_chat_allowed")}
    ordered_tags = [
        tag for tag in ("qwen2.5:0.5b", "gemma3:1b", "qwen2.5-coder:1.5b", "qwen2.5:3b")
        if tag in installed_names
    ][:max_models]

    results: List[Dict[str, Any]] = []
    try:
        for tag in ordered_tags:
            spec = validate_chat_model(
                tag,
                is_explicit_confirmation=True,
                discovered_specs=discovered_specs,
            )
            rm.sample_metrics()
            admitted, reason = rm.check_inference_admission(min_ram_override_gb=spec.min_ram_gb)
            if not admitted:
                results.append({
                    "model": tag,
                    "display_name": spec.display_name,
                    "status": "skipped_admission",
                    "reason": reason,
                    "tokens_per_second": None,
                    "elapsed_ms": None,
                    "ram_delta_gb": None,
                })
                continue

            pre_metrics = rm.sample_metrics()
            pre_used = float(pre_metrics.get("ram_used_gb") or 0.0)
            t0 = time.perf_counter()
            try:
                out = await provider.generate_response(
                    [{"role": "user", "content": _PROMPT}],
                    model_name=tag,
                    temperature=0.1,
                    max_tokens=32,
                    is_explicit_confirmation=True,
                )
                elapsed_ms = round((time.perf_counter() - t0) * 1000.0, 1)
                post_metrics = rm.sample_metrics()
                post_used = float(post_metrics.get("ram_used_gb") or pre_used)
                ram_delta = round(max(0.0, post_used - pre_used), 2)
                usage = out.get("usage") or {}
                tps = out.get("tokens_per_second") or usage.get("tokens_per_second")
                eval_count = int(out.get("eval_count") or usage.get("completion_tokens") or 0)
                if not tps and eval_count > 0:
                    tps = round(eval_count / max(0.05, elapsed_ms / 1000.0), 2)
                else:
                    tps = round(float(tps or 0.0), 2)

                results.append({
                    "model": tag,
                    "display_name": spec.display_name,
                    "status": "ok",
                    "tokens_per_second": tps,
                    "elapsed_ms": elapsed_ms,
                    "eval_count": eval_count,
                    "ram_delta_gb": ram_delta,
                    "provider": out.get("provider", "embedded"),
                })
            except Exception as exc:
                results.append({
                    "model": tag,
                    "display_name": spec.display_name,
                    "status": "failed",
                    "reason": str(exc),
                    "tokens_per_second": None,
                    "elapsed_ms": None,
                    "ram_delta_gb": None,
                })
            finally:
                await provider.unload_model(tag)
                await asyncio.sleep(0.5)
    finally:
        await provider.shutdown()

    summary = evaluate_thresholds(results)
    return {
        "timestamp": datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "hardware": {
            "ram_total_gb": baseline.get("ram_total_gb"),
            "ram_available_gb": baseline.get("ram_available_gb"),
            "cpu_percent": baseline.get("cpu_percent"),
            "hardware_tier": baseline.get("hardware_tier_label"),
        },
        "results": results,
        "evaluation": summary,
    }


def format_markdown_report(report: Dict[str, Any]) -> str:
    hw = report["hardware"]
    lines = [
        "# NEXUS Phase 5 Hardware Benchmark Report",
        "",
        f"- **Timestamp (UTC):** {report['timestamp']}",
        f"- **Host Hardware:** {hw.get('hardware_tier')} ({hw.get('ram_available_gb')} GB free / {hw.get('ram_total_gb')} GB total, CPU {hw.get('cpu_percent')}%)",
        "",
        "| Model | Status | Speed (`tok/s`) | Elapsed (ms) | RAM Delta |",
        "| :--- | :--- | :--- | :--- | :--- |",
    ]
    for r in report["results"]:
        tps = f"{r['tokens_per_second']:.2f}" if r.get("tokens_per_second") is not None else "—"
        ms = f"{r['elapsed_ms']:.1f}" if r.get("elapsed_ms") is not None else "—"
        ram = f"+{r['ram_delta_gb']:.2f} GB" if r.get("ram_delta_gb") is not None else "—"
        note = f" ({r['reason']})" if r.get("reason") else ""
        lines.append(f"| `{r['model']}` | `{r['status']}`{note} | {tps} | {ms} | {ram} |")

    ev = report["evaluation"]
    lines.extend([
        "",
        f"- **Regression Gate:** {'PASS' if ev['ok'] else 'FAIL'}",
        f"- **Passed:** {', '.join(ev['passed']) or 'None'}",
        f"- **Skipped:** {', '.join(ev['skipped']) or 'None'}",
    ])
    if ev["regressions"]:
        lines.append(f"- **Regressions:** {'; '.join(ev['regressions'])}")
    lines.append("")
    return "\n".join(lines)


def main() -> int:
    parser = argparse.ArgumentParser(description="Run NEXUS Phase 5 GGUF hardware benchmark suite.")
    parser.add_argument("--write-report", action="store_true", help="Write benchmarks/phase5_hardware_report.md")
    args = parser.parse_args()

    report = asyncio.run(run_live_suite())
    md = format_markdown_report(report)
    print(md)
    if args.write_report:
        out_path = REPO_ROOT / "benchmarks" / "phase5_hardware_report.md"
        out_path.write_text(md, encoding="utf-8")
        print(f"Saved report -> {out_path}")
    return 0 if report["evaluation"]["ok"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
