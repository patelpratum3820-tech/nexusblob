//! NexusBlob Rust Core Foundation (Stage R1).
//!
//! Provides shared safety constants, deterministic secret scrubbing,
//! localhost auth/host validation helpers, and the single-owner backend lockfile guard.

pub mod config;
pub mod scrubber;
pub mod security;

pub use config::{
    BACKEND_LOCK_FILENAME, DEFAULT_DB_FILENAME, DEFAULT_HOST, DEFAULT_OLLAMA_URL, DEFAULT_PORT,
    EMBEDDED_LLAMA_PORT, HARD_MAX_CPU_PERCENT, HARD_MIN_AVAILABLE_RAM_GB, PRIMARY_CLOUD_PROVIDER,
};

#[cfg(test)]
mod tests {
    use super::scrubber::{assert_no_secrets, redact_secrets, scan_for_secret};
    use super::security::{
        allowed_hosts, constant_time_token_eq, generate_ephemeral_token, is_host_allowed,
        is_public_get_path, is_valid_shutdown_confirmation, BackendLockGuard,
    };
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn baseline_safety_constants_match_python_config() {
        assert_eq!(HARD_MAX_CPU_PERCENT, 80.0);
        assert_eq!(HARD_MIN_AVAILABLE_RAM_GB, 2.0);
        assert_eq!(DEFAULT_HOST, "127.0.0.1");
        assert_eq!(DEFAULT_PORT, 8765);
        assert_eq!(PRIMARY_CLOUD_PROVIDER, "gemini");
    }

    #[test]
    fn scrubber_blocks_and_redacts_common_credentials() {
        let ghp = "ghp_1234567890abcdefghij1234";
        let gkey = "AIzaSyD-1234567890abcdefghijklmnopqr";
        let safe = "My favorite local model is gemma3:1b";

        assert_eq!(scan_for_secret(safe), None);
        assert!(assert_no_secrets(&[safe]).is_ok());

        assert_eq!(scan_for_secret(ghp), Some("GitHub personal/OAuth token"));
        assert!(assert_no_secrets(&[ghp]).is_err());

        let redacted = redact_secrets(&format!("key={gkey} note=ok"));
        assert!(!redacted.contains(gkey));
        assert!(redacted.contains("[REDACTED:Google API key]"));
    }

    #[test]
    fn security_helpers_enforce_host_token_and_shutdown_rules() {
        let tok = generate_ephemeral_token();
        assert_eq!(tok.len(), 64);
        assert!(constant_time_token_eq(&tok, &tok));
        assert!(!constant_time_token_eq(&tok, "wrong-token"));
        assert!(!constant_time_token_eq("", &tok));

        let hosts = allowed_hosts(8765, false, None);
        assert!(is_host_allowed("127.0.0.1:8765", &hosts));
        assert!(is_host_allowed("localhost:8765", &hosts));
        assert!(!is_host_allowed("evil.example.com", &hosts));
        assert!(!is_host_allowed("testserver", &hosts));

        let test_hosts = allowed_hosts(8765, true, Some("100.100.10.5"));
        assert!(is_host_allowed("testserver", &test_hosts));
        assert!(is_host_allowed("100.100.10.5:8765", &test_hosts));

        assert!(is_public_get_path("/api/system/health"));
        assert!(!is_public_get_path("/api/ai/chat"));
        assert!(is_valid_shutdown_confirmation(Some("shutdown")));
        assert!(!is_valid_shutdown_confirmation(Some("yes")));
        assert!(!is_valid_shutdown_confirmation(None));
    }

    #[test]
    fn backend_lockfile_prevents_dual_backend_ownership() {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let lock_path = std::env::temp_dir().join(format!("nexus-lock-test-{stamp}.lock"));

        let first = BackendLockGuard::acquire(&lock_path, "rust");
        assert!(first.is_ok());

        let second = BackendLockGuard::acquire(&lock_path, "python");
        assert!(second.is_err(), "Second backend must fail closed while lock is held");

        drop(first);
        assert!(!lock_path.exists(), "Lockfile must be cleaned up on Drop");

        let third = BackendLockGuard::acquire(&lock_path, "rust");
        assert!(third.is_ok());
    }
}
