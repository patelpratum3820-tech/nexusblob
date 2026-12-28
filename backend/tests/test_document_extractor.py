"""Tests for zero-dependency, pure-in-memory .pdf / .docx / .txt extractor."""
import io
import unittest
import zipfile
import zlib

from app.services.document_extractor import MAX_UPLOAD_BYTES, extract_document_text


def _make_docx(paragraphs):
    buf = io.BytesIO()
    body = "".join(
        f'<w:p><w:r><w:t>{text}</w:t></w:r></w:p>' for text in paragraphs
    )
    xml = (
        '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>'
        '<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">'
        f'<w:body>{body}</w:body></w:document>'
    )
    with zipfile.ZipFile(buf, "w", zipfile.ZIP_DEFLATED) as zf:
        zf.writestr("word/document.xml", xml.encode("utf-8"))
    return buf.getvalue()


def _make_pdf(text: str, compressed: bool = True) -> bytes:
    content = f"BT /F1 12 Tf 72 720 Td ({text}) Tj ET".encode("latin-1")
    stream_body = zlib.compress(content) if compressed else content
    return (
        b"%PDF-1.4\n"
        b"1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj\n"
        b"2 0 obj << /Type /Pages /Kids [3 0 R] /Count 1 >> endobj\n"
        b"3 0 obj << /Type /Page /Parent 2 0 R >> endobj\n"
        b"4 0 obj << /Length " + str(len(stream_body)).encode() + b" >>\n"
        b"stream\n" + stream_body + b"\nendstream\nendobj\n"
        b"%%EOF"
    )


class TestDocumentExtractor(unittest.TestCase):
    def test_docx_extracts_paragraphs_in_memory(self):
        raw = _make_docx(["Hello NexusBlob", "Second paragraph for summary."])
        res = extract_document_text("notes.docx", raw)
        self.assertTrue(res["ok"])
        self.assertEqual(res["kind"], "docx")
        self.assertIn("Hello NexusBlob", res["text"])
        self.assertIn("Second paragraph for summary.", res["text"])
        self.assertGreaterEqual(res["page_count"], 1)

    def test_pdf_flate_and_plain_extract_text(self):
        for comp in (True, False):
            raw = _make_pdf("Quarterly Revenue Report 2026", compressed=comp)
            res = extract_document_text("report.pdf", raw)
            self.assertTrue(res["ok"], f"Failed compressed={comp}: {res}")
            self.assertEqual(res["kind"], "pdf")
            self.assertIn("Quarterly Revenue Report 2026", res["text"])
            self.assertEqual(res["page_count"], 1)

    def test_scanned_or_empty_pdf_reports_honestly(self):
        empty_pdf = (
            b"%PDF-1.4\n"
            b"1 0 obj << /Type /Page >> endobj\n"
            b"%%EOF"
        )
        res = extract_document_text("scan.pdf", empty_pdf)
        self.assertFalse(res["ok"])
        self.assertTrue(res["scanned_or_empty"])

    def test_corrupted_docx_fails_cleanly(self):
        res = extract_document_text("broken.docx", b"not a zip file")
        self.assertFalse(res["ok"])
        self.assertIn("corrupted", res["error"].lower())

    def test_oversized_upload_is_rejected(self):
        res = extract_document_text("huge.txt", b"a" * (MAX_UPLOAD_BYTES + 1))
        self.assertFalse(res["ok"])
        self.assertIn("12 MB", res["error"])

    def test_plain_text_truncation_flag(self):
        res = extract_document_text("long.md", b"x" * 100, max_chars=40)
        self.assertTrue(res["ok"])
        self.assertTrue(res["truncated"])
        self.assertEqual(len(res["text"]), 40)
        self.assertEqual(res["char_count"], 100)


if __name__ == "__main__":
    unittest.main()
