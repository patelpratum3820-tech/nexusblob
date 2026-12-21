# About NexusBlob

NexusBlob is a local-first, open-source personal AI desktop workspace designed for ordinary Windows laptops (such as 16 GB RAM machines without a dedicated GPU).

- **Local-First Privacy:** Conversations, memory, notes, and activity logs live locally in SQLite on `127.0.0.1`, and AI inference runs locally through Ollama or standalone `llama-server`.
- **Safe Action Layer:** OS commands, folder actions, web plans, and file organization run through strict allowlists, confirmation cards, secret scrubbing, and bounded activity logs with undo where supported.
- **Hardware Safety Floor:** Built-in Win32 telemetry enforces CPU and minimum free RAM reserves so your laptop and other apps remain responsive.
