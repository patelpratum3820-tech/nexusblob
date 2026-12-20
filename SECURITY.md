# Security Policy

## Threat Model & Security Posture

NexusBlob is designed as an isolated, local-first desktop application. Its operational perimeter is confined to the local loopback interface (`127.0.0.1`).

### Core Security Guarantees

1. **Loopback Binding**:
   - The FastAPI backend binds exclusively to `127.0.0.1:8765` (or the allocated loopback port in Electron).
   - The local Ollama / embedded `llama-server` interfaces communicate exclusively over `127.0.0.1`.
   - Protected routes require the per-session `X-NEXUS-Token` header and loopback `Host` validation.

2. **No Silent Cloud Telemetry**:
   - NexusBlob transmits no analytics or background telemetry. Local inference runs entirely on your hardware.
   - External HTTPS requests occur only when explicitly initiated/approved by you (Permissioned Research, Approved Web Action Plans, or Free Online API queries).

3. **Process Integrity**:
   - NexusBlob tracks and terminates only its explicitly spawned child processes (`ProcessManager`).
   - External system services and independently launched background applications are never terminated by NexusBlob.

4. **Honest Security Posture**:
   - No local assistant or operating system is hacker-proof. Keep Windows, local model runtimes, and NexusBlob updated, and always verify URLs/paths inside approval cards before confirming.

## Reporting a Vulnerability

If you identify a security issue or boundary violation:
- Please open a private GitHub advisory or contact the project maintainer directly.
- Include reproduction steps and environment details.
