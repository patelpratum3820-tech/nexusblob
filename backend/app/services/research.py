"""
Permission-Gated Legal & Technical Research Service for NEXUS.

Design guarantees:
1. Two-step explicit permission: creating a request NEVER opens a network socket.
   Outbound HTTPS fetch executes ONLY after explicit user approval (`approved=True`).
2. Strict SSRF & scheme protection: HTTPS only; loopback, RFC1918 private networks,
   link-local metadata IPs (169.254.0.0/16), and `.local`/`.internal` hosts are blocked.
3. Read-only HTML extraction via stdlib HTMLParser; never renders scripts or bypasses gates.
4. Visible audit trail in SQLite (`research_requests`) + mandatory legal disclaimer.
"""
from datetime import datetime, timezone
from html.parser import HTMLParser
import ipaddress
import json
import re
import socket
from typing import Any, Dict, List, Optional
from urllib.parse import urlparse
import uuid
import httpx

from app.db.database import get_db_cursor
from app.services.ai.factory import AIProviderFactory

LEGAL_DISCLAIMER = (
    "Informational research summary only — not legal advice. "
    "Verify primary statutes, regulations, or counsel before acting."
)
TECH_DISCLAIMER = "Informational summary from cited source URL; verify before applying changes."

MAX_RESPONSE_BYTES = 262144  # 256 KB safe text extraction ceiling
MAX_EXCERPT_CHARS = 5000
NO_MATCH_REPLY = "I'm not sure / couldn't find that."

_TOPIC_STOPWORDS = {
    "the", "and", "for", "with", "about", "what", "when", "where", "which", "who",
    "whom", "whose", "why", "how", "from", "into", "onto", "that", "this", "these",
    "those", "are", "was", "were", "can", "could", "would", "should", "does", "did",
    "has", "have", "had", "explain", "check", "find", "show", "tell", "give",
}


def extract_topic_keywords(topic: str) -> List[str]:
    """Extract normalized search keywords from a research topic."""
    tokens = re.findall(r"[A-Za-z0-9]{2,}", topic or "")
    out: List[str] = []
    for tok in tokens:
        low = tok.lower()
        if low in _TOPIC_STOPWORDS:
            continue
        if len(low) >= 3 or tok.isupper() or tok.isdigit():
            if low not in out:
                out.append(low)
    return out


def select_grounded_excerpts(topic: str, retrieved_text: str, max_passages: int = 8) -> List[str]:
    """
    Select only sentences/lines from retrieved text that match the topic keywords.
    Returns empty list when retrieved text has no matching content for substantive keywords.
    """
    raw_lines = [ln.strip() for ln in (retrieved_text or "").splitlines() if ln.strip()]
    if not raw_lines:
        return []

    keywords = extract_topic_keywords(topic)
    if not keywords:
        return raw_lines[:max_passages]

    scored: List[tuple[int, int, str]] = []
    for idx, line in enumerate(raw_lines):
        low = line.lower()
        hits = 0
        for kw in keywords:
            if kw in low:
                hits += 1
        if hits > 0:
            scored.append((hits, -idx, line))

    if not scored:
        return []

    scored.sort(reverse=True)
    # Preserve original reading order among top matching passages
    chosen = scored[:max_passages]
    chosen.sort(key=lambda item: -item[1])
    return [item[2] for item in chosen]


class _ReadableTextExtractor(HTMLParser):
    """Extracts visible paragraph/heading text while ignoring script/style blocks."""

    def __init__(self) -> None:
        super().__init__()
        self._skip_depth = 0
        self._chunks: List[str] = []
        self.title: str = ""
        self._in_title = False

    def handle_starttag(self, tag: str, attrs: Any) -> None:
        low = tag.lower()
        if low in ("script", "style", "noscript", "svg"):
            self._skip_depth += 1
        elif low == "title":
            self._in_title = True

    def handle_endtag(self, tag: str) -> None:
        low = tag.lower()
        if low in ("script", "style", "noscript", "svg") and self._skip_depth > 0:
            self._skip_depth -= 1
        elif low == "title":
            self._in_title = False
        elif low in ("p", "h1", "h2", "h3", "li", "br", "tr", "div"):
            self._chunks.append("\n")

    def handle_data(self, data: str) -> None:
        if self._skip_depth > 0:
            return
        cleaned = " ".join(data.split())
        if not cleaned:
            return
        if self._in_title and not self.title:
            self.title = cleaned
        self._chunks.append(cleaned + " ")

    def get_text(self) -> str:
        joined = "".join(self._chunks)
        lines = [line.strip() for line in joined.splitlines() if line.strip()]
        return "\n".join(lines)


def _is_forbidden_ip(ip_obj: ipaddress._BaseAddress) -> bool:
    return (
        ip_obj.is_private
        or ip_obj.is_loopback
        or ip_obj.is_link_local
        or ip_obj.is_multicast
        or ip_obj.is_reserved
        or ip_obj.is_unspecified
    )


def validate_public_research_url(raw_url: str, resolve_dns: bool = True) -> str:
    """Validate that `raw_url` uses HTTPS and resolves only to public global IPs."""
    url = (raw_url or "").strip()
    parsed = urlparse(url)
    if parsed.scheme.lower() != "https":
        raise ValueError("Only HTTPS public URLs are allowed for permissioned research.")

    host = (parsed.hostname or "").strip().lower()
    if not host:
        raise ValueError("Target URL must include a valid hostname.")

    if host in ("localhost", "localhost.localdomain") or host.endswith((".local", ".internal", ".localhost")):
        raise ValueError(f"Blocked internal/local hostname '{host}'.")

    # Reject literal private/loopback IPs immediately
    try:
        ip_lit = ipaddress.ip_address(host)
        if _is_forbidden_ip(ip_lit):
            raise ValueError(f"Blocked private or loopback IP address '{host}'.")
        return host
    except ValueError as exc:
        if "Blocked private" in str(exc):
            raise

    if resolve_dns:
        try:
            infos = socket.getaddrinfo(host, 443, type=socket.SOCK_STREAM)
        except socket.gaierror as exc:
            raise ValueError(f"Could not resolve hostname '{host}': {exc}") from exc

        for info in infos:
            addr = info[4][0]
            try:
                ip_obj = ipaddress.ip_address(addr.split("%")[0])
            except ValueError:
                continue
            if _is_forbidden_ip(ip_obj):
                raise ValueError(f"Hostname '{host}' resolves to blocked non-public IP '{ip_obj}'.")

    return host


def _row_to_dict(row: Any) -> Dict[str, Any]:
    d = dict(row)
    try:
        d["sources"] = json.loads(d.pop("sources_json", "[]") or "[]")
    except Exception:
        d["sources"] = []
    return d


class PermissionedResearchService:
    @staticmethod
    def list_requests(limit: int = 40) -> List[Dict[str, Any]]:
        safe_limit = max(1, min(limit, 100))
        with get_db_cursor() as cursor:
            cursor.execute(
                """
                SELECT id, topic, target_url, target_domain, mode, permission_status,
                       approved_at, summary, sources_json, disclaimer, created_at, updated_at
                FROM research_requests
                ORDER BY datetime(updated_at) DESC, rowid DESC
                LIMIT ?
                """,
                (safe_limit,),
            )
            return [_row_to_dict(r) for r in cursor.fetchall()]

    @staticmethod
    def stage_request(
        topic: str,
        target_url: str,
        mode: str = "legal_research",
        resolve_dns: bool = False,
    ) -> Dict[str, Any]:
        """Stage a pending research request WITHOUT making any network request."""
        if mode not in ("legal_research", "tech_research"):
            raise ValueError("Mode must be 'legal_research' or 'tech_research'.")
        clean_topic = (topic or "").strip()
        if not clean_topic:
            raise ValueError("Research topic is required.")

        domain = validate_public_research_url(target_url, resolve_dns=resolve_dns)
        req_id = f"res_{uuid.uuid4().hex[:12]}"
        disclaimer = LEGAL_DISCLAIMER if mode == "legal_research" else TECH_DISCLAIMER

        with get_db_cursor() as cursor:
            cursor.execute(
                """
                INSERT INTO research_requests (
                    id, topic, target_url, target_domain, mode, permission_status, disclaimer
                ) VALUES (?, ?, ?, ?, ?, 'pending', ?)
                """,
                (req_id, clean_topic, target_url.strip(), domain, mode, disclaimer),
            )
            cursor.execute(
                """
                SELECT id, topic, target_url, target_domain, mode, permission_status,
                       approved_at, summary, sources_json, disclaimer, created_at, updated_at
                FROM research_requests WHERE id = ?
                """,
                (req_id,),
            )
            return _row_to_dict(cursor.fetchone())

    @staticmethod
    def deny_request(request_id: str) -> Optional[Dict[str, Any]]:
        with get_db_cursor() as cursor:
            cursor.execute("SELECT id FROM research_requests WHERE id = ?", (request_id,))
            if not cursor.fetchone():
                return None
            cursor.execute(
                """
                UPDATE research_requests
                SET permission_status = 'denied',
                    summary = 'Denied by user before network access.',
                    updated_at = CURRENT_TIMESTAMP
                WHERE id = ?
                """,
                (request_id,),
            )
            cursor.execute(
                """
                SELECT id, topic, target_url, target_domain, mode, permission_status,
                       approved_at, summary, sources_json, disclaimer, created_at, updated_at
                FROM research_requests WHERE id = ?
                """,
                (request_id,),
            )
            return _row_to_dict(cursor.fetchone())

    @staticmethod
    async def approve_and_execute(
        request_id: str,
        approved: bool,
        use_ai_summary: bool = True,
        resolve_dns: bool = True,
    ) -> Optional[Dict[str, Any]]:
        if not approved:
            raise PermissionError("Explicit user permission (`approved=true`) is required before fetching.")

        with get_db_cursor() as cursor:
            cursor.execute(
                """
                SELECT id, topic, target_url, target_domain, mode, permission_status, disclaimer
                FROM research_requests WHERE id = ?
                """,
                (request_id,),
            )
            row = cursor.fetchone()
            if not row:
                return None
            req = dict(row)

        if req["permission_status"] == "denied":
            raise PermissionError("Denied research requests cannot be executed.")

        # Re-validate URL + DNS against SSRF right at fetch time
        validate_public_research_url(req["target_url"], resolve_dns=resolve_dns)
        now_iso = datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")

        with get_db_cursor() as cursor:
            cursor.execute(
                """
                UPDATE research_requests
                SET permission_status = 'approved',
                    approved_at = ?,
                    updated_at = CURRENT_TIMESTAMP
                WHERE id = ?
                """,
                (now_iso, request_id),
            )

        try:
            async with httpx.AsyncClient(
                timeout=httpx.Timeout(connect=5.0, read=10.0, write=5.0, pool=5.0),
                follow_redirects=False,
                trust_env=False,
                headers={"User-Agent": "NEXUS-LocalResearch/1.0 (Read-Only)"},
            ) as client:
                resp = await client.get(req["target_url"])

            if resp.status_code >= 300:
                raise RuntimeError(f"Source returned HTTP {resp.status_code} (redirects disabled for SSRF safety).")

            raw_bytes = resp.content[:MAX_RESPONSE_BYTES]
            content_type = (resp.headers.get("content-type") or "").lower()
            raw_text = raw_bytes.decode("utf-8", errors="replace")

            page_title = req["target_domain"]
            if "html" in content_type or "<html" in raw_text[:400].lower():
                parser = _ReadableTextExtractor()
                parser.feed(raw_text)
                extracted = parser.get_text()[:MAX_EXCERPT_CHARS]
                if parser.title:
                    page_title = parser.title
            else:
                extracted = raw_text[:MAX_EXCERPT_CHARS]

            extracted_raw = extracted.strip()
            matched_passages = select_grounded_excerpts(req["topic"], extracted_raw)
            has_match = bool(extracted_raw and matched_passages)

            if not has_match:
                summary_text = NO_MATCH_REPLY
                source_excerpt = "No matching passages found for this topic in the retrieved text."
            else:
                grounded_context = "\n".join(matched_passages)[:3000]
                summary_text = "\n".join(matched_passages)[:1500]
                source_excerpt = matched_passages[0][:360]

                if use_ai_summary:
                    factory = AIProviderFactory.get_instance()
                    provider = await factory.get_active_provider()
                    if not factory.coordinator.is_locked:
                        try:
                            ai_res = await provider.generate_response(
                                messages=[
                                    {
                                        "role": "user",
                                        "content": (
                                            f"Topic: {req['topic']}\n"
                                            f"Source URL: {req['target_url']}\n"
                                            "Answer ONLY from the retrieved passages below. "
                                            "Do not invent facts or citations. "
                                            f"If the passages do not answer the topic, reply strictly: {NO_MATCH_REPLY}\n\n"
                                            f"{grounded_context}"
                                        ),
                                    }
                                ],
                                max_tokens=256,
                            )
                            candidate_reply = (ai_res.get("reply") or "").strip()
                            if candidate_reply:
                                summary_text = candidate_reply
                        except Exception:
                            pass

            sources = [
                {
                    "url": req["target_url"],
                    "domain": req["target_domain"],
                    "title": page_title,
                    "excerpt": source_excerpt,
                    "matched_passages": len(matched_passages),
                    "fetched_at": now_iso,
                    "bytes_read": len(raw_bytes),
                }
            ]

            with get_db_cursor() as cursor:
                cursor.execute(
                    """
                    UPDATE research_requests
                    SET permission_status = 'completed',
                        summary = ?,
                        sources_json = ?,
                        updated_at = CURRENT_TIMESTAMP
                    WHERE id = ?
                    """,
                    (summary_text, json.dumps(sources), request_id),
                )
        except Exception as exc:
            with get_db_cursor() as cursor:
                cursor.execute(
                    """
                    UPDATE research_requests
                    SET permission_status = 'failed',
                        summary = ?,
                        updated_at = CURRENT_TIMESTAMP
                    WHERE id = ?
                    """,
                    (f"Fetch failed safely: {exc}", request_id),
                )

        with get_db_cursor() as cursor:
            cursor.execute(
                """
                SELECT id, topic, target_url, target_domain, mode, permission_status,
                       approved_at, summary, sources_json, disclaimer, created_at, updated_at
                FROM research_requests WHERE id = ?
                """,
                (request_id,),
            )
            return _row_to_dict(cursor.fetchone())

    @staticmethod
    def delete_request(request_id: str) -> bool:
        with get_db_cursor() as cursor:
            cursor.execute("DELETE FROM research_requests WHERE id = ?", (request_id,))
            return cursor.rowcount > 0
