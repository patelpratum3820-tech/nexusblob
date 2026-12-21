"""
Multiple Free APIs Connector & Smart Online Tool Helpers for NEXUS.

Design guarantees:
- Built-in zero-key public APIs (Wikipedia, DuckDuckGo Instant Answer, Open-Meteo Weather,
  GitHub Repo Search, Hacker News Algolia) + optional user-configured free-tier API keys
  (YouTube Data API v3, GNews, Gemini Free Tier, Groq Free Tier).
- Keys are stored strictly in SQLite `system_settings` (never inside `memories`, never
  logged, and always masked when returned to the UI).
- Zero automatic/background calls: runs ONLY on explicit user tool execution or approved
  Action Plan execution.
"""
from datetime import datetime, timezone
import re
from typing import Any, Dict, List, Optional
from urllib.parse import quote_plus, urlparse

import httpx

from app.db.database import get_setting, set_setting

_YOUTUBE_ID_RE = re.compile(r'"videoId"\s*:\s*"([A-Za-z0-9_-]{11})"')
_YOUTUBE_WATCH_RE = re.compile(r"^https://www\.youtube\.com/watch\?v=[A-Za-z0-9_-]{11}$")
NO_MATCH_REPLY = "I'm not sure / couldn't find that."


def _build_source_card(url: str, title: str, excerpt: str) -> Dict[str, Any]:
    parsed = urlparse(url)
    return {
        "url": url,
        "domain": (parsed.hostname or "").lower() or "source",
        "title": title[:160],
        "excerpt": (excerpt or "")[:320],
        "fetched_at": datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
    }

FREE_API_KEY_SLOTS: Dict[str, Dict[str, str]] = {
    "youtube": {
        "setting_key": "free_api_youtube_key",
        "label": "YouTube Data API v3 (Free Quota)",
        "hint": "Resolves exact channel/video watch URLs for auto-play.",
    },
    "gnews": {
        "setting_key": "free_api_gnews_key",
        "label": "GNews Free Tier",
        "hint": "Live headline news articles (optional free key).",
    },
    "gemini": {
        "setting_key": "free_api_gemini_key",
        "label": "Google Gemini Free API",
        "hint": "Optional free cloud fallback key (user-triggered only).",
    },
    "groq": {
        "setting_key": "free_api_groq_key",
        "label": "Groq Free API",
        "hint": "Optional ultra-fast free cloud inference key.",
    },
}

BUILTIN_FREE_TOOLS: List[Dict[str, Any]] = [
    {"id": "wikipedia", "name": "Wikipedia Summary", "requires_key": False, "category": "knowledge"},
    {"id": "duckduckgo", "name": "DuckDuckGo Instant", "requires_key": False, "category": "web_answer"},
    {"id": "open_meteo", "name": "Open-Meteo Weather", "requires_key": False, "category": "weather"},
    {"id": "github_repos", "name": "GitHub Repo Search", "requires_key": False, "category": "tech_news"},
    {"id": "hackernews", "name": "Hacker News Search", "requires_key": False, "category": "tech_news"},
    {"id": "gnews", "name": "GNews Headlines", "requires_key": True, "key_slot": "gnews", "category": "news"},
]


def _mask_secret(raw: Optional[str]) -> Optional[str]:
    val = (raw or "").strip()
    if not val:
        return None
    if len(val) <= 6:
        return "••••"
    return f"••••{val[-4:]}"


def get_free_tools_catalog() -> Dict[str, Any]:
    key_status = []
    for slot, meta in FREE_API_KEY_SLOTS.items():
        saved = get_setting(meta["setting_key"])
        key_status.append({
            "slot": slot,
            "label": meta["label"],
            "hint": meta["hint"],
            "configured": bool(saved and saved.strip()),
            "masked": _mask_secret(saved),
        })
    return {
        "tools": BUILTIN_FREE_TOOLS,
        "key_slots": key_status,
    }


def save_free_api_key(slot: str, api_key: str) -> Dict[str, Any]:
    meta = FREE_API_KEY_SLOTS.get(slot)
    if not meta:
        raise ValueError(f"Unknown free API key slot '{slot}'.")
    clean = (api_key or "").strip()
    set_setting(meta["setting_key"], clean)
    return {
        "slot": slot,
        "configured": bool(clean),
        "masked": _mask_secret(clean),
    }


def resolve_youtube_play_url(query: str) -> str:
    """
    Resolve an HTTPS auto-play watch URL (`https://www.youtube.com/watch?v=...`)
    after explicit user Plan approval. Uses user's YouTube Data API v3 key if set,
    else safely parses public YouTube search results; falls back cleanly to search URL.
    """
    q = " ".join((query or "").strip().split())
    fallback_url = f"https://www.youtube.com/results?search_query={quote_plus(q)}"
    if not q:
        return "https://www.youtube.com"

    yt_key = (get_setting(FREE_API_KEY_SLOTS["youtube"]["setting_key"]) or "").strip()
    try:
        with httpx.Client(timeout=5.0, follow_redirects=True, trust_env=False) as client:
            if yt_key:
                resp = client.get(
                    "https://www.googleapis.com/youtube/v3/search",
                    params={
                        "part": "snippet",
                        "q": q,
                        "type": "video",
                        "maxResults": 1,
                        "key": yt_key,
                    },
                )
                if resp.status_code == 200:
                    items = resp.json().get("items") or []
                    if items:
                        vid = items[0].get("id", {}).get("videoId", "")
                        cand = f"https://www.youtube.com/watch?v={vid}"
                        if _YOUTUBE_WATCH_RE.match(cand):
                            return cand

            page = client.get(
                fallback_url,
                headers={"User-Agent": "Mozilla/5.0 NEXUS-LocalAssistant/1.0"},
            )
            if page.status_code == 200:
                m = _YOUTUBE_ID_RE.search(page.text[:250000])
                if m:
                    cand = f"https://www.youtube.com/watch?v={m.group(1)}"
                    if _YOUTUBE_WATCH_RE.match(cand):
                        return cand
    except Exception:
        pass
    return fallback_url


async def execute_free_tool_query(tool_id: str, query: str) -> Dict[str, Any]:
    """Run an explicit, user-triggered query against one of the allowlisted free HTTPS APIs."""
    q = " ".join((query or "").strip().split())
    if not q:
        raise ValueError("Query cannot be empty.")

    async with httpx.AsyncClient(timeout=8.0, follow_redirects=True, trust_env=False) as client:
        if tool_id == "wikipedia":
            slug = quote_plus(q.replace(" ", "_"))
            url = f"https://en.wikipedia.org/api/rest_v1/page/summary/{slug}"
            r = await client.get(url, headers={"User-Agent": "NEXUS-Personal-AI/1.0"})
            if r.status_code == 404:
                return {
                    "tool": "wikipedia",
                    "title": q,
                    "summary": NO_MATCH_REPLY,
                    "source_url": url,
                    "sources": [],
                }
            if r.status_code != 200:
                raise RuntimeError(f"Wikipedia returned HTTP {r.status_code} for '{q}'.")
            data = r.json()
            extract = (data.get("extract") or "").strip()
            page_url = data.get("content_urls", {}).get("desktop", {}).get("page") or url
            page_title = data.get("title") or q
            if not extract:
                return {
                    "tool": "wikipedia",
                    "title": page_title,
                    "summary": NO_MATCH_REPLY,
                    "source_url": page_url,
                    "sources": [],
                }
            return {
                "tool": "wikipedia",
                "title": page_title,
                "summary": extract,
                "source_url": page_url,
                "sources": [_build_source_card(page_url, page_title, extract)],
            }

        if tool_id == "duckduckgo":
            r = await client.get(
                "https://api.duckduckgo.com/",
                params={"q": q, "format": "json", "no_html": "1", "skip_disambig": "1"},
            )
            if r.status_code != 200:
                raise RuntimeError(f"DuckDuckGo returned HTTP {r.status_code}.")
            data = r.json()
            abstract = (data.get("AbstractText") or "").strip()
            topics = [
                t.get("Text", "")
                for t in (data.get("RelatedTopics") or [])[:4]
                if isinstance(t, dict) and t.get("Text")
            ]
            summary = abstract or ("\n• ".join(topics) if topics else NO_MATCH_REPLY)
            src_url = data.get("AbstractURL") or f"https://duckduckgo.com/?q={quote_plus(q)}"
            heading = data.get("Heading") or q
            sources = [_build_source_card(src_url, heading, summary)] if summary != NO_MATCH_REPLY else []
            return {
                "tool": "duckduckgo",
                "title": heading,
                "summary": summary,
                "source_url": src_url,
                "sources": sources,
            }

        if tool_id == "open_meteo":
            geo = await client.get(
                "https://geocoding-api.open-meteo.com/v1/search",
                params={"name": q, "count": 1, "language": "en", "format": "json"},
            )
            if geo.status_code != 200:
                raise RuntimeError(f"Geocoding returned HTTP {geo.status_code}.")
            places = geo.json().get("results") or []
            if not places:
                return {
                    "tool": "open_meteo",
                    "title": f"Weather in {q}",
                    "summary": NO_MATCH_REPLY,
                    "source_url": "https://open-meteo.com/",
                    "sources": [],
                }
            loc = places[0]
            w = await client.get(
                "https://api.open-meteo.com/v1/forecast",
                params={
                    "latitude": loc["latitude"],
                    "longitude": loc["longitude"],
                    "current": "temperature_2m,relative_humidity_2m,wind_speed_10m",
                },
            )
            if w.status_code != 200:
                raise RuntimeError(f"Open-Meteo returned HTTP {w.status_code}.")
            cur = w.json().get("current") or {}
            summary = (
                f"{loc.get('name')}, {loc.get('country', '')}: "
                f"{cur.get('temperature_2m')}°C, Humidity {cur.get('relative_humidity_2m')}%, "
                f"Wind {cur.get('wind_speed_10m')} km/h."
            )
            title = f"Weather in {loc.get('name')}"
            return {
                "tool": "open_meteo",
                "title": title,
                "summary": summary,
                "source_url": "https://open-meteo.com/",
                "sources": [_build_source_card("https://open-meteo.com/", title, summary)],
            }

        if tool_id == "github_repos":
            r = await client.get(
                "https://api.github.com/search/repositories",
                params={"q": q, "sort": "stars", "order": "desc", "per_page": 5},
                headers={"Accept": "application/vnd.github+json", "User-Agent": "NEXUS-Personal-AI/1.0"},
            )
            if r.status_code != 200:
                raise RuntimeError(f"GitHub search returned HTTP {r.status_code}.")
            items = r.json().get("items") or []
            lines = [
                f"• {it.get('full_name')} ({it.get('stargazers_count', 0)}★) — {(it.get('description') or '')[:90]}"
                for it in items[:5]
            ]
            sources = [
                _build_source_card(
                    it.get("html_url") or f"https://github.com/{it.get('full_name', '')}",
                    str(it.get("full_name") or "GitHub Repo"),
                    str(it.get("description") or f"{it.get('stargazers_count', 0)} stars"),
                )
                for it in items[:3]
            ]
            return {
                "tool": "github_repos",
                "title": f"Top GitHub Repos for '{q}'",
                "summary": "\n".join(lines) if lines else NO_MATCH_REPLY,
                "source_url": f"https://github.com/search?q={quote_plus(q)}",
                "sources": sources,
            }

        if tool_id == "hackernews":
            r = await client.get(
                "https://hn.algolia.com/api/v1/search",
                params={"query": q, "hitsPerPage": 5},
            )
            if r.status_code != 200:
                raise RuntimeError(f"Hacker News returned HTTP {r.status_code}.")
            hits = r.json().get("hits") or []
            lines = [
                f"• {h.get('title') or h.get('story_title') or 'Untitled'} ({h.get('points') or 0} pts)"
                for h in hits[:5]
            ]
            sources = [
                _build_source_card(
                    h.get("url") or f"https://news.ycombinator.com/item?id={h.get('objectID', '')}",
                    str(h.get("title") or h.get("story_title") or "HN Story"),
                    f"{h.get('points') or 0} points · {h.get('num_comments') or 0} comments",
                )
                for h in hits[:3]
            ]
            return {
                "tool": "hackernews",
                "title": f"Hacker News for '{q}'",
                "summary": "\n".join(lines) if lines else NO_MATCH_REPLY,
                "source_url": f"https://hn.algolia.com/?q={quote_plus(q)}",
                "sources": sources,
            }

        if tool_id == "gnews":
            gkey = (get_setting(FREE_API_KEY_SLOTS["gnews"]["setting_key"]) or "").strip()
            if not gkey:
                raise ValueError("GNews requires a free API key configured in Free API Keys first.")
            r = await client.get(
                "https://gnews.io/api/v4/search",
                params={"q": q, "lang": "en", "max": 5, "apikey": gkey},
            )
            if r.status_code != 200:
                raise RuntimeError(f"GNews returned HTTP {r.status_code}.")
            arts = r.json().get("articles") or []
            lines = [f"• {a.get('title')} — {a.get('source', {}).get('name', '')}" for a in arts[:5]]
            sources = [
                _build_source_card(
                    a.get("url") or "https://gnews.io/",
                    str(a.get("title") or "Article"),
                    str(a.get("description") or a.get("source", {}).get("name", "")),
                )
                for a in arts[:3]
            ]
            return {
                "tool": "gnews",
                "title": f"News for '{q}'",
                "summary": "\n".join(lines) if lines else NO_MATCH_REPLY,
                "source_url": arts[0].get("url") if arts else "https://gnews.io/",
                "sources": sources,
            }

    raise ValueError(f"Unsupported free tool '{tool_id}'.")
