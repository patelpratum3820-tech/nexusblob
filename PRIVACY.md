# NexusBlob Privacy Policy

NexusBlob is built as a local-first AI desktop workspace for Windows. This document states only what the current codebase actually does.

## 1. Data Stored Locally on Your PC
- Conversations, FTS5 search indexes, saved memory items, notes/reminders, research audit logs, task assignments, benchmark scores, and action/undo logs are stored locally inside `backend/data/nexus.db` (SQLite WAL).
- Pre-migration database backups are stored locally inside `backend/data/backups/`.
- No analytics, telemetry, crash reports, or conversation histories are uploaded to NexusBlob authors or any central cloud server.

## 2. Local AI Inference & Voice
- Chat, embeddings (`nomic-embed-text`), speech-to-text (`faster-whisper`), and text-to-speech (`SAPI5`) execute locally on `127.0.0.1` via local Ollama or embedded `llama-server`.
- Microphone capture for Push-to-Talk (`Alt+Shift+V` or Mic click) runs only while you trigger it; temporary audio buffers are deleted after transcription.

## 3. When Data Leaves Your PC
Nothing leaves your PC unless **you explicitly initiate or approve it**:
- **Permissioned Web Actions / Research:** Opening an `https://` URL, running a web search plan, or fetching a research page requires your explicit trigger/approval in a visible Plan or Research card.
- **Free Online APIs / Optional BYO Keys:** Zero-key tools (Wikipedia, DuckDuckGo, Open-Meteo, GitHub, Hacker News) and any optional API keys you enter (YouTube Data v3, GNews, Gemini, Groq) send only the specific query you run.

## 4. Safety Boundaries & Honest Limitations
- Every memory write and UI-tree inspection passes through `backend/app/core/scrubber.py` to block/redact common API key, token, and private key patterns. This is a **safety net, not a guarantee** — never intentionally store passwords or sensitive credentials in chat or memory.
- Untrusted text from web pages, attached files, or model outputs cannot trigger OS actions.
- No software is 100% immune to compromise: keep Windows, Ollama, Python/Node dependencies, and NexusBlob updated, and review every approval prompt before confirming.
