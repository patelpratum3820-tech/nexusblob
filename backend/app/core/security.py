"""
Localhost API Security Middleware for NEXUS.

Enforces:
1. Host header allowlist (blocks DNS-rebinding attacks; allows 'testserver' only under NEXUS_TESTING=1).
2. Constant-time per-launch X-NEXUS-Token authentication across protected /api/* routes,
   failing closed to an ephemeral secrets.token_hex(32) token if NEXUS_SESSION_TOKEN is unset.
3. Custom X-NEXUS-Confirm: shutdown confirmation header on POST /api/system/shutdown.
4. Pure ASGI implementation (no BaseHTTPMiddleware response buffering) to preserve SSE streaming.
"""
import hmac
import json
import os
import secrets
from typing import Dict, Set
from app.core.config import DEFAULT_PORT

_EPHEMERAL_FALLBACK_TOKEN = secrets.token_hex(32)

PUBLIC_GET_PATHS: Set[str] = {"/", "/api/system/health"}
ALLOWED_CORS_ORIGINS = [
    "http://localhost:5173",
    "http://127.0.0.1:5173",
    "null",
]
ALLOWED_CORS_METHODS = ["GET", "POST", "PUT", "DELETE", "OPTIONS"]
ALLOWED_CORS_HEADERS = ["Content-Type", "X-NEXUS-Token", "X-NEXUS-Confirm"]


def get_expected_session_token() -> str:
    """Return configured per-launch session token or an internal fail-closed ephemeral token."""
    configured = os.environ.get("NEXUS_SESSION_TOKEN", "").strip()
    if configured:
        return configured
    return _EPHEMERAL_FALLBACK_TOKEN


def get_allowed_hosts() -> Set[str]:
    """Return allowed Host header values; 'testserver' is strictly gated behind NEXUS_TESTING=1."""
    hosts = {
        f"127.0.0.1:{DEFAULT_PORT}",
        f"localhost:{DEFAULT_PORT}",
    }
    env_port = os.environ.get("NEXUS_PORT", "").strip()
    if env_port.isdigit():
        p = int(env_port)
        if 1024 <= p <= 65535:
            hosts.add(f"127.0.0.1:{p}")
            hosts.add(f"localhost:{p}")
    if os.environ.get("NEXUS_TESTING", "").strip() == "1":
        hosts.add("testserver")
    return hosts


def _extract_headers(scope) -> Dict[str, str]:
    headers: Dict[str, str] = {}
    for raw_name, raw_val in scope.get("headers", []):
        name = raw_name.decode("latin-1").lower()
        val = raw_val.decode("latin-1")
        headers[name] = val
    return headers


async def _send_json_error(send, status_code: int, detail: str) -> None:
    body = json.dumps({"detail": detail}).encode("utf-8")
    await send(
        {
            "type": "http.response.start",
            "status": status_code,
            "headers": [
                (b"content-type", b"application/json"),
                (b"content-length", str(len(body)).encode("ascii")),
                (b"cache-control", b"no-store"),
            ],
        }
    )
    await send({"type": "http.response.body", "body": body})


class HostValidationMiddleware:
    """Outermost ASGI guard rejecting requests with non-local Host headers (DNS rebinding protection)."""

    def __init__(self, app):
        self.app = app

    async def __call__(self, scope, receive, send):
        if scope.get("type") not in ("http", "websocket"):
            await self.app(scope, receive, send)
            return

        headers = _extract_headers(scope)
        host = headers.get("host", "").strip().lower()
        if host not in get_allowed_hosts():
            if scope.get("type") == "http":
                await _send_json_error(send, 403, "Forbidden: invalid Host header.")
            else:
                await send({"type": "websocket.close", "code": 1008})
            return

        await self.app(scope, receive, send)


class SessionAuthMiddleware:
    """Innermost ASGI guard enforcing X-NEXUS-Token and shutdown confirmation headers."""

    def __init__(self, app):
        self.app = app

    async def __call__(self, scope, receive, send):
        if scope.get("type") != "http":
            await self.app(scope, receive, send)
            return

        method = scope.get("method", "GET").upper()
        path = scope.get("path", "")

        # Browser CORS preflights carry no custom auth headers; outer CORSMiddleware validates Origin.
        if method == "OPTIONS":
            await self.app(scope, receive, send)
            return

        # Minimal non-sensitive startup probe remains readable on GET / and GET /api/system/health.
        if method == "GET" and path in PUBLIC_GET_PATHS:
            await self.app(scope, receive, send)
            return

        headers = _extract_headers(scope)

        provided_token = headers.get("x-nexus-token", "")
        expected_token = get_expected_session_token()

        client_ip = (scope.get("client") or ("", 0))[0]
        if (
            os.environ.get("NEXUS_TESTING", "").strip() != "1"
            and client_ip not in ("127.0.0.1", "::1", "")
            and (path.startswith("/api/ai/setup/") or path.startswith("/api/ai/vision/"))
        ):
            await _send_json_error(
                send,
                403,
                "Forbidden: setup lifecycle and local vision routes are strictly restricted to localhost.",
            )
            return

        if not provided_token or not hmac.compare_digest(
            provided_token.encode("utf-8"),
            expected_token.encode("utf-8"),
        ):
            await _send_json_error(send, 401, "Unauthorized: valid X-NEXUS-Token required.")
            return

        if path == "/api/system/shutdown":
            confirm = headers.get("x-nexus-confirm", "")
            if not hmac.compare_digest(confirm.encode("utf-8"), b"shutdown"):
                await _send_json_error(
                    send,
                    403,
                    "Forbidden: explicit X-NEXUS-Confirm: shutdown header required.",
                )
                return

        await self.app(scope, receive, send)
