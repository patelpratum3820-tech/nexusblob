"""
Persistent Conversation, Revisions/Branching & SQLite FTS5 Search Service for NEXUS.
Reads and writes to `conversations`, `messages`, `conversation_branches`, and `messages_fts`
(migrations 0002 + 0017).
"""
import json
import re
import uuid
from typing import Any, Dict, List, Optional
from app.db.database import get_db_cursor

_ALLOWED_CONTEXT_META_KEYS = (
    "capture_id",
    "generation_seq",
    "capture_mode",
    "source_label",
    "captured_at",
    "normalized_dimensions",
    "model",
)


def _sanitize_context_meta(meta: Optional[Dict[str, Any]]) -> Optional[str]:
    if not isinstance(meta, dict):
        return None
    cleaned: Dict[str, Any] = {}
    for k in _ALLOWED_CONTEXT_META_KEYS:
        val = meta.get(k)
        if isinstance(val, (str, int, float, bool)):
            cleaned[k] = val[:160] if isinstance(val, str) else val
    return json.dumps(cleaned, ensure_ascii=False) if cleaned else None


def _build_fts_match_query(raw_query: str) -> Optional[str]:
    """Convert raw user search text into a safe FTS5 prefix query."""
    tokens = [tok for tok in re.findall(r"\w+", raw_query or "", re.UNICODE) if tok]
    if not tokens:
        return None
    return " ".join(f'"{tok}"*' for tok in tokens[:8])


def _derive_auto_title(content: str, max_len: int = 48) -> str:
    clean = " ".join((content or "").strip().split())
    if not clean:
        return "New Chat"
    if len(clean) <= max_len:
        return clean
    return clean[: max_len - 1].rstrip() + "…"


def _format_message_row(row: Any) -> Dict[str, Any]:
    d = dict(row)
    raw_meta = d.pop("context_meta_json", None)
    parsed_meta = None
    if isinstance(raw_meta, str) and raw_meta.strip():
        try:
            parsed_meta = json.loads(raw_meta)
        except json.JSONDecodeError:
            parsed_meta = None
    d["context_meta"] = parsed_meta
    d["is_active"] = bool(d.get("is_active", 1))
    d["branch_id"] = d.get("branch_id") or "main"
    d["revision_number"] = int(d.get("revision_number") or 1)
    d["status"] = d.get("status") or "completed"
    return d


def _ensure_main_branch(cursor: Any, conversation_id: str) -> None:
    cursor.execute(
        """
        INSERT OR IGNORE INTO conversation_branches (id, conversation_id, label, revision_index)
        VALUES ('main', ?, 'Main', 1)
        """,
        (conversation_id,),
    )


class ConversationService:
    """CRUD, revision branching, message invalidation, and FTS5 search over persisted chat history."""

    @staticmethod
    def create_conversation(
        title: str = "New Chat",
        project_id: Optional[str] = None,
        model_name: Optional[str] = None,
    ) -> Dict[str, Any]:
        conv_id = f"conv_{uuid.uuid4().hex[:12]}"
        clean_title = (title or "New Chat").strip() or "New Chat"

        with get_db_cursor() as cursor:
            if project_id:
                cursor.execute("SELECT id FROM projects WHERE id = ?", (project_id,))
                if not cursor.fetchone():
                    project_id = None

            cursor.execute(
                """
                INSERT INTO conversations (id, title, project_id, model_name, active_branch_id)
                VALUES (?, ?, ?, ?, 'main')
                """,
                (conv_id, clean_title, project_id, model_name),
            )
            _ensure_main_branch(cursor, conv_id)
            cursor.execute(
                """
                SELECT id, title, project_id, model_name, archived, active_branch_id, created_at, updated_at
                FROM conversations WHERE id = ?
                """,
                (conv_id,),
            )
            row = cursor.fetchone()

        return dict(row)

    @staticmethod
    def list_conversations(
        limit: int = 50,
        include_archived: bool = False,
        project_id: Optional[str] = None,
    ) -> List[Dict[str, Any]]:
        safe_limit = max(1, min(limit, 200))
        clauses = []
        params: List[Any] = []

        if not include_archived:
            clauses.append("c.archived = 0")
        if project_id:
            clauses.append("c.project_id = ?")
            params.append(project_id)

        where_sql = f"WHERE {' AND '.join(clauses)}" if clauses else ""
        params.append(safe_limit)

        with get_db_cursor() as cursor:
            cursor.execute(
                f"""
                SELECT
                    c.id,
                    c.title,
                    c.project_id,
                    c.model_name,
                    c.archived,
                    c.active_branch_id,
                    c.created_at,
                    c.updated_at,
                    (
                        SELECT COUNT(*) FROM messages m
                        WHERE m.conversation_id = c.id
                          AND m.is_active = 1
                          AND m.branch_id = COALESCE(c.active_branch_id, 'main')
                    ) AS message_count
                FROM conversations c
                {where_sql}
                ORDER BY datetime(c.updated_at) DESC, c.rowid DESC
                LIMIT ?
                """,
                params,
            )
            return [dict(r) for r in cursor.fetchall()]

    @staticmethod
    def get_conversation(
        conversation_id: str,
        branch_id: Optional[str] = None,
    ) -> Optional[Dict[str, Any]]:
        with get_db_cursor() as cursor:
            cursor.execute(
                """
                SELECT id, title, project_id, model_name, archived, active_branch_id, created_at, updated_at
                FROM conversations WHERE id = ?
                """,
                (conversation_id,),
            )
            conv_row = cursor.fetchone()
            if not conv_row:
                return None

            _ensure_main_branch(cursor, conversation_id)
            target_branch = (branch_id or conv_row["active_branch_id"] or "main").strip() or "main"

            cursor.execute(
                """
                SELECT id, conversation_id, parent_branch_id, fork_point_message_id,
                       edit_root_message_id, label, revision_index, created_at
                FROM conversation_branches
                WHERE conversation_id = ?
                ORDER BY revision_index ASC, rowid ASC
                """,
                (conversation_id,),
            )
            branches = [dict(b) for b in cursor.fetchall()]
            if branches and target_branch not in {b["id"] for b in branches}:
                target_branch = branches[0]["id"]

            cursor.execute(
                """
                SELECT id, conversation_id, role, content, model_name, provider,
                       tokens_per_second, eval_count, branch_id, parent_message_id,
                       revision_number, edited_from_message_id, superseded_by_branch_id,
                       is_active, status, context_meta_json, created_at, updated_at
                FROM messages
                WHERE conversation_id = ? AND branch_id = ? AND is_active = 1
                ORDER BY id ASC
                """,
                (conversation_id, target_branch),
            )
            messages = [_format_message_row(m) for m in cursor.fetchall()]

        result = dict(conv_row)
        result["active_branch_id"] = target_branch
        result["branches"] = branches
        result["messages"] = messages
        result["outdated_count"] = sum(
            1 for m in messages if m.get("status") == "outdated" or m.get("superseded_by_branch_id")
        )
        return result

    @staticmethod
    def append_message(
        conversation_id: str,
        role: str,
        content: str,
        model_name: Optional[str] = None,
        provider: Optional[str] = None,
        tokens_per_second: Optional[float] = None,
        eval_count: Optional[int] = None,
        branch_id: Optional[str] = None,
        parent_message_id: Optional[int] = None,
        status: str = "completed",
        context_meta: Optional[Dict[str, Any]] = None,
    ) -> Optional[Dict[str, Any]]:
        if role not in ("user", "assistant", "system"):
            raise ValueError(f"Invalid role '{role}'. Must be user, assistant, or system.")
        if status not in ("completed", "failed", "cancelled", "generating", "outdated", "superseded"):
            status = "completed"

        meta_json = _sanitize_context_meta(context_meta)

        with get_db_cursor() as cursor:
            cursor.execute(
                "SELECT id, title, active_branch_id FROM conversations WHERE id = ?",
                (conversation_id,),
            )
            conv = cursor.fetchone()
            if not conv:
                return None

            _ensure_main_branch(cursor, conversation_id)
            target_branch = (branch_id or conv["active_branch_id"] or "main").strip() or "main"

            if parent_message_id is None:
                cursor.execute(
                    """
                    SELECT id FROM messages
                    WHERE conversation_id = ? AND branch_id = ? AND is_active = 1
                    ORDER BY id DESC LIMIT 1
                    """,
                    (conversation_id, target_branch),
                )
                prev_row = cursor.fetchone()
                if prev_row:
                    parent_message_id = int(prev_row["id"])

            cursor.execute(
                """
                INSERT INTO messages (
                    conversation_id, role, content, model_name, provider,
                    tokens_per_second, eval_count, branch_id, parent_message_id,
                    status, context_meta_json
                ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
                """,
                (
                    conversation_id,
                    role,
                    content,
                    model_name,
                    provider,
                    tokens_per_second,
                    eval_count,
                    target_branch,
                    parent_message_id,
                    status,
                    meta_json,
                ),
            )
            msg_id = cursor.lastrowid

            new_title = conv["title"]
            if role == "user" and (conv["title"] in ("New Chat", "New Conversation", "")):
                new_title = _derive_auto_title(content)

            cursor.execute(
                """
                UPDATE conversations
                SET title = ?,
                    model_name = COALESCE(?, model_name),
                    updated_at = CURRENT_TIMESTAMP
                WHERE id = ?
                """,
                (new_title, model_name, conversation_id),
            )

            cursor.execute(
                """
                SELECT id, conversation_id, role, content, model_name, provider,
                       tokens_per_second, eval_count, branch_id, parent_message_id,
                       revision_number, edited_from_message_id, superseded_by_branch_id,
                       is_active, status, context_meta_json, created_at, updated_at
                FROM messages WHERE id = ?
                """,
                (msg_id,),
            )
            row = cursor.fetchone()

        data = _format_message_row(row)
        data["conversation_title"] = new_title
        return data

    @staticmethod
    def edit_user_message(
        conversation_id: str,
        message_id: int,
        new_content: str,
    ) -> Optional[Dict[str, Any]]:
        """
        Edit an earlier or latest user message while preserving conversation integrity:
        1. Preserves original branch records & marks edited + subsequent messages as `outdated`
           with `superseded_by_branch_id` pointing to the new revision branch.
        2. Creates a clean revision branch cloning ONLY valid messages strictly before `message_id`.
        3. Inserts the edited user prompt on the new branch and switches `active_branch_id` to it.
        """
        clean_content = (new_content or "").strip()
        if not clean_content:
            raise ValueError("Edited message content cannot be empty.")

        with get_db_cursor() as cursor:
            cursor.execute("SELECT id, title FROM conversations WHERE id = ?", (conversation_id,))
            conv = cursor.fetchone()
            if not conv:
                return None

            cursor.execute(
                """
                SELECT id, conversation_id, role, content, model_name, provider,
                       branch_id, parent_message_id, revision_number, context_meta_json, is_active
                FROM messages
                WHERE id = ? AND conversation_id = ? AND is_active = 1
                """,
                (message_id, conversation_id),
            )
            target = cursor.fetchone()
            if not target:
                return None
            if target["role"] != "user":
                raise ValueError("Only user prompts can be edited directly.")

            old_branch = target["branch_id"] or "main"
            _ensure_main_branch(cursor, conversation_id)

            cursor.execute(
                "SELECT COALESCE(MAX(revision_index), 1) AS max_rev FROM conversation_branches WHERE conversation_id = ?",
                (conversation_id,),
            )
            max_rev = int(cursor.fetchone()["max_rev"] or 1)
            next_rev = max_rev + 1
            new_branch_id = f"br_{uuid.uuid4().hex[:8]}"

            cursor.execute(
                """
                SELECT id, role, content, model_name, provider, tokens_per_second,
                       eval_count, status, context_meta_json, revision_number, created_at
                FROM messages
                WHERE conversation_id = ? AND branch_id = ? AND is_active = 1 AND id < ?
                ORDER BY id ASC
                """,
                (conversation_id, old_branch, message_id),
            )
            prefix_rows = cursor.fetchall()
            fork_point_id = int(prefix_rows[-1]["id"]) if prefix_rows else None

            cursor.execute(
                """
                INSERT INTO conversation_branches (
                    id, conversation_id, parent_branch_id, fork_point_message_id,
                    edit_root_message_id, label, revision_index
                ) VALUES (?, ?, ?, ?, ?, ?, ?)
                """,
                (
                    new_branch_id,
                    conversation_id,
                    old_branch,
                    fork_point_id,
                    message_id,
                    f"Revision {next_rev}",
                    next_rev,
                ),
            )

            # Clone clean ancestor context up to fork point into the new branch
            last_parent_id: Optional[int] = None
            for p in prefix_rows:
                cursor.execute(
                    """
                    INSERT INTO messages (
                        conversation_id, role, content, model_name, provider,
                        tokens_per_second, eval_count, branch_id, parent_message_id,
                        revision_number, status, context_meta_json
                    ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
                    """,
                    (
                        conversation_id,
                        p["role"],
                        p["content"],
                        p["model_name"],
                        p["provider"],
                        p["tokens_per_second"],
                        p["eval_count"],
                        new_branch_id,
                        last_parent_id,
                        int(p["revision_number"] or 1),
                        p["status"] or "completed",
                        p["context_meta_json"],
                    ),
                )
                last_parent_id = int(cursor.lastrowid)

            # Mark original message and all subsequent dependent messages on old branch as outdated
            cursor.execute(
                """
                UPDATE messages
                SET status = 'outdated',
                    superseded_by_branch_id = ?,
                    updated_at = CURRENT_TIMESTAMP
                WHERE conversation_id = ? AND branch_id = ? AND is_active = 1 AND id >= ?
                """,
                (new_branch_id, conversation_id, old_branch, message_id),
            )
            superseded_count = cursor.rowcount

            cursor.execute(
                """
                INSERT INTO messages (
                    conversation_id, role, content, model_name, provider,
                    branch_id, parent_message_id, revision_number,
                    edited_from_message_id, status, context_meta_json
                ) VALUES (?, 'user', ?, ?, ?, ?, ?, ?, ?, 'completed', ?)
                """,
                (
                    conversation_id,
                    clean_content,
                    target["model_name"],
                    target["provider"],
                    new_branch_id,
                    last_parent_id,
                    int(target["revision_number"] or 1) + 1,
                    message_id,
                    target["context_meta_json"],
                ),
            )
            edited_msg_id = int(cursor.lastrowid)

            # Update auto-derived title if editing the very first user message
            new_title = conv["title"]
            if not prefix_rows and (conv["title"] in ("New Chat", "New Conversation", "") or conv["title"] == _derive_auto_title(target["content"])):
                new_title = _derive_auto_title(clean_content)

            cursor.execute(
                """
                UPDATE conversations
                SET active_branch_id = ?,
                    title = ?,
                    updated_at = CURRENT_TIMESTAMP
                WHERE id = ?
                """,
                (new_branch_id, new_title, conversation_id),
            )

        detail = ConversationService.get_conversation(conversation_id, branch_id=new_branch_id)
        return {
            "conversation": detail,
            "new_branch_id": new_branch_id,
            "edited_message_id": edited_msg_id,
            "superseded_count": superseded_count,
        }

    @staticmethod
    def prepare_regenerate(
        conversation_id: str,
        message_id: int,
    ) -> Optional[Dict[str, Any]]:
        """
        Prepare clean regeneration of an AI response:
        - If regenerating the latest assistant response, invalidates (`is_active=0, status='superseded'`)
          that response so no stale duplicate remains.
        - If regenerating an earlier assistant response that has subsequent turns, creates a clean
          branch up to the preceding user turn and marks dependent turns on the prior branch `outdated`.
        """
        with get_db_cursor() as cursor:
            cursor.execute("SELECT id FROM conversations WHERE id = ?", (conversation_id,))
            if not cursor.fetchone():
                return None

            cursor.execute(
                """
                SELECT id, role, branch_id, revision_number
                FROM messages
                WHERE id = ? AND conversation_id = ? AND is_active = 1
                """,
                (message_id, conversation_id),
            )
            target = cursor.fetchone()
            if not target:
                return None

            branch_id = target["branch_id"] or "main"
            _ensure_main_branch(cursor, conversation_id)

            cutoff_id = int(target["id"]) if target["role"] == "assistant" else int(target["id"]) + 1
            cursor.execute(
                """
                SELECT COUNT(*) AS later_cnt FROM messages
                WHERE conversation_id = ? AND branch_id = ? AND is_active = 1 AND id > ?
                """,
                (conversation_id, branch_id, target["id"] if target["role"] == "assistant" else target["id"]),
            )
            has_later_after_assistant = (
                int(cursor.fetchone()["later_cnt"] or 0) > 0 if target["role"] == "assistant" else False
            )

            active_branch = branch_id
            if has_later_after_assistant:
                cursor.execute(
                    "SELECT COALESCE(MAX(revision_index), 1) AS max_rev FROM conversation_branches WHERE conversation_id = ?",
                    (conversation_id,),
                )
                next_rev = int(cursor.fetchone()["max_rev"] or 1) + 1
                new_branch_id = f"br_{uuid.uuid4().hex[:8]}"

                cursor.execute(
                    """
                    SELECT id, role, content, model_name, provider, tokens_per_second,
                           eval_count, status, context_meta_json, revision_number
                    FROM messages
                    WHERE conversation_id = ? AND branch_id = ? AND is_active = 1 AND id < ?
                    ORDER BY id ASC
                    """,
                    (conversation_id, branch_id, cutoff_id),
                )
                prefix_rows = cursor.fetchall()
                fork_point_id = int(prefix_rows[-1]["id"]) if prefix_rows else None

                cursor.execute(
                    """
                    INSERT INTO conversation_branches (
                        id, conversation_id, parent_branch_id, fork_point_message_id,
                        edit_root_message_id, label, revision_index
                    ) VALUES (?, ?, ?, ?, ?, ?, ?)
                    """,
                    (new_branch_id, conversation_id, branch_id, fork_point_id, message_id, f"Revision {next_rev}", next_rev),
                )
                last_parent_id: Optional[int] = None
                for p in prefix_rows:
                    cursor.execute(
                        """
                        INSERT INTO messages (
                            conversation_id, role, content, model_name, provider,
                            tokens_per_second, eval_count, branch_id, parent_message_id,
                            revision_number, status, context_meta_json
                        ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
                        """,
                        (
                            conversation_id,
                            p["role"],
                            p["content"],
                            p["model_name"],
                            p["provider"],
                            p["tokens_per_second"],
                            p["eval_count"],
                            new_branch_id,
                            last_parent_id,
                            int(p["revision_number"] or 1),
                            p["status"] or "completed",
                            p["context_meta_json"],
                        ),
                    )
                    last_parent_id = int(cursor.lastrowid)

                cursor.execute(
                    """
                    UPDATE messages
                    SET status = 'outdated',
                        superseded_by_branch_id = ?,
                        updated_at = CURRENT_TIMESTAMP
                    WHERE conversation_id = ? AND branch_id = ? AND is_active = 1 AND id >= ?
                    """,
                    (new_branch_id, conversation_id, branch_id, cutoff_id),
                )
                cursor.execute(
                    "UPDATE conversations SET active_branch_id = ?, updated_at = CURRENT_TIMESTAMP WHERE id = ?",
                    (new_branch_id, conversation_id),
                )
                active_branch = new_branch_id
            else:
                cursor.execute(
                    """
                    UPDATE messages
                    SET is_active = 0,
                        status = 'superseded',
                        updated_at = CURRENT_TIMESTAMP
                    WHERE conversation_id = ? AND branch_id = ? AND is_active = 1 AND id >= ?
                    """,
                    (conversation_id, branch_id, cutoff_id),
                )
                cursor.execute(
                    "UPDATE conversations SET updated_at = CURRENT_TIMESTAMP WHERE id = ?",
                    (conversation_id,),
                )

        detail = ConversationService.get_conversation(conversation_id, branch_id=active_branch)
        return {
            "conversation": detail,
            "active_branch_id": active_branch,
        }

    @staticmethod
    def delete_message(conversation_id: str, message_id: int) -> Optional[Dict[str, Any]]:
        with get_db_cursor() as cursor:
            cursor.execute(
                """
                UPDATE messages
                SET is_active = 0,
                    status = 'deleted',
                    updated_at = CURRENT_TIMESTAMP
                WHERE id = ? AND conversation_id = ? AND is_active = 1
                """,
                (message_id, conversation_id),
            )
            if cursor.rowcount == 0:
                return None
            cursor.execute(
                "UPDATE conversations SET updated_at = CURRENT_TIMESTAMP WHERE id = ?",
                (conversation_id,),
            )
        return ConversationService.get_conversation(conversation_id)

    @staticmethod
    def switch_branch(conversation_id: str, branch_id: str) -> Optional[Dict[str, Any]]:
        clean_branch = (branch_id or "").strip()
        if not clean_branch:
            return None
        with get_db_cursor() as cursor:
            cursor.execute("SELECT id FROM conversations WHERE id = ?", (conversation_id,))
            if not cursor.fetchone():
                return None
            _ensure_main_branch(cursor, conversation_id)
            cursor.execute(
                "SELECT id FROM conversation_branches WHERE conversation_id = ? AND id = ?",
                (conversation_id, clean_branch),
            )
            if not cursor.fetchone():
                return None
            cursor.execute(
                "UPDATE conversations SET active_branch_id = ?, updated_at = CURRENT_TIMESTAMP WHERE id = ?",
                (clean_branch, conversation_id),
            )
        return ConversationService.get_conversation(conversation_id, branch_id=clean_branch)

    @staticmethod
    def update_conversation(
        conversation_id: str,
        title: Optional[str] = None,
        archived: Optional[bool] = None,
    ) -> Optional[Dict[str, Any]]:
        with get_db_cursor() as cursor:
            cursor.execute("SELECT id FROM conversations WHERE id = ?", (conversation_id,))
            if not cursor.fetchone():
                return None

            updates: List[str] = []
            params: List[Any] = []
            if title is not None:
                clean = title.strip()
                if clean:
                    updates.append("title = ?")
                    params.append(clean)
            if archived is not None:
                updates.append("archived = ?")
                params.append(1 if archived else 0)

            if updates:
                updates.append("updated_at = CURRENT_TIMESTAMP")
                params.append(conversation_id)
                cursor.execute(
                    f"UPDATE conversations SET {', '.join(updates)} WHERE id = ?",
                    params,
                )

            cursor.execute(
                """
                SELECT id, title, project_id, model_name, archived, active_branch_id, created_at, updated_at
                FROM conversations WHERE id = ?
                """,
                (conversation_id,),
            )
            return dict(cursor.fetchone())

    @staticmethod
    def delete_conversation(conversation_id: str) -> bool:
        with get_db_cursor() as cursor:
            cursor.execute("DELETE FROM conversations WHERE id = ?", (conversation_id,))
            return cursor.rowcount > 0

    @staticmethod
    def search_conversations(query: str, limit: int = 25) -> List[Dict[str, Any]]:
        """
        Full-text search across active messages via SQLite FTS5 (`messages_fts`) plus title fallback.
        Returns deduplicated conversations ordered by best rank / recency.
        """
        safe_limit = max(1, min(limit, 100))
        fts_query = _build_fts_match_query(query)
        if not fts_query:
            return []

        results_by_conv: Dict[str, Dict[str, Any]] = {}

        with get_db_cursor() as cursor:
            cursor.execute(
                """
                SELECT
                    c.id AS conversation_id,
                    c.title AS title,
                    c.model_name AS model_name,
                    c.updated_at AS updated_at,
                    snippet(messages_fts, 0, '«', '»', '…', 14) AS snippet,
                    bm25(messages_fts) AS rank_score
                FROM messages_fts
                JOIN messages m ON m.id = messages_fts.rowid
                JOIN conversations c ON c.id = m.conversation_id
                WHERE messages_fts MATCH ? AND c.archived = 0 AND m.is_active = 1
                ORDER BY rank_score ASC, datetime(c.updated_at) DESC
                LIMIT ?
                """,
                (fts_query, safe_limit * 2),
            )
            for row in cursor.fetchall():
                cid = row["conversation_id"]
                if cid not in results_by_conv:
                    results_by_conv[cid] = {
                        "conversation_id": cid,
                        "title": row["title"],
                        "model_name": row["model_name"],
                        "updated_at": row["updated_at"],
                        "snippet": row["snippet"],
                        "match_source": "fts5",
                    }

            like_pattern = f"%{query.strip()}%"
            cursor.execute(
                """
                SELECT id AS conversation_id, title, model_name, updated_at
                FROM conversations
                WHERE archived = 0 AND title LIKE ?
                ORDER BY datetime(updated_at) DESC
                LIMIT ?
                """,
                (like_pattern, safe_limit),
            )
            for row in cursor.fetchall():
                cid = row["conversation_id"]
                if cid not in results_by_conv:
                    results_by_conv[cid] = {
                        "conversation_id": cid,
                        "title": row["title"],
                        "model_name": row["model_name"],
                        "updated_at": row["updated_at"],
                        "snippet": row["title"],
                        "match_source": "title",
                    }

        return list(results_by_conv.values())[:safe_limit]
