"""
Lightweight, zero-dependency, pure-in-memory document text extractor for NEXUSBlob.

Supports:
- .docx  (stdlib zipfile + xml.etree.ElementTree with zip-bomb read cap)
- .pdf   (stdlib zlib FlateDecode + BT..ET text operator extraction, honest scanned/empty detection)
- .txt / .md / common code & text files (UTF-8 decode)

Strict guarantees:
- Zero disk writes (pure io.BytesIO).
- Zero SQLite persistence.
- Bounded upload size (12 MB) and extracted character limit (40,000 chars).
"""
from __future__ import annotations

import io
import re
import zipfile
import zlib
from pathlib import Path
from typing import Any, Dict, List, Optional
import xml.etree.ElementTree as ET

MAX_UPLOAD_BYTES = 12 * 1024 * 1024
MAX_DOCX_XML_BYTES = 5 * 1024 * 1024
MAX_EXTRACTED_CHARS = 40_000
MAX_PDF_DECOMPRESSED_STREAM_BYTES = 2 * 1024 * 1024

TEXT_EXTENSIONS = {
    ".txt", ".md", ".markdown", ".csv", ".tsv", ".json", ".yaml", ".yml", ".toml",
    ".ini", ".cfg", ".log", ".xml", ".html", ".htm", ".css", ".js", ".ts", ".tsx",
    ".jsx", ".py", ".rs", ".go", ".java", ".c", ".cpp", ".h", ".hpp", ".cs", ".sql",
    ".sh", ".ps1",
}

_PDF_STREAM_RE = re.compile(rb"stream\r?\n(.*?)\r?\nendstream", re.DOTALL)
_PDF_BT_ET_RE = re.compile(rb"BT\b(.*?)ET\b", re.DOTALL)
_PDF_PAGE_RE = re.compile(rb"/Type\s*/Page(?![a-zA-Z])")
_PDF_ENCRYPT_RE = re.compile(rb"/Encrypt\b")


def _decode_pdf_literal_string(raw: bytes) -> str:
    """Decode a PDF literal string body (without outer parentheses) into text."""
    out = bytearray()
    i = 0
    n = len(raw)
    escapes = {
        ord("n"): ord("\n"),
        ord("r"): ord("\r"),
        ord("t"): ord("\t"),
        ord("b"): ord("\b"),
        ord("f"): ord("\f"),
        ord("("): ord("("),
        ord(")"): ord(")"),
        ord("\\"): ord("\\"),
    }
    while i < n:
        ch = raw[i]
        if ch == ord("\\") and i + 1 < n:
            nxt = raw[i + 1]
            if nxt in escapes:
                out.append(escapes[nxt])
                i += 2
                continue
            if nxt in (ord("\r"), ord("\n")):
                i += 2
                if nxt == ord("\r") and i < n and raw[i] == ord("\n"):
                    i += 1
                continue
            # Octal escape \ddd
            if ord("0") <= nxt <= ord("7"):
                oct_digits = raw[i + 1 : i + 4]
                m = re.match(rb"[0-7]{1,3}", oct_digits)
                if m:
                    val = int(m.group(0), 8) & 0xFF
                    out.append(val)
                    i += 1 + len(m.group(0))
                    continue
            out.append(nxt)
            i += 2
            continue
        out.append(ch)
        i += 1
    try:
        return out.decode("utf-8")
    except UnicodeDecodeError:
        return out.decode("latin-1", errors="replace")


def _extract_pdf_text_from_block(block: bytes) -> List[str]:
    """Extract text tokens from a single PDF BT...ET content block."""
    parts: List[str] = []
    # Match either literal string (...) followed by Tj/'/" or array [...] TJ
    i = 0
    n = len(block)
    while i < n:
        if block[i] == ord("("):
            # Parse balanced literal string
            start = i + 1
            depth = 1
            j = start
            while j < n and depth > 0:
                c = block[j]
                if c == ord("\\"):
                    j += 2
                    continue
                if c == ord("("):
                    depth += 1
                elif c == ord(")"):
                    depth -= 1
                j += 1
            if depth == 0:
                token = _decode_pdf_literal_string(block[start : j - 1])
                if token:
                    parts.append(token)
            i = j
            continue
        if block[i : i + 2] in (b"T*", b"Td", b"TD"):
            if parts and not parts[-1].endswith("\n"):
                parts.append("\n")
            i += 2
            continue
        i += 1
    return parts


def _extract_docx_bytes(raw_bytes: bytes, max_chars: int) -> Dict[str, Any]:
    if not zipfile.is_zipfile(io.BytesIO(raw_bytes)):
        return {
            "ok": False,
            "kind": "docx",
            "scanned_or_empty": False,
            "error": "This .docx file appears corrupted or is not a valid Word document.",
        }
    try:
        with zipfile.ZipFile(io.BytesIO(raw_bytes), "r") as zf:
            if "word/document.xml" not in zf.namelist():
                return {
                    "ok": False,
                    "kind": "docx",
                    "scanned_or_empty": False,
                    "error": "This .docx archive is missing word/document.xml.",
                }
            info = zf.getinfo("word/document.xml")
            if info.file_size > MAX_DOCX_XML_BYTES:
                return {
                    "ok": False,
                    "kind": "docx",
                    "scanned_or_empty": False,
                    "error": "This .docx document exceeds the safe in-memory XML size limit (5 MB).",
                }
            xml_bytes = zf.read("word/document.xml")
    except Exception as exc:
        return {
            "ok": False,
            "kind": "docx",
            "scanned_or_empty": False,
            "error": f"Could not read .docx archive: {exc}",
        }

    try:
        root = ET.fromstring(xml_bytes)
    except ET.ParseError as exc:
        return {
            "ok": False,
            "kind": "docx",
            "scanned_or_empty": False,
            "error": f"Could not parse .docx XML: {exc}",
        }

    ns = "{http://schemas.openxmlformats.org/wordprocessingml/2006/main}"
    paragraphs: List[str] = []
    for p in root.iter(f"{ns}p"):
        texts: List[str] = []
        for elem in p.iter():
            if elem.tag == f"{ns}t" and elem.text:
                texts.append(elem.text)
            elif elem.tag == f"{ns}tab":
                texts.append("\t")
            elif elem.tag == f"{ns}br":
                texts.append("\n")
        line = "".join(texts).strip()
        if line:
            paragraphs.append(line)

    full_text = "\n\n".join(paragraphs).strip()
    if not full_text:
        return {
            "ok": False,
            "kind": "docx",
            "scanned_or_empty": True,
            "page_count": None,
            "error": "This .docx file appears empty or contains only images with no selectable text.",
        }

    truncated = len(full_text) > max_chars
    clipped = full_text[:max_chars] if truncated else full_text
    # Rough page estimate (~2,200 chars/page)
    est_pages = max(1, (len(full_text) + 2199) // 2200)
    return {
        "ok": True,
        "kind": "docx",
        "text": clipped,
        "char_count": len(full_text),
        "returned_chars": len(clipped),
        "page_count": est_pages,
        "truncated": truncated,
        "scanned_or_empty": False,
    }


def _extract_pdf_bytes(raw_bytes: bytes, max_chars: int) -> Dict[str, Any]:
    if not raw_bytes.lstrip().startswith(b"%PDF-"):
        return {
            "ok": False,
            "kind": "pdf",
            "scanned_or_empty": False,
            "error": "This file does not appear to be a valid PDF document.",
        }
    if _PDF_ENCRYPT_RE.search(raw_bytes):
        return {
            "ok": False,
            "kind": "pdf",
            "scanned_or_empty": False,
            "error": "This PDF is password-protected/encrypted and cannot be read locally.",
        }

    page_count = max(1, len(_PDF_PAGE_RE.findall(raw_bytes)))
    chunks: List[str] = []
    total_chars = 0

    for m in _PDF_STREAM_RE.finditer(raw_bytes):
        if total_chars >= max_chars * 2:
            break
        raw_stream = m.group(1)
        data: Optional[bytes] = None
        # Try FlateDecode decompression first (most modern text PDFs).
        try:
            dec = zlib.decompressobj()
            candidate = dec.decompress(raw_stream, MAX_PDF_DECOMPRESSED_STREAM_BYTES)
            if candidate:
                data = candidate
        except zlib.error:
            data = raw_stream

        if not data or b"BT" not in data:
            continue

        for bt in _PDF_BT_ET_RE.finditer(data):
            tokens = _extract_pdf_text_from_block(bt.group(1))
            if not tokens:
                continue
            joined = " ".join(t.strip() for t in tokens if t.strip()).strip()
            if joined:
                chunks.append(joined)
                total_chars += len(joined) + 1
                if total_chars >= max_chars * 2:
                    break

    full_text = "\n".join(chunks)
    full_text = re.sub(r"[ \t]{2,}", " ", full_text)
    full_text = re.sub(r"\n{3,}", "\n\n", full_text).strip()

    # Check that we actually extracted readable alphanumeric text (not binary noise).
    alnum_count = sum(1 for ch in full_text if ch.isalnum())
    if not full_text or alnum_count < 3:
        return {
            "ok": False,
            "kind": "pdf",
            "page_count": page_count,
            "scanned_or_empty": True,
            "error": "This PDF appears scanned or contains no extractable text. Try OCR or export it as .txt/.md.",
        }

    truncated = len(full_text) > max_chars
    clipped = full_text[:max_chars] if truncated else full_text
    return {
        "ok": True,
        "kind": "pdf",
        "text": clipped,
        "char_count": len(full_text),
        "returned_chars": len(clipped),
        "page_count": page_count,
        "truncated": truncated,
        "scanned_or_empty": False,
    }


def extract_document_text(
    filename: str,
    raw_bytes: bytes,
    max_chars: int = MAX_EXTRACTED_CHARS,
) -> Dict[str, Any]:
    clean_name = Path(filename or "document").name
    ext = Path(clean_name).suffix.lower()
    if len(raw_bytes) > MAX_UPLOAD_BYTES:
        return {
            "ok": False,
            "filename": clean_name,
            "kind": ext.lstrip(".") or "unknown",
            "scanned_or_empty": False,
            "error": f"File exceeds the 12 MB safe in-memory limit ({len(raw_bytes) / (1024 * 1024):.1f} MB).",
        }
    if ext == ".docx":
        res = _extract_docx_bytes(raw_bytes, max_chars)
        res["filename"] = clean_name
        return res
    if ext == ".pdf":
        res = _extract_pdf_bytes(raw_bytes, max_chars)
        res["filename"] = clean_name
        return res
    if ext in TEXT_EXTENSIONS or b"\x00" not in raw_bytes[:4096]:
        text = raw_bytes.decode("utf-8", errors="replace").strip()
        if not text:
            return {
                "ok": False,
                "filename": clean_name,
                "kind": "text",
                "scanned_or_empty": True,
                "error": "This file is empty.",
            }
        truncated = len(text) > max_chars
        clipped = text[:max_chars] if truncated else text
        return {
            "ok": True,
            "filename": clean_name,
            "kind": "text",
            "text": clipped,
            "char_count": len(text),
            "returned_chars": len(clipped),
            "page_count": None,
            "truncated": truncated,
            "scanned_or_empty": False,
        }
    return {
        "ok": False,
        "filename": clean_name,
        "kind": ext.lstrip(".") or "binary",
        "scanned_or_empty": False,
        "error": f"Unsupported binary format '{ext}'. Supported: .pdf, .docx, .txt, .md, and code files.",
    }
