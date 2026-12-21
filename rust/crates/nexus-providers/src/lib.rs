//! Unified hybrid AI provider engine & capability router (Stage R4).
//!
//! Key guarantees:
//! - **Compile-time privacy boundary:** [`ProviderRequest`] requires an
//!   [`ApprovedPayload`] produced exclusively by `nexus-privacy-gateway`.
//! - **Truthful capability metadata:** never assumes every model supports vision
//!   or tool calling; refuses routing vision tasks to text-only models.
//! - **Hybrid support:** Ollama (local), Embedded llama-server (local text-only),
//!   Google Gemini (approved primary cloud adapter, BYO key in `SecretVault`),
//!   and Mock (deterministic tests).

pub mod coordinator;

pub use coordinator::{CoordinatorError, GenerationCoordinator, GenerationLease};

use nexus_core::{DEFAULT_OLLAMA_URL, EMBEDDED_LLAMA_PORT};
use nexus_privacy_gateway::{ApprovedPayload, DestinationKind};
use nexus_vault::SecretVault;
use serde::{Deserialize, Serialize};

pub const GEMINI_API_BASE: &str = "https://generativelanguage.googleapis.com/v1beta";
pub const GEMINI_VAULT_KEY: &str = "nexus/gemini_api_key";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ModelLocality {
    Local,
    Cloud,
}

/// Truthful capability descriptor for a discovered local or cloud model.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelInfo {
    pub provider_id: String,
    pub model_id: String,
    pub display_name: String,
    pub locality: ModelLocality,
    pub installed: bool,
    pub text: bool,
    pub vision: bool,
    pub tool_calling: bool,
    pub streaming: bool,
    pub embeddings: bool,
    pub context_window: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RequiredCapability {
    Text,
    Vision,
    Embeddings,
    ToolCalling,
}

impl ModelInfo {
    pub fn supports(&self, cap: RequiredCapability) -> bool {
        match cap {
            RequiredCapability::Text => self.text,
            RequiredCapability::Vision => self.vision,
            RequiredCapability::Embeddings => self.embeddings,
            RequiredCapability::ToolCalling => self.tool_calling,
        }
    }
}

/// Sealed request passed to any AI provider adapter.
/// Cannot be constructed without passing through `PrivacyGateway::inspect(...)`.
#[derive(Debug, Clone)]
pub struct ProviderRequest {
    pub payload: ApprovedPayload,
    pub system_prompt: String,
}

/// Ready-to-dispatch HTTP request description (endpoint + JSON body, no raw keys in body).
#[derive(Debug, Clone, PartialEq)]
pub struct PreparedHttpCall {
    pub url: String,
    pub body: serde_json::Value,
    pub is_cloud: bool,
}

/// Build an Ollama `/api/chat` JSON request for a verified local model.
pub fn prepare_ollama_chat_request(
    base_url: &str,
    req: &ProviderRequest,
) -> Result<PreparedHttpCall, String> {
    if req.payload.destination() != DestinationKind::LocalLoopback {
        return Err("Ollama adapter accepts LocalLoopback payloads only.".to_string());
    }
    let url = format!("{}/api/chat", base_url.trim_end_matches('/'));
    let body = serde_json::json!({
        "model": req.payload.model_id(),
        "stream": true,
        "messages": [
            { "role": "system", "content": req.system_prompt },
            { "role": "user", "content": req.payload.sanitized_content() }
        ]
    });
    Ok(PreparedHttpCall {
        url,
        body,
        is_cloud: false,
    })
}

/// Build a Google Gemini `generateContent` request using a vault-stored BYO API key.
/// Never logs or embeds the API key in returned error messages.
pub fn prepare_gemini_request(
    vault: &dyn SecretVault,
    req: &ProviderRequest,
) -> Result<(PreparedHttpCall, String), String> {
    if req.payload.destination() != DestinationKind::CloudExternal {
        return Err("Gemini adapter requires CloudExternal destination approval.".to_string());
    }
    let api_key = vault
        .read(GEMINI_VAULT_KEY)?
        .filter(|k| !k.trim().is_empty())
        .ok_or_else(|| "Google Gemini API key is not configured in the credential vault.".to_string())?;

    let url = format!(
        "{GEMINI_API_BASE}/models/{}:generateContent",
        req.payload.model_id()
    );
    let body = serde_json::json!({
        "systemInstruction": {
            "parts": [{ "text": req.system_prompt }]
        },
        "contents": [{
            "role": "user",
            "parts": [{ "text": req.payload.sanitized_content() }]
        }]
    });
    Ok((
        PreparedHttpCall {
            url,
            body,
            is_cloud: true,
        },
        api_key,
    ))
}

/// Select the best available model matching required capability & locality preference.
pub fn select_model<'a>(
    catalog: &'a [ModelInfo],
    required: RequiredCapability,
    prefer_local: bool,
    preferred_model_id: Option<&str>,
) -> Option<&'a ModelInfo> {
    let eligible: Vec<&ModelInfo> = catalog
        .iter()
        .filter(|m| m.installed && m.supports(required))
        .collect();

    if let Some(pref) = preferred_model_id {
        if let Some(found) = eligible.iter().find(|m| m.model_id == pref) {
            return Some(*found);
        }
    }

    if prefer_local {
        if let Some(local) = eligible.iter().find(|m| m.locality == ModelLocality::Local) {
            return Some(*local);
        }
    }

    eligible.into_iter().next()
}

/// Return default metadata templates for known endpoints (marked `installed: false`
/// until verified by live discovery).
pub fn default_endpoints() -> (&'static str, String) {
    (
        DEFAULT_OLLAMA_URL,
        format!("http://127.0.0.1:{EMBEDDED_LLAMA_PORT}"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use nexus_permissions::{PermissionEngine, PermissionLevel};
    use nexus_privacy_gateway::{DataSource, OutboundRequest, PrivacyGateway};
    use nexus_vault::InMemoryVault;

    fn approved_payload(
        source: DataSource,
        cap: &str,
        dest: DestinationKind,
        provider: &str,
        model: &str,
        content: &str,
    ) -> ApprovedPayload {
        let perms = PermissionEngine::new();
        perms.grant(cap, PermissionLevel::Read);
        let gw = PrivacyGateway::new();
        gw.inspect(
            &perms,
            OutboundRequest {
                source,
                capability: cap.into(),
                destination: dest,
                provider_id: provider.into(),
                model_id: model.into(),
                raw_content: content.into(),
                max_chars: 1000,
                approval_token: None,
            },
        )
        .expect("gateway approval")
    }

    #[test]
    fn coordinator_enforces_single_slot_and_quarantine() {
        let coord = GenerationCoordinator::new(false);
        assert!(matches!(
            coord.try_acquire("ollama", "gemma3:1b", "chat"),
            Err(CoordinatorError::RecoveryIncomplete)
        ));

        coord.mark_recovery_complete();
        let lease = coord.try_acquire("ollama", "gemma3:1b", "chat").unwrap();
        assert!(coord.is_locked());
        assert!(matches!(
            coord.try_acquire("ollama", "moondream:latest", "vision"),
            Err(CoordinatorError::Busy { .. })
        ));

        // Normal drop releases cleanly
        drop(lease);
        assert!(!coord.is_locked());

        // Unresolved upstream enters quarantine until verified clear
        let lease2 = coord.try_acquire("ollama", "moondream:latest", "vision").unwrap();
        lease2.mark_unresolved("upstream timeout");
        assert!(coord.is_quarantined());
        assert!(matches!(
            coord.try_acquire("ollama", "gemma3:1b", "chat"),
            Err(CoordinatorError::Quarantined(_))
        ));

        coord.clear_quarantine_verified();
        assert!(!coord.is_quarantined());
        assert!(coord.try_acquire("ollama", "gemma3:1b", "chat").is_ok());
    }

    #[test]
    fn orchestrator_never_routes_vision_to_text_only_model() {
        let catalog = vec![
            ModelInfo {
                provider_id: "embedded".into(),
                model_id: "gguf:qwen-text".into(),
                display_name: "Embedded Qwen".into(),
                locality: ModelLocality::Local,
                installed: true,
                text: true,
                vision: false,
                tool_calling: false,
                streaming: true,
                embeddings: false,
                context_window: 4096,
            },
            ModelInfo {
                provider_id: "ollama".into(),
                model_id: "moondream:latest".into(),
                display_name: "Moondream Vision".into(),
                locality: ModelLocality::Local,
                installed: true,
                text: true,
                vision: true,
                tool_calling: false,
                streaming: true,
                embeddings: false,
                context_window: 2048,
            },
            ModelInfo {
                provider_id: "gemini".into(),
                model_id: "gemini-2.5-flash".into(),
                display_name: "Gemini 2.5 Flash".into(),
                locality: ModelLocality::Cloud,
                installed: true,
                text: true,
                vision: true,
                tool_calling: true,
                streaming: true,
                embeddings: false,
                context_window: 1000000,
            },
        ];

        // Even if caller asks for embedded text model, vision MUST pick a vision-capable model
        let chosen = select_model(
            &catalog,
            RequiredCapability::Vision,
            true,
            Some("gguf:qwen-text"),
        )
        .unwrap();
        assert_eq!(chosen.model_id, "moondream:latest");
        assert_eq!(chosen.locality, ModelLocality::Local);
    }

    #[test]
    fn ollama_and_gemini_adapters_require_approved_payloads_and_vault_key() {
        let local_payload = approved_payload(
            DataSource::ScreenCapture,
            "screen.capture",
            DestinationKind::LocalLoopback,
            "ollama",
            "moondream:latest",
            "What app is visible?",
        );
        let ollama_call = prepare_ollama_chat_request(
            DEFAULT_OLLAMA_URL,
            &ProviderRequest {
                payload: local_payload,
                system_prompt: "You are NexusBlob.".into(),
            },
        )
        .unwrap();
        assert!(!ollama_call.is_cloud);
        assert!(ollama_call.url.ends_with("/api/chat"));

        let cloud_payload = approved_payload(
            DataSource::GeneralChat,
            "chat.general",
            DestinationKind::CloudExternal,
            "gemini",
            "gemini-2.5-flash",
            "Explain Rust ownership concisely.",
        );
        let vault = InMemoryVault::new();
        assert!(prepare_gemini_request(
            &vault,
            &ProviderRequest {
                payload: cloud_payload.clone(),
                system_prompt: "You are NexusBlob.".into(),
            }
        )
        .is_err());

        vault.store(GEMINI_VAULT_KEY, "test-gemini-key").unwrap();
        let (call, key) = prepare_gemini_request(
            &vault,
            &ProviderRequest {
                payload: cloud_payload,
                system_prompt: "You are NexusBlob.".into(),
            },
        )
        .unwrap();
        assert!(call.is_cloud);
        assert_eq!(key, "test-gemini-key");
        assert!(call.url.contains("gemini-2.5-flash:generateContent"));
    }
}
