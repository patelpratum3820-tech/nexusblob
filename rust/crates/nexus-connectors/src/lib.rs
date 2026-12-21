//! Personal connectors (Gmail & Calendar OAuth) and Tailscale-only remote engine (Stage R7).
//!
//! Guarantees:
//! - Least-privilege OAuth scopes (`calendar.readonly`, `gmail.readonly` defaults).
//! - OAuth tokens stored exclusively via `SecretVault` (Windows Credential Manager),
//!   never inside SQLite or logs.
//! - Remote device access restricted strictly to Tailscale private CGNAT range
//!   (`100.64.0.0/10`) or loopback (`127.0.0.1`), with revocable per-device tokens.

use nexus_core::security::{constant_time_token_eq, generate_ephemeral_token};
use nexus_vault::SecretVault;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::net::Ipv4Addr;
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub const SCOPE_CALENDAR_READONLY: &str = "https://www.googleapis.com/auth/calendar.readonly";
pub const SCOPE_CALENDAR_EVENTS: &str = "https://www.googleapis.com/auth/calendar.events";
pub const SCOPE_GMAIL_READONLY: &str = "https://www.googleapis.com/auth/gmail.readonly";
pub const SCOPE_GMAIL_COMPOSE: &str = "https://www.googleapis.com/auth/gmail.compose";
pub const SCOPE_GMAIL_SEND: &str = "https://www.googleapis.com/auth/gmail.send";

pub const DESKTOP_OFFLINE_MESSAGE: &str =
    "Desktop offline — local AI inference and computer control are unavailable.";

/// Least-privilege OAuth scope profile for Google integrations.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GoogleOAuthConfig {
    pub client_id: String,
    pub vault_refresh_token_key: String,
    pub scopes: Vec<String>,
}

impl GoogleOAuthConfig {
    /// Read-only minimal profile (Level 1 default).
    pub fn read_only_default(client_id: impl Into<String>) -> Self {
        Self {
            client_id: client_id.into(),
            vault_refresh_token_key: "nexus/oauth/google_refresh_token".to_string(),
            scopes: vec![
                SCOPE_CALENDAR_READONLY.to_string(),
                SCOPE_GMAIL_READONLY.to_string(),
            ],
        }
    }

    pub fn has_send_scope(&self) -> bool {
        self.scopes.iter().any(|s| s == SCOPE_GMAIL_SEND)
    }

    pub fn store_refresh_token(&self, vault: &dyn SecretVault, token: &str) -> Result<(), String> {
        vault.store(&self.vault_refresh_token_key, token)
    }

    pub fn revoke_local_token(&self, vault: &dyn SecretVault) -> Result<(), String> {
        vault.delete(&self.vault_refresh_token_key)
    }
}

/// Strictly check whether an IPv4 address belongs to Tailscale's CGNAT range (`100.64.0.0/10`).
pub fn is_tailscale_ipv4(ip: &str) -> bool {
    let Ok(addr) = ip.trim().parse::<Ipv4Addr>() else {
        return false;
    };
    let octets = addr.octets();
    octets[0] == 100 && (64..=127).contains(&octets[1])
}

/// Check whether a remote client IP is permitted (loopback or Tailscale private mesh only).
pub fn is_allowed_remote_ip(ip: &str) -> bool {
    let clean = ip.trim();
    clean == "127.0.0.1" || clean == "::1" || is_tailscale_ipv4(clean)
}

#[derive(Debug, Clone, Serialize)]
pub struct PairedDevice {
    pub device_id: String,
    pub device_name: String,
    pub revoked: bool,
}

struct DeviceRecord {
    device_id: String,
    device_name: String,
    token: String,
    revoked: bool,
}

struct PairingCode {
    code: String,
    expires_at: Instant,
    used: bool,
}

/// Thread-safe Tailscale device pairing & revocation registry (120s one-time codes).
#[derive(Default)]
pub struct DevicePairingRegistry {
    pending_code: Mutex<Option<PairingCode>>,
    devices: Mutex<HashMap<String, DeviceRecord>>,
}

impl DevicePairingRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Generate a short-lived one-time pairing code (valid for `ttl`, e.g., 120s).
    pub fn issue_pairing_code(&self, ttl: Duration) -> String {
        let raw = generate_ephemeral_token();
        let code = raw[..8].to_ascii_uppercase();
        *self.pending_code.lock().expect("pending_code poisoned") = Some(PairingCode {
            code: code.clone(),
            expires_at: Instant::now() + ttl,
            used: false,
        });
        code
    }

    /// Exchange a valid one-time pairing code from a Tailscale/loopback IP for a device token.
    pub fn pair_device(
        &self,
        code: &str,
        device_name: &str,
        client_ip: &str,
    ) -> Result<(PairedDevice, String), String> {
        if !is_allowed_remote_ip(client_ip) {
            return Err("Remote pairing is restricted to Tailscale private IPs.".to_string());
        }
        let mut pending = self.pending_code.lock().expect("pending_code poisoned");
        let Some(rec) = pending.as_mut() else {
            return Err("No active pairing code.".to_string());
        };
        if rec.used || Instant::now() > rec.expires_at {
            return Err("Pairing code expired or already used.".to_string());
        }
        if !constant_time_token_eq(&code.trim().to_ascii_uppercase(), &rec.code) {
            return Err("Invalid pairing code.".to_string());
        }
        rec.used = true;

        let token = generate_ephemeral_token();
        let id = format!("dev-{}", &token[..8]);
        let info = PairedDevice {
            device_id: id.clone(),
            device_name: device_name.trim().to_string(),
            revoked: false,
        };
        self.devices.lock().expect("devices poisoned").insert(
            id.clone(),
            DeviceRecord {
                device_id: id,
                device_name: info.device_name.clone(),
                token: token.clone(),
                revoked: false,
            },
        );
        Ok((info, token))
    }

    /// Verify a device token from an allowed Tailscale/loopback IP.
    pub fn verify_device_token(&self, token: &str, client_ip: &str) -> Result<String, String> {
        if !is_allowed_remote_ip(client_ip) {
            return Err("Remote access is restricted to Tailscale private IPs.".to_string());
        }
        let map = self.devices.lock().expect("devices poisoned");
        for dev in map.values() {
            if !dev.revoked && constant_time_token_eq(token, &dev.token) {
                return Ok(dev.device_id.clone());
            }
        }
        Err("Invalid or revoked remote device token.".to_string())
    }

    /// Immediately revoke a paired device.
    pub fn revoke_device(&self, device_id: &str) -> bool {
        let mut map = self.devices.lock().expect("devices poisoned");
        if let Some(dev) = map.get_mut(device_id) {
            dev.revoked = true;
            return true;
        }
        false
    }

    /// List all paired devices (without exposing tokens).
    pub fn list_devices(&self) -> Vec<PairedDevice> {
        self.devices
            .lock()
            .expect("devices poisoned")
            .values()
            .map(|d| PairedDevice {
                device_id: d.device_id.clone(),
                device_name: d.device_name.clone(),
                revoked: d.revoked,
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nexus_vault::InMemoryVault;

    #[test]
    fn google_oauth_defaults_to_least_privilege_readonly_and_uses_vault() {
        let cfg = GoogleOAuthConfig::read_only_default("client-id-123");
        assert!(!cfg.has_send_scope());
        assert_eq!(cfg.scopes.len(), 2);

        let vault = InMemoryVault::new();
        cfg.store_refresh_token(&vault, "refresh-token-abc").unwrap();
        assert_eq!(
            vault.read(&cfg.vault_refresh_token_key).unwrap().as_deref(),
            Some("refresh-token-abc")
        );
        cfg.revoke_local_token(&vault).unwrap();
        assert_eq!(vault.read(&cfg.vault_refresh_token_key).unwrap(), None);
    }

    #[test]
    fn tailscale_ip_validation_blocks_public_internet() {
        assert!(is_tailscale_ipv4("100.64.0.1"));
        assert!(is_tailscale_ipv4("100.127.255.254"));
        assert!(!is_tailscale_ipv4("100.63.255.255"));
        assert!(!is_tailscale_ipv4("100.128.0.1"));
        assert!(!is_tailscale_ipv4("8.8.8.8"));
        assert!(!is_allowed_remote_ip("203.0.113.10"));
        assert!(is_allowed_remote_ip("127.0.0.1"));
    }

    #[test]
    fn device_pairing_is_one_time_tailscale_only_and_revocable() {
        let reg = DevicePairingRegistry::new();
        let code = reg.issue_pairing_code(Duration::from_secs(120));

        assert!(reg.pair_device(&code, "Phone", "8.8.8.8").is_err());

        let (dev, tok) = reg.pair_device(&code, "My Android", "100.100.10.20").unwrap();
        assert_eq!(
            reg.verify_device_token(&tok, "100.100.10.20").unwrap(),
            dev.device_id
        );
        assert!(reg.pair_device(&code, "Second Phone", "100.100.10.21").is_err());

        assert!(reg.revoke_device(&dev.device_id));
        assert!(reg.verify_device_token(&tok, "100.100.10.20").is_err());
    }
}
