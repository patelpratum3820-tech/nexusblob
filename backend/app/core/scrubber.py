"""
Deterministic Memory Secret Scrubber (Safety Net, Not a Security Guarantee).

Detects common credential patterns (API keys, bearer tokens, JWTs, PEM private keys,
URLs with embedded passwords, and explicit secret assignments) before text is written
to SQLite memory. Never echoes or logs matched secrets in error messages.
"""
import re
from typing import List, Optional, Tuple


class SecretDetectedError(ValueError):
    """Raised when text matches a known secret or credential pattern."""

    def __init__(self, category: str):
        self.category = category
        super().__init__(
            f"Blocked by secret scrubber safety net: potential {category} detected. "
            "Credentials and private keys must not be saved into ordinary memory."
        )


_SECRET_RULES: List[Tuple[str, re.Pattern[str]]] = [
    ("private key block", re.compile(r"-----BEGIN (?:[A-Z0-9 ]+ )?PRIVATE KEY-----")),
    ("GitHub personal/OAuth token", re.compile(r"\b(?:ghp|gho|ghu|ghs|ghr)_[A-Za-z0-9]{20,}\b")),
    ("GitHub fine-grained token", re.compile(r"\bgithub_pat_[A-Za-z0-9_]{20,}\b")),
    ("OpenAI/Anthropic/Stripe API key", re.compile(r"\b(?:sk-(?:proj-|ant-|live-)|rk_live_)[A-Za-z0-9_-]{16,}\b")),
    ("secret API key (`sk-...`)", re.compile(r"\bsk-[A-Za-z0-9]{24,}\b")),
    ("AWS access key ID", re.compile(r"\b(?:AKIA|ASIA)[0-9A-Z]{16}\b")),
    ("Google API key", re.compile(r"\bAIza[0-9A-Za-z_-]{30,}\b")),
    ("Slack token", re.compile(r"\bxox[baprs]-[0-9A-Za-z-]{10,}\b")),
    ("JWT token", re.compile(r"\beyJ[A-Za-z0-9_-]{10,}\.eyJ[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{10,}\b")),
    ("Bearer authorization token", re.compile(r"\bBearer\s+[A-Za-z0-9._~+/=-]{20,}\b", re.IGNORECASE)),
    (
        "URL with embedded credentials",
        re.compile(r"\b(?:https?|postgres(?:ql)?|mysql|mongodb(?:\+srv)?|redis|amqp|ftp)://[^:\s/@]+:[^@\s]{4,}@[^\s/]+", re.IGNORECASE),
    ),
    (
        "explicit credential assignment",
        re.compile(
            r"\b(?:password|passwd|api_secret|client_secret|access_token|secret_key|app_password)\b"
            r"\s*[:=]\s*['\"]?[^\s'\"]{8,}['\"]?",
            re.IGNORECASE,
        ),
    ),
]


def scan_for_secret(text: Optional[str]) -> Optional[str]:
    """Return a safe secret category name if text matches a common secret pattern, else None."""
    if not text:
        return None
    for category, pattern in _SECRET_RULES:
        if pattern.search(text):
            return category
    return None


def assert_no_secrets(*fields: Optional[str]) -> None:
    """Validate that none of the provided memory fields contain recognizable secret patterns."""
    for field in fields:
        category = scan_for_secret(field)
        if category is not None:
            raise SecretDetectedError(category)


def redact_secrets(text: Optional[str]) -> str:
    """Redact recognizable secret patterns from log/timeline strings without storing raw credentials."""
    if not text:
        return ""
    cleaned = str(text)
    for category, pattern in _SECRET_RULES:
        cleaned = pattern.sub(f"[REDACTED:{category}]", cleaned)
    return cleaned
