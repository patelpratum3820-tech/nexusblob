//! Pure-Rust core AI status, installed-models & hardware endpoints (Step 6.5e).
//!
//! Only returns models actually installed in the local Ollama runtime (never
//! displays uninstalled registry models as available).

use crate::ollama_client;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AiStatusResponse {
    pub online: bool,
    pub active_provider: String,
    pub ollama_addr: String,
    pub model_count: usize,
    pub engine: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AiChatRequest {
    pub model: Option<String>,
    pub prompt: Option<String>,
    pub messages: Option<Vec<ollama_client::OllamaChatMessage>>,
}

pub async fn build_status() -> AiStatusResponse {
    let addr = ollama_client::configured_ollama_addr();
    let models = ollama_client::list_installed_models(&addr).await.unwrap_or_default();
    let online = !models.is_empty() || ollama_client::check_health(&addr).await;
    AiStatusResponse {
        online,
        active_provider: "ollama".into(),
        ollama_addr: addr,
        model_count: models.len(),
        engine: "rust".into(),
    }
}

pub fn build_hardware_snapshot() -> serde_json::Value {
    #[cfg(windows)]
    let metrics_val = serde_json::to_value(nexus_resource::sample_host_memory())
        .unwrap_or_else(|_| serde_json::json!({}));
    #[cfg(not(windows))]
    let metrics_val = serde_json::json!({});
    let logical_cpus = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1);
    let mut obj = match metrics_val {
        serde_json::Value::Object(m) => m,
        _ => serde_json::Map::new(),
    };
    obj.insert("os".into(), serde_json::json!(std::env::consts::OS));
    obj.insert("arch".into(), serde_json::json!(std::env::consts::ARCH));
    obj.insert("logical_cores".into(), serde_json::json!(logical_cpus));
    obj.insert("engine".into(), serde_json::json!("rust"));
    serde_json::Value::Object(obj)
}

pub async fn list_installed_models_json() -> serde_json::Value {
    let addr = ollama_client::configured_ollama_addr();
    match ollama_client::list_installed_models(&addr).await {
        Ok(models) => {
            let formatted: Vec<serde_json::Value> = models
                .into_iter()
                .map(|m| {
                    serde_json::json!({
                        "name": m.name,
                        "size": m.size_bytes,
                        "size_bytes": m.size_bytes,
                        "parameter_size": m.parameter_size,
                        "family": m.family,
                        "provider": "ollama",
                        "installed": true
                    })
                })
                .collect();
            serde_json::json!({
                "models": formatted,
                "active_provider": "ollama",
                "engine": "rust"
            })
        }
        Err(err) => serde_json::json!({
            "models": [],
            "active_provider": "ollama",
            "error": err,
            "engine": "rust"
        }),
    }
}

pub async fn handle_chat(req: AiChatRequest) -> Result<ollama_client::OllamaChatResponse, String> {
    let addr = ollama_client::configured_ollama_addr();
    let model = match req.model.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(m) => m.to_string(),
        None => {
            let installed = ollama_client::list_installed_models(&addr).await?;
            installed
                .into_iter()
                .next()
                .map(|m| m.name)
                .ok_or_else(|| "No local Ollama models installed".to_string())?
        }
    };
    let messages = if let Some(msgs) = req.messages {
        msgs
    } else if let Some(prompt) = req.prompt.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        vec![ollama_client::OllamaChatMessage {
            role: "user".into(),
            content: prompt.to_string(),
        }]
    } else {
        return Err("Provide either 'messages' or 'prompt'".into());
    };

    ollama_client::chat_once(
        &addr,
        &ollama_client::OllamaChatRequest {
            model,
            messages,
            stream: false,
            format: None,
        },
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hardware_snapshot_reports_real_cores_and_os() {
        let snap = build_hardware_snapshot();
        assert_eq!(snap["engine"], "rust");
        assert!(snap["logical_cores"].as_u64().unwrap_or(0) >= 1);
        assert!(snap["os"].as_str().is_some());
    }
}
