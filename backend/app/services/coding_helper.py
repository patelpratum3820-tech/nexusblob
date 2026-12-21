"""
Read-Only Coding Helper Service for NEXUS (Master Plan Batch 6).

Provides:
1. Local project symbol & file locator index (read-only across a user-picked folder).
2. Deterministic + optional AI clipboard error explainer that scrubs secrets first and
   reads only bounded context lines inside the user-picked folder.
"""
from __future__ import annotations

import os
from pathlib import Path
import re
from typing import Any, Dict, List, Optional

from app.core.scrubber import redact_secrets

SKIP_DIRS = {
    ".git",
    "node_modules",
    "__pycache__",
    ".venv",
    "venv",
    "dist",
    "build",
    ".next",
    ".idea",
    ".vs",
}

CODE_SYMBOL_EXTS = {
    ".py", ".ts", ".tsx", ".js", ".jsx", ".mjs", ".cjs", ".go", ".rs", ".java", ".cs",
}

MAX_INDEX_FILES = 300
MAX_FILE_BYTES = 32768

_SYMBOL_PATTERNS = [
    ("class", re.compile(r"^\s*(?:export\s+)?(?:abstract\s+)?class\s+([A-Za-z_][A-Za-z0-9_]*)")),
    ("function", re.compile(r"^\s*(?:async\s+)?def\s+([A-Za-z_][A-Za-z0-9_]*)\s*\(")),
    ("function", re.compile(r"^\s*(?:export\s+)?(?:async\s+)?function\s+([A-Za-z_$][A-Za-z0-9_$]*)\s*\(")),
    ("symbol", re.compile(r"^\s*export\s+(?:const|let|interface|type)\s+([A-Za-z_$][A-Za-z0-9_$]*)")),
    ("function", re.compile(r"^\s*(?:pub\s+)?(?:async\s+)?fn\s+([A-Za-z_][A-Za-z0-9_]*)\s*\(")),
    ("function", re.compile(r"^\s*func\s+(?:\([^)]+\)\s*)?([A-Za-z_][A-Za-z0-9_]*)\s*\(")),
]

_PY_TRACE_RE = re.compile(r'File\s+"([^"]+)"\s*,\s*line\s+(\d+)')
_TS_LOC_RE = re.compile(r"([A-Za-z0-9_./\\-]+\.(?:py|ts|tsx|js|jsx|mjs))[:\(](\d+)(?:[:,](\d+))?\)?")
_ERR_HEAD_RE = re.compile(r"\b([A-Z][A-Za-z]+(?:Error|Exception)|error\s+TS\d+|SyntaxError|TypeError|ReferenceError)\b[:\s-]*(.*)")


def index_project_symbols(
    root: Path,
    query: str = "",
    limit: int = 80,
) -> Dict[str, Any]:
    """Scan up to MAX_INDEX_FILES inside `root` read-only and extract code symbols/files."""
    q = " ".join((query or "").strip().lower().split())
    max_items = max(1, min(int(limit), 200))
    symbols: List[Dict[str, Any]] = []
    matching_files: List[str] = []
    scanned_files = 0

    for current, dirnames, filenames in os.walk(root):
        dirnames[:] = sorted(d for d in dirnames if d not in SKIP_DIRS and not d.startswith("."))
        for fname in sorted(filenames):
            if fname.startswith("."):
                continue
            full = Path(current) / fname
            if full.is_symlink():
                continue
            scanned_files += 1
            if scanned_files > MAX_INDEX_FILES:
                break

            try:
                rel = full.relative_to(root).as_posix()
                st = full.stat()
            except OSError:
                continue

            if not q or q in rel.lower():
                if len(matching_files) < max_items:
                    matching_files.append(rel)

            if full.suffix.lower() not in CODE_SYMBOL_EXTS or st.st_size > MAX_FILE_BYTES * 2:
                continue

            try:
                raw = full.read_bytes()[:MAX_FILE_BYTES]
                if b"\x00" in raw:
                    continue
                text = raw.decode("utf-8", errors="replace")
            except OSError:
                continue

            for lineno, line in enumerate(text.splitlines(), start=1):
                for kind, pattern in _SYMBOL_PATTERNS:
                    m = pattern.match(line)
                    if not m:
                        continue
                    sym_name = m.group(1)
                    if not q or q in sym_name.lower() or q in rel.lower():
                        symbols.append({
                            "symbol": sym_name,
                            "kind": kind,
                            "path": rel,
                            "line": lineno,
                        })
                        if len(symbols) >= max_items:
                            return {
                                "root_path": str(root),
                                "query": query.strip(),
                                "scanned_files": scanned_files,
                                "matching_files": matching_files,
                                "symbols": symbols,
                                "truncated": True,
                                "read_only": True,
                            }
                    break
        if scanned_files > MAX_INDEX_FILES:
            break

    return {
        "root_path": str(root),
        "query": query.strip(),
        "scanned_files": min(scanned_files, MAX_INDEX_FILES),
        "matching_files": matching_files,
        "symbols": symbols,
        "truncated": scanned_files > MAX_INDEX_FILES,
        "read_only": True,
    }


def parse_and_explain_clipboard_error(
    raw_text: str,
    root: Optional[Path] = None,
) -> Dict[str, Any]:
    """
    Parse pasted error/stacktrace text cleanly, scrub secrets, match safe read-only snippets
    inside `root` when provided, and produce structured troubleshooting guidance.
    """
    scrubbed = redact_secrets((raw_text or "").strip()[:8000])
    if not scrubbed:
        raise ValueError("Clipboard text is empty.")

    error_type = "Diagnostic Note"
    headline = scrubbed.splitlines()[0][:200]
    for line in reversed(scrubbed.splitlines()):
        m = _ERR_HEAD_RE.search(line)
        if m:
            error_type = m.group(1).strip()
            detail = m.group(2).strip()
            headline = f"{error_type}: {detail}" if detail else error_type
            break

    raw_refs: List[tuple[str, int]] = []
    for m in _PY_TRACE_RE.finditer(scrubbed):
        raw_refs.append((m.group(1), int(m.group(2))))
    for m in _TS_LOC_RE.finditer(scrubbed):
        raw_refs.append((m.group(1), int(m.group(2))))

    locations: List[Dict[str, Any]] = []
    seen_locs: set[tuple[str, int]] = set()
    for raw_path, lineno in raw_refs:
        key = (raw_path, lineno)
        if key in seen_locs:
            continue
        seen_locs.add(key)

        snippet = ""
        resolved_rel = raw_path
        if root is not None:
            candidate_names = [raw_path.replace("\\", "/"), Path(raw_path).name]
            matched_file: Optional[Path] = None
            direct = (root / raw_path).resolve() if not Path(raw_path).is_absolute() else Path(raw_path).resolve()
            if direct.exists() and direct.is_file() and direct.is_relative_to(root):
                matched_file = direct
            else:
                target_name = candidate_names[-1].lower()
                for cur, dirs, fnames in os.walk(root):
                    dirs[:] = [d for d in dirs if d not in SKIP_DIRS]
                    for fn in fnames:
                        if fn.lower() == target_name:
                            cand = (Path(cur) / fn).resolve()
                            if cand.is_relative_to(root):
                                matched_file = cand
                                break
                    if matched_file:
                        break
            if matched_file and matched_file.is_file():
                try:
                    resolved_rel = matched_file.relative_to(root).as_posix()
                    lines = matched_file.read_text(encoding="utf-8", errors="replace").splitlines()
                    lo = max(0, lineno - 2)
                    hi = min(len(lines), lineno + 1)
                    snippet = "\n".join(f"{idx + 1}: {lines[idx]}" for idx in range(lo, hi))
                except OSError:
                    pass

        locations.append({
            "path": resolved_rel,
            "line": lineno,
            "snippet": snippet,
        })
        if len(locations) >= 5:
            break

    suggestions: List[str] = []
    low = scrubbed.lower()
    if "modulenotfounderror" in low or "cannot find module" in low or "no module named" in low:
        suggestions.append("Verify the missing package or relative import path inside your active virtual environment / package.json.")
    elif "ts" in error_type.lower() or "syntaxerror" in low or "unexpected token" in low:
        suggestions.append("Check syntax, missing imports, or mismatched types at the cited file and line number.")
    elif "keyerror" in low or "attributeerror" in low or "typeerror" in low or "undefined" in low:
        suggestions.append("Inspect the null/missing object or wrong argument type right before the failing line.")
    elif "401" in low or "unauthorized" in low or "token" in low:
        suggestions.append("Ensure the session token / auth header is present and non-expired on the request.")
    else:
        suggestions.append("Start from the first application frame in the stack trace and check its inputs/assumptions.")

    return {
        "error_type": error_type,
        "headline": headline,
        "locations": locations,
        "suggestions": suggestions,
        "scrubbed_text": scrubbed[:2000],
        "read_only": True,
    }
