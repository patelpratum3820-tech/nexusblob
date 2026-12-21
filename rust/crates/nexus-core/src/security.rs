//! Localhost API security helpers & single-owner backend lockfile (Stage R1).
//!
//! Mirrors `backend/app/core/security.py`:
//! - Allowed `Host` header validation (DNS rebinding defense).
//! - Constant-time per-launch `X-NEXUS-Token` comparison with fail-closed ephemeral fallback.
//! - Explicit `X-NEXUS-Confirm: shutdown` check for shutdown endpoint.
//! - OS-level lockfile (`nexus-backend.lock`) preventing Python/Rust split-brain.

use rand::RngCore;
use std::collections::HashSet;
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use subtle::ConstantTimeEq;

use crate::config::DEFAULT_PORT;

/// Public GET paths allowed without `X-NEXUS-Token` (matches Python baseline).
pub const PUBLIC_GET_PATHS: &[&str] = &["/", "/api/system/health", "/remote"];

/// CORS origin allowlist matching `backend/app/core/security.py`.
pub const ALLOWED_CORS_ORIGINS: &[&str] = &[
    "http://localhost:5173",
    "http://127.0.0.1:5173",
    "null",
];

/// Generate a cryptographically random 64-hex-char ephemeral fallback token.
pub fn generate_ephemeral_token() -> String {
    let mut bytes = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut bytes);
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Constant-time comparison for session and device tokens.
pub fn constant_time_token_eq(provided: &str, expected: &str) -> bool {
    if provided.is_empty() || expected.is_empty() {
        return false;
    }
    let a = provided.as_bytes();
    let b = expected.as_bytes();
    if a.len() != b.len() {
        return false;
    }
    a.ct_eq(b).into()
}

/// Build the allowed `Host` header set for DNS-rebinding protection.
pub fn allowed_hosts(port: u16, testing_enabled: bool, tailscale_ip: Option<&str>) -> HashSet<String> {
    let mut hosts = HashSet::new();
    hosts.insert(format!("127.0.0.1:{DEFAULT_PORT}"));
    hosts.insert(format!("localhost:{DEFAULT_PORT}"));
    hosts.insert(format!("127.0.0.1:{port}"));
    hosts.insert(format!("localhost:{port}"));
    if testing_enabled {
        hosts.insert("testserver".to_string());
    }
    if let Some(ip) = tailscale_ip.map(str::trim).filter(|s| !s.is_empty()) {
        hosts.insert(ip.to_string());
        hosts.insert(format!("{ip}:{DEFAULT_PORT}"));
        hosts.insert(format!("{ip}:{port}"));
    }
    hosts
}

/// Check whether a `Host` header value is allowed.
pub fn is_host_allowed(host: &str, allowed: &HashSet<String>) -> bool {
    allowed.contains(&host.trim().to_ascii_lowercase())
}

/// Check whether a GET path is public without session auth.
pub fn is_public_get_path(path: &str) -> bool {
    PUBLIC_GET_PATHS.contains(&path)
}

/// Verify shutdown confirmation header value.
pub fn is_valid_shutdown_confirmation(value: Option<&str>) -> bool {
    matches!(value.map(str::trim), Some("shutdown"))
}

/// RAII single-owner lockfile guard preventing two backends (Python + Rust) from
/// simultaneously owning `nexus.db` or the Ollama coordinator.
#[derive(Debug)]
pub struct BackendLockGuard {
    path: PathBuf,
    _file: File,
}

impl BackendLockGuard {
    /// Atomically acquire an exclusive lockfile containing the owner label and PID.
    /// Fails closed if another backend already holds the lockfile.
    pub fn acquire(lock_path: impl AsRef<Path>, engine_label: &str) -> Result<Self, String> {
        let path = lock_path.as_ref().to_path_buf();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("Failed to create lock directory: {e}"))?;
        }

        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .map_err(|e| {
                format!(
                    "Another backend may already own '{}' ({e}). Refusing dual-backend startup.",
                    path.display()
                )
            })?;

        let pid = std::process::id();
        writeln!(file, "engine={engine_label}\npid={pid}")
            .map_err(|e| format!("Failed to write lockfile metadata: {e}"))?;

        Ok(Self { path, _file: file })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for BackendLockGuard {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}
