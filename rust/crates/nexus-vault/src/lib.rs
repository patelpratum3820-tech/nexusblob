//! Secure OS-native credential vault (Stage R2).
//!
//! Stores API keys, OAuth tokens, and IMAP passwords in Windows Credential Manager
//! (`CredWriteW` / `CredReadW` / `CredDeleteW`) — never inside SQLite or logs.
//! Provides an [`InMemoryVault`] implementation for isolated automated tests.

use std::collections::HashMap;
use std::sync::Mutex;

/// Vault backend trait so callers & tests stay decoupled from OS storage.
pub trait SecretVault: Send + Sync {
    fn store(&self, target: &str, secret: &str) -> Result<(), String>;
    fn read(&self, target: &str) -> Result<Option<String>, String>;
    fn delete(&self, target: &str) -> Result<(), String>;
}

/// Safe in-memory vault used solely in unit tests (never touches real OS credentials).
#[derive(Default)]
pub struct InMemoryVault {
    entries: Mutex<HashMap<String, String>>,
}

impl InMemoryVault {
    pub fn new() -> Self {
        Self::default()
    }
}

impl SecretVault for InMemoryVault {
    fn store(&self, target: &str, secret: &str) -> Result<(), String> {
        if target.trim().is_empty() {
            return Err("Vault target name cannot be empty.".to_string());
        }
        self.entries
            .lock()
            .expect("InMemoryVault mutex poisoned")
            .insert(target.to_string(), secret.to_string());
        Ok(())
    }

    fn read(&self, target: &str) -> Result<Option<String>, String> {
        Ok(self
            .entries
            .lock()
            .expect("InMemoryVault mutex poisoned")
            .get(target)
            .cloned())
    }

    fn delete(&self, target: &str) -> Result<(), String> {
        self.entries
            .lock()
            .expect("InMemoryVault mutex poisoned")
            .remove(target);
        Ok(())
    }
}

/// Windows Credential Manager vault using native `advapi32` DPAPI-backed storage.
#[cfg(windows)]
pub struct WindowsCredentialVault;

#[cfg(windows)]
impl WindowsCredentialVault {
    pub fn new() -> Self {
        Self
    }

    fn to_wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }
}

#[cfg(windows)]
impl Default for WindowsCredentialVault {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(windows)]
impl SecretVault for WindowsCredentialVault {
    fn store(&self, target: &str, secret: &str) -> Result<(), String> {
        use windows_sys::Win32::Security::Credentials::{
            CredWriteW, CREDENTIALW, CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC,
        };

        if target.trim().is_empty() {
            return Err("Credential target name cannot be empty.".to_string());
        }
        let target_w = Self::to_wide(target);
        let user_w = Self::to_wide("NexusBlob");
        let mut blob: Vec<u8> = secret.as_bytes().to_vec();

        let cred = CREDENTIALW {
            Flags: 0,
            Type: CRED_TYPE_GENERIC,
            TargetName: target_w.as_ptr() as *mut u16,
            Comment: std::ptr::null_mut(),
            LastWritten: windows_sys::Win32::Foundation::FILETIME {
                dwLowDateTime: 0,
                dwHighDateTime: 0,
            },
            CredentialBlobSize: blob.len() as u32,
            CredentialBlob: blob.as_mut_ptr(),
            Persist: CRED_PERSIST_LOCAL_MACHINE,
            AttributeCount: 0,
            Attributes: std::ptr::null_mut(),
            TargetAlias: std::ptr::null_mut(),
            UserName: user_w.as_ptr() as *mut u16,
        };

        let ok = unsafe { CredWriteW(&cred, 0) };
        // Best-effort clear of our owned temporary buffer.
        blob.fill(0);
        if ok == 0 {
            return Err("Windows Credential Manager CredWriteW failed.".to_string());
        }
        Ok(())
    }

    fn read(&self, target: &str) -> Result<Option<String>, String> {
        use windows_sys::Win32::Foundation::ERROR_NOT_FOUND;
        use windows_sys::Win32::Security::Credentials::{
            CredFree, CredReadW, CREDENTIALW, CRED_TYPE_GENERIC,
        };

        let target_w = Self::to_wide(target);
        let mut ptr: *mut CREDENTIALW = std::ptr::null_mut();
        let ok = unsafe { CredReadW(target_w.as_ptr(), CRED_TYPE_GENERIC, 0, &mut ptr) };
        if ok == 0 {
            let err = unsafe { windows_sys::Win32::Foundation::GetLastError() };
            if err == ERROR_NOT_FOUND {
                return Ok(None);
            }
            return Err(format!("Windows Credential Manager CredReadW failed (code {err})."));
        }

        let result = unsafe {
            let slice = std::slice::from_raw_parts((*ptr).CredentialBlob, (*ptr).CredentialBlobSize as usize);
            String::from_utf8(slice.to_vec()).map_err(|_| "Stored credential is not valid UTF-8.".to_string())
        };
        unsafe { CredFree(ptr as *mut std::ffi::c_void) };
        result.map(Some)
    }

    fn delete(&self, target: &str) -> Result<(), String> {
        use windows_sys::Win32::Foundation::ERROR_NOT_FOUND;
        use windows_sys::Win32::Security::Credentials::{CredDeleteW, CRED_TYPE_GENERIC};

        let target_w = Self::to_wide(target);
        let ok = unsafe { CredDeleteW(target_w.as_ptr(), CRED_TYPE_GENERIC, 0) };
        if ok == 0 {
            let err = unsafe { windows_sys::Win32::Foundation::GetLastError() };
            if err == ERROR_NOT_FOUND {
                return Ok(());
            }
            return Err(format!("Windows Credential Manager CredDeleteW failed (code {err})."));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn in_memory_vault_supports_store_read_delete_cycle() {
        let vault = InMemoryVault::new();
        assert_eq!(vault.read("nexus/gemini_api_key").unwrap(), None);

        vault.store("nexus/gemini_api_key", "dummy-key-value").unwrap();
        assert_eq!(
            vault.read("nexus/gemini_api_key").unwrap().as_deref(),
            Some("dummy-key-value")
        );

        vault.delete("nexus/gemini_api_key").unwrap();
        assert_eq!(vault.read("nexus/gemini_api_key").unwrap(), None);
        assert!(vault.store("", "x").is_err());
    }
}
