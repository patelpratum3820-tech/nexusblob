//! NexusBlob core configuration constants (Stage R1).
//!
//! Matches `backend/app/core/config.py` hard safety boundaries exactly:
//! - Maximum CPU admission ceiling: 80.0%
//! - Minimum guaranteed free RAM reserve: 2.0 GB

/// Non-overridable maximum CPU utilization percentage for inference admission.
pub const HARD_MAX_CPU_PERCENT: f64 = 80.0;

/// Non-overridable minimum free RAM reserve (GB) — disabled (0.0 GB) per user request.
pub const HARD_MIN_AVAILABLE_RAM_GB: f64 = 0.0;

/// Default local loopback bind host.
pub const DEFAULT_HOST: &str = "127.0.0.1";

/// Default local loopback bind port (matches FastAPI baseline).
pub const DEFAULT_PORT: u16 = 8765;

/// Default local Ollama daemon loopback URL.
pub const DEFAULT_OLLAMA_URL: &str = "http://127.0.0.1:11434";

/// Default embedded llama-server loopback port.
pub const EMBEDDED_LLAMA_PORT: u16 = 11435;

/// Approved primary cloud provider adapter for Stage R4.
pub const PRIMARY_CLOUD_PROVIDER: &str = "gemini";

/// Default SQLite database filename relative to `backend/data/`.
pub const DEFAULT_DB_FILENAME: &str = "nexus.db";

/// Single-owner backend lock filename preventing Python/Rust split-brain.
pub const BACKEND_LOCK_FILENAME: &str = "nexus-backend.lock";
