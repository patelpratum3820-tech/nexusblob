"""
NEXUS Multi-tier Memory Engine (Phase 1 Upgraded).
Manages separated tiers:
1. Personal Preferences
2. Project-Specific Memory
3. Temporary Conversation Context
4. Confirmed Decisions
5. Technical Documentation
6. Task History

Supports FTS5 keyword retrieval + optional Nomic semantic vector hybrid scoring,
secret scrubbing BEFORE storage or embedding, and non-silent memory suggestions.
"""
import re
import uuid
from typing import Any, Dict, List, Optional

from app.core.scrubber import assert_no_secrets, scan_for_secret
from app.db.database import get_db_cursor
from app.services.embeddings import (
    delete_embedding,
    query_semantic_matches,
)

VALID_CATEGORIES = {
    "personal_preference",
    "project_decision",
    "conversation_context",
    "confirmed_decision",
    "technical_doc",
    "task_history",
}

_FTS_TOKEN_RE = re.compile(r"[A-Za-z0-9_]+")
_FTS_STOPWORDS = {
    "what", "which", "who", "whom", "whose", "when", "where", "why", "how",
    "did", "does", "do", "is", "are", "was", "were", "be", "been",
    "have", "has", "had", "can", "could", "should", "would", "will",
    "use", "used", "using", "in", "on", "at", "to", "for", "of", "from",
    "by", "with", "about", "the", "a", "an", "and", "or", "my", "our", "me", "i",
}
_SUGGEST_PATTERNS = (
    (re.compile(r"\bi\s+prefer\s+(.{4,100})", re.IGNORECASE), "user_preference", "personal_preference"),
    (re.compile(r"\balways\s+use\s+(.{3,90})", re.IGNORECASE), "workflow_rule", "personal_preference"),
    (re.compile(r"\bremember\s+(?:that\s+)?(.{4,120})", re.IGNORECASE), "remembered_note", "confirmed_decision"),
    (re.compile(r"\b(?:we|i)\s+(?:chose|use|decided on)\s+(.{3,90})", re.IGNORECASE), "architecture_choice", "project_decision"),
)


def _build_safe_fts_query(raw_query: str) -> str:
    tokens = _FTS_TOKEN_RE.findall((raw_query or "").lower())
    meaningful = [t for t in tokens if len(t) >= 2 and t not in _FTS_STOPWORDS]
    if not meaningful:
        meaningful = [t for t in tokens if len(t) >= 2] or tokens
    if not meaningful:
        return ""
    return " OR ".join(f'"{t}"*' for t in meaningful[:8])


class MemoryService:
    def __init__(self):
        pass

    def add_memory(
        self,
        category: str,
        key: str,
        content: str,
        project_id: Optional[str] = None,
        source: str = "user",
        confidence: float = 1.0,
    ) -> Dict[str, Any]:
        """Store a new memory item with secret scrubbing safety net and conflict detection."""
        if category not in VALID_CATEGORIES:
            raise ValueError(f"Invalid category: {category}. Must be one of {VALID_CATEGORIES}")
        assert_no_secrets(key, content)

        mem_id = f"mem_{uuid.uuid4().hex[:8]}"

        with get_db_cursor() as cursor:
            if project_id:
                cursor.execute(
                    "SELECT id, content FROM memories WHERE category = ? AND project_id = ? AND key = ? AND is_active = 1",
                    (category, project_id, key),
                )
            else:
                cursor.execute(
                    "SELECT id, content FROM memories WHERE category = ? AND project_id IS NULL AND key = ? AND is_active = 1",
                    (category, key),
                )
            existing = cursor.fetchone()
            conflict_detected = False
            prior_content = None
            deactivated_id = None

            if existing:
                conflict_detected = True
                prior_content = existing["content"]
                deactivated_id = existing["id"]
                cursor.execute("UPDATE memories SET is_active = 0 WHERE id = ?", (existing["id"],))

            cursor.execute(
                """
                INSERT INTO memories (id, category, project_id, key, content, source, confidence, is_active)
                VALUES (?, ?, ?, ?, ?, ?, ?, 1)
                """,
                (mem_id, category, project_id, key, content, source, confidence),
            )

        if deactivated_id:
            delete_embedding("memory", deactivated_id)

        return {
            "id": mem_id,
            "category": category,
            "key": key,
            "content": content,
            "project_id": project_id,
            "source": source,
            "confidence": confidence,
            "conflict_resolved": conflict_detected,
            "prior_content": prior_content,
            "status": "stored",
        }

    def list_memories(
        self,
        category: Optional[str] = None,
        project_id: Optional[str] = None,
        query: Optional[str] = None,
    ) -> List[Dict[str, Any]]:
        """Query memories with optional filtering by category, project isolation, and text query."""
        sql = "SELECT * FROM memories WHERE is_active = 1"
        params: List[Any] = []

        if category:
            sql += " AND category = ?"
            params.append(category)

        if project_id is not None:
            sql += " AND project_id = ?"
            params.append(project_id)

        if query:
            sql += " AND (key LIKE ? OR content LIKE ?)"
            params.extend([f"%{query}%", f"%{query}%"])

        sql += " ORDER BY updated_at DESC"

        with get_db_cursor() as cursor:
            cursor.execute(sql, tuple(params))
            rows = cursor.fetchall()

        return [dict(r) for r in rows]

    def hybrid_search(
        self,
        query: str,
        category: Optional[str] = None,
        project_id: Optional[str] = None,
        query_vector: Optional[List[float]] = None,
        limit: int = 20,
    ) -> Dict[str, Any]:
        """
        Combine SQLite FTS5 keyword matching with optional semantic vector similarity.
        Always preserves FTS5/LIKE retrieval even when embeddings are offline.
        """
        q_clean = (query or "").strip()
        if not q_clean:
            rows = self.list_memories(category=category, project_id=project_id)[:limit]
            for r in rows:
                r["matched_via"] = "list"
                r["score"] = 1.0
                r["decision_reason"] = "Recent active memories"
            return {
                "results": rows,
                "retrieval_mode": "list",
                "semantic_active": False,
                "decision_reason": "Empty query returned active memories sorted by recency.",
            }

        fts_expr = _build_safe_fts_query(q_clean)
        fts_hits: Dict[str, Dict[str, Any]] = {}

        with get_db_cursor() as cursor:
            fts_available = False
            if fts_expr:
                try:
                    sql = """
                        SELECT m.*, bm25(memories_fts) AS rank_score
                        FROM memories_fts
                        JOIN memories m ON m.rowid = memories_fts.rowid
                        WHERE memories_fts MATCH ? AND m.is_active = 1
                    """
                    params: List[Any] = [fts_expr]
                    if category:
                        sql += " AND m.category = ?"
                        params.append(category)
                    if project_id is not None:
                        sql += " AND m.project_id = ?"
                        params.append(project_id)
                    sql += " ORDER BY rank_score ASC LIMIT ?"
                    params.append(limit * 2)
                    cursor.execute(sql, tuple(params))
                    fts_available = True
                    rows = cursor.fetchall()
                    for idx, row in enumerate(rows):
                        item = dict(row)
                        # Scale keyword score cleanly (0.45..0.92) so high-confidence semantic matches
                        # compete fairly when phrasing uses synonyms ('database' -> 'Firebase')
                        item["fts_score"] = round(max(0.35, 0.92 - idx * 0.08), 4)
                        fts_hits[item["id"]] = item
                except Exception:
                    fts_available = False

            if not fts_available:
                for row in self.list_memories(category=category, project_id=project_id, query=q_clean)[:limit]:
                    row["fts_score"] = 0.75
                    fts_hits[row["id"]] = row

        semantic_hits: Dict[str, float] = {}
        semantic_active = bool(query_vector)
        if query_vector:
            vec_matches = query_semantic_matches(
                query_vector=query_vector,
                source_types=["memory"],
                project_id=project_id,
                limit=limit * 2,
                min_score=0.2,
            )
            for m in vec_matches:
                semantic_hits[m["source_id"]] = float(m["semantic_score"])

        merged_ids = set(fts_hits.keys()) | set(semantic_hits.keys())
        by_id: Dict[str, Dict[str, Any]] = {k: dict(v) for k, v in fts_hits.items()}

        missing_sem_ids = [mid for mid in semantic_hits if mid not in by_id]
        if missing_sem_ids:
            with get_db_cursor() as cursor:
                placeholders = ",".join("?" for _ in missing_sem_ids)
                sql = f"SELECT * FROM memories WHERE id IN ({placeholders}) AND is_active = 1"
                params = list(missing_sem_ids)
                if category:
                    sql += " AND category = ?"
                    params.append(category)
                if project_id is not None:
                    sql += " AND project_id = ?"
                    params.append(project_id)
                cursor.execute(sql, tuple(params))
                for row in cursor.fetchall():
                    by_id[row["id"]] = dict(row)

        results: List[Dict[str, Any]] = []
        for mid in merged_ids:
            row = by_id.get(mid)
            if not row:
                continue
            f_score = float(row.pop("fts_score", 0.0))
            s_score = float(semantic_hits.get(mid, 0.0))

            if f_score > 0 and s_score > 0:
                final_score = 0.55 * f_score + 0.45 * s_score
                matched_via = "hybrid"
                reason = f"Matched FTS5 keywords and Nomic semantic meaning ({s_score:.2f})"
            elif s_score > 0:
                final_score = s_score
                matched_via = "semantic"
                reason = f"Matched via Nomic semantic similarity ({s_score:.2f})"
            else:
                final_score = f_score
                matched_via = "fts5"
                reason = "Matched exact/prefix terms via SQLite FTS5"

            row["score"] = round(final_score, 4)
            row["matched_via"] = matched_via
            row["decision_reason"] = reason
            results.append(row)

        results.sort(key=lambda item: item["score"], reverse=True)
        mode = (
            "hybrid_fts5_semantic"
            if semantic_active
            else "fts5_keyword_only"
        )
        return {
            "results": results[:limit],
            "retrieval_mode": mode,
            "semantic_active": semantic_active,
            "decision_reason": (
                "Combined SQLite FTS5 BM25 + Nomic vector cosine similarity"
                if semantic_active
                else "SQLite FTS5 keyword search (semantic embeddings unavailable or disabled)"
            ),
        }

    def suggest_memory_candidates(self, text: str) -> List[Dict[str, str]]:
        """
        Inspect user chat text and extract non-secret, un-saved candidate memory suggestions.
        NEVER writes silently to SQLite; UI must present 'Save to Memory?' for user click.
        """
        clean = " ".join((text or "").strip().split())
        if not clean or scan_for_secret(clean) is not None:
            return []

        suggestions: List[Dict[str, str]] = []
        seen_contents = set()
        for pat, default_key, cat in _SUGGEST_PATTERNS:
            m = pat.search(clean)
            if m:
                val = m.group(1).strip().rstrip(".,;!?")
                if len(val) >= 4 and val.lower() not in seen_contents:
                    seen_contents.add(val.lower())
                    suggestions.append({
                        "category": cat,
                        "key": default_key,
                        "content": val[:240],
                    })
        return suggestions[:2]

    def update_memory(self, memory_id: str, new_content: str, confidence: float = 1.0) -> bool:
        """Update existing memory content after secret scrubbing validation."""
        assert_no_secrets(new_content)
        with get_db_cursor() as cursor:
            cursor.execute(
                """
                UPDATE memories
                SET content = ?, confidence = ?, updated_at = CURRENT_TIMESTAMP
                WHERE id = ? AND is_active = 1
                """,
                (new_content, confidence, memory_id),
            )
            updated = cursor.rowcount > 0
        if updated:
            delete_embedding("memory", memory_id)
        return updated

    def delete_memory(self, memory_id: str) -> bool:
        """Permanently delete or deactivate a memory entry and clear its vector."""
        with get_db_cursor() as cursor:
            cursor.execute("UPDATE memories SET is_active = 0 WHERE id = ?", (memory_id,))
            deleted = cursor.rowcount > 0
        if deleted:
            delete_embedding("memory", memory_id)
            from app.services.timeline import mark_timeline_undone

            mark_timeline_undone("memory_create", memory_id)
        return deleted
