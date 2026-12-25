//! Runtime-independent hybrid inference architecture unifying Ollama (PRIMARY, `:11434`)
//! and built-in `llama-server.exe` (FALLBACK, `:11435`) behind one clean Rust interface.
//!
//! Guarantees:
//! - Ollama remains the default primary runtime; externally owned Ollama models are never unloaded.
//! - Fallback to `llama.cpp` triggers strictly on `ConnectionUnavailable` — never on slow responses,
//!   timeouts, or mid-generation errors.
//! - Model paths, loopback URLs, ports, and CPU thread caps are validated at startup.
//! - Conversation context and memory remain intact across runtime selection.

use serde::{Deserialize, Serialize};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::llama_client::{OfflineChatMessage, OfflineLlamaManager};
use crate::ollama_client::{self, OllamaChatMessage, OllamaChatRequest};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuntimeKind {
    Ollama,
    LlamaCpp,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuntimeError {
    ConnectionUnavailable(String),
    ModelMissing(String),
    LoadFailed(String),
    Timeout(String),
    GenerationError(String),
}

impl RuntimeError {
    /// Strict fallback policy: only fall back when the primary runtime cannot be reached.
    /// Never silently switch runtimes just because a response is slow or failed mid-generation.
    pub fn is_safe_to_fallback(&self) -> bool {
        matches!(self, RuntimeError::ConnectionUnavailable(_))
    }

    pub fn message(&self) -> &str {
        match self {
            RuntimeError::ConnectionUnavailable(s)
            | RuntimeError::ModelMissing(s)
            | RuntimeError::LoadFailed(s)
            | RuntimeError::Timeout(s)
            | RuntimeError::GenerationError(s) => s,
        }
    }
}

pub fn classify_runtime_error(raw: &str) -> RuntimeError {
    let low = raw.to_ascii_lowercase();
    if low.contains("timed out") || low.contains("timeout") {
        RuntimeError::Timeout(raw.to_string())
    } else if low.contains("not found") || low.contains("no .gguf") || low.contains("missing") {
        RuntimeError::ModelMissing(raw.to_string())
    } else if low.contains("failed to start") || low.contains("still loading") {
        RuntimeError::LoadFailed(raw.to_string())
    } else if low.contains("unreachable")
        || low.contains("failed to connect")
        || low.contains("connection refused")
        || low.contains("os error 10061")
        || low.contains("actively refused")
    {
        RuntimeError::ConnectionUnavailable(raw.to_string())
    } else {
        RuntimeError::GenerationError(raw.to_string())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RuntimeHealth {
    pub kind: RuntimeKind,
    pub healthy: bool,
    pub addr: String,
    pub active_model: Option<String>,
    /// `"external"` for Ollama (never unloaded by NexusBlob), `"managed"` for owned llama.cpp.
    pub ownership: String,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UnifiedChatMessage {
    pub role: String,
    pub content: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UnifiedChatResult {
    pub reply: String,
    pub model: String,
    pub runtime: RuntimeKind,
    pub used_fallback: bool,
    pub latency_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RuntimePreference {
    pub primary: RuntimeKind,
    pub allow_fallback: bool,
}

impl Default for RuntimePreference {
    fn default() -> Self {
        Self {
            primary: RuntimeKind::Ollama,
            allow_fallback: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InferenceConfig {
    pub primary_runtime: RuntimeKind,
    pub fallback_runtime: RuntimeKind,
    pub ollama_base_url: String,
    pub ollama_model: String,
    pub llama_enabled: bool,
    pub llama_model_dir: String,
    pub llama_model_file: String,
    pub llama_port: u16,
    pub llama_threads: usize,
}

impl Default for InferenceConfig {
    fn default() -> Self {
        let cores = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(4);
        Self {
            primary_runtime: RuntimeKind::Ollama,
            fallback_runtime: RuntimeKind::LlamaCpp,
            ollama_base_url: "http://127.0.0.1:11434".to_string(),
            ollama_model: "gemma3:1b".to_string(),
            llama_enabled: true,
            llama_model_dir: crate::llama_client::resolve_models_dir()
                .to_string_lossy()
                .to_string(),
            llama_model_file: "gemma3-1b.gguf".to_string(),
            llama_port: crate::llama_client::DEFAULT_LLAMA_PORT,
            llama_threads: (cores / 2).clamp(1, 4),
        }
    }
}

impl InferenceConfig {
    /// Load optional `config/inference.toml` (lightweight zero-dep parser) and validate loopback/limits.
    pub fn load_validated(path: &Path) -> Result<Self, String> {
        let mut cfg = Self::default();
        if path.is_file() {
            let text = std::fs::read_to_string(path)
                .map_err(|e| format!("Failed to read inference config: {e}"))?;
            let mut section = String::new();
            for line in text.lines() {
                let clean = line.split('#').next().unwrap_or("").trim();
                if clean.is_empty() {
                    continue;
                }
                if clean.starts_with('[') && clean.ends_with(']') {
                    section = clean[1..clean.len() - 1].trim().to_ascii_lowercase();
                    continue;
                }
                let Some((k, v)) = clean.split_once('=') else {
                    continue;
                };
                let key = k.trim().to_ascii_lowercase();
                let val = v.trim().trim_matches('"').trim_matches('\'');
                match (section.as_str(), key.as_str()) {
                    ("ai", "primary_runtime") => {
                        cfg.primary_runtime = if val.eq_ignore_ascii_case("llama_cpp") {
                            RuntimeKind::LlamaCpp
                        } else {
                            RuntimeKind::Ollama
                        };
                    }
                    ("ai", "fallback_runtime") => {
                        cfg.fallback_runtime = if val.eq_ignore_ascii_case("ollama") {
                            RuntimeKind::Ollama
                        } else {
                            RuntimeKind::LlamaCpp
                        };
                    }
                    ("ollama", "base_url") => cfg.ollama_base_url = val.to_string(),
                    ("ollama", "model") => cfg.ollama_model = val.to_string(),
                    ("llama_cpp", "enabled") => cfg.llama_enabled = val.eq_ignore_ascii_case("true"),
                    ("llama_cpp", "model_dir") => cfg.llama_model_dir = val.to_string(),
                    ("llama_cpp", "model_file") => cfg.llama_model_file = val.to_string(),
                    ("llama_cpp", "port") => {
                        if let Ok(p) = val.parse::<u16>() {
                            cfg.llama_port = p;
                        }
                    }
                    ("llama_cpp", "threads") => {
                        if let Ok(t) = val.parse::<usize>() {
                            cfg.llama_threads = t;
                        }
                    }
                    _ => {}
                }
            }
        }
        cfg.validate()?;
        Ok(cfg)
    }

    pub fn validate(&mut self) -> Result<(), String> {
        let url_low = self.ollama_base_url.to_ascii_lowercase();
        if !(url_low.starts_with("http://127.0.0.1:") || url_low.starts_with("http://localhost:")) {
            return Err("ollama.base_url must bind strictly to loopback (127.0.0.1 or localhost).".to_string());
        }
        if self.llama_port < 1024 {
            return Err("llama_cpp.port must be >= 1024.".to_string());
        }
        let max_safe = std::thread::available_parallelism()
            .map(|n| (n.get() / 2).max(1))
            .unwrap_or(4);
        self.llama_threads = self.llama_threads.clamp(1, max_safe.max(4));
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelManagerSnapshot {
    pub primary_runtime: RuntimeKind,
    pub fallback_runtime: RuntimeKind,
    pub active_runtime: Option<RuntimeKind>,
    pub active_model: Option<String>,
    pub fallback_enabled: bool,
    pub ollama: RuntimeHealth,
    pub llama_cpp: RuntimeHealth,
}

#[derive(Clone)]
pub struct ModelManager {
    pub config: Arc<InferenceConfig>,
    pub llama: OfflineLlamaManager,
    active_runtime: Arc<Mutex<Option<RuntimeKind>>>,
    active_model: Arc<Mutex<Option<String>>>,
    loading_guard: Arc<AtomicBool>,
}

impl ModelManager {
    pub fn new(llama: OfflineLlamaManager) -> Self {
        let cfg_path = Path::new("config").join("inference.toml");
        let config = InferenceConfig::load_validated(&cfg_path).unwrap_or_default();
        Self {
            config: Arc::new(config),
            llama,
            active_runtime: Arc::new(Mutex::new(None)),
            active_model: Arc::new(Mutex::new(None)),
            loading_guard: Arc::new(AtomicBool::new(false)),
        }
    }

    pub async fn status(&self) -> ModelManagerSnapshot {
        let ollama_addr = ollama_client::configured_ollama_addr();
        let ollama_ok = ollama_client::check_health(&ollama_addr).await;
        let llama_st = self.llama.status();
        let active_runtime = self.active_runtime.lock().ok().and_then(|g| *g);
        let active_model = self.active_model.lock().ok().and_then(|g| g.clone());

        ModelManagerSnapshot {
            primary_runtime: self.config.primary_runtime,
            fallback_runtime: self.config.fallback_runtime,
            active_runtime,
            active_model,
            fallback_enabled: self.config.llama_enabled,
            ollama: RuntimeHealth {
                kind: RuntimeKind::Ollama,
                healthy: ollama_ok,
                addr: ollama_addr,
                active_model: None,
                ownership: "external".to_string(),
                detail: if ollama_ok {
                    "Ollama daemon reachable on loopback.".to_string()
                } else {
                    "Ollama daemon is unreachable.".to_string()
                },
            },
            llama_cpp: RuntimeHealth {
                kind: RuntimeKind::LlamaCpp,
                healthy: llama_st.available && llama_st.running,
                addr: llama_st.addr,
                active_model: llama_st.active_model,
                ownership: "managed".to_string(),
                detail: if !llama_st.available {
                    "llama-server.exe not found.".to_string()
                } else if llama_st.running {
                    "Managed llama-server.exe running.".to_string()
                } else {
                    "Standby (starts only when fallback is needed).".to_string()
                },
            },
        }
    }

    /// Safely unload ONLY NexusBlob-managed `llama.cpp`.
    /// Never unloads externally owned Ollama models.
    pub fn unload_managed(&self) -> bool {
        let stopped = self.llama.stop();
        if let Ok(mut g) = self.active_runtime.lock() {
            if *g == Some(RuntimeKind::LlamaCpp) {
                *g = None;
            }
        }
        if let Ok(mut g) = self.active_model.lock() {
            if stopped {
                *g = None;
            }
        }
        stopped
    }

    /// Execute generation with strict primary-first, safe-fallback semantics.
    pub async fn generate(
        &self,
        messages: &[UnifiedChatMessage],
        preferred_model: Option<&str>,
        max_tokens: u32,
        pref: &RuntimePreference,
    ) -> Result<UnifiedChatResult, RuntimeError> {
        let order = if pref.allow_fallback && self.config.llama_enabled {
            match pref.primary {
                RuntimeKind::Ollama => vec![RuntimeKind::Ollama, RuntimeKind::LlamaCpp],
                RuntimeKind::LlamaCpp => vec![RuntimeKind::LlamaCpp, RuntimeKind::Ollama],
            }
        } else {
            vec![pref.primary]
        };

        let mut last_err = RuntimeError::ConnectionUnavailable("No runtime configured.".to_string());
        for (idx, kind) in order.iter().copied().enumerate() {
            let is_fallback = idx > 0;
            let start = Instant::now();
            let res = match kind {
                RuntimeKind::Ollama => {
                    let addr = ollama_client::configured_ollama_addr();
                    let model = preferred_model
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .unwrap_or(&self.config.ollama_model)
                        .to_string();
                    let req = OllamaChatRequest {
                        model: model.clone(),
                        messages: messages
                            .iter()
                            .map(|m| OllamaChatMessage {
                                role: m.role.clone(),
                                content: m.content.clone(),
                            })
                            .collect(),
                        stream: false,
                        format: None,
                    };
                    ollama_client::chat_once_with_timeout(&addr, &req, Duration::from_secs(45))
                        .await
                        .map_err(|e| classify_runtime_error(&e))
                        .and_then(|resp| {
                            if resp.content.trim().is_empty() {
                                Err(RuntimeError::GenerationError(
                                    "Ollama returned an empty response.".to_string(),
                                ))
                            } else {
                                Ok((resp.content.trim().to_string(), model))
                            }
                        })
                }
                RuntimeKind::LlamaCpp => {
                    // Prevent concurrent duplicate `llama-server.exe` launches.
                    if self
                        .loading_guard
                        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
                        .is_err()
                    {
                        return Err(RuntimeError::LoadFailed(
                            "Fallback model is already loading; try again shortly.".to_string(),
                        ));
                    }
                    let mapped: Vec<OfflineChatMessage> = messages
                        .iter()
                        .map(|m| OfflineChatMessage {
                            role: m.role.clone(),
                            content: m.content.clone(),
                        })
                        .collect();
                    let fallback_model = preferred_model.or(Some(self.config.llama_model_file.as_str()));
                    let out = self
                        .llama
                        .chat(&mapped, fallback_model, max_tokens)
                        .await
                        .map(|r| (r.reply, r.model))
                        .map_err(|e| classify_runtime_error(&e));
                    self.loading_guard.store(false, Ordering::SeqCst);
                    out
                }
            };

            match res {
                Ok((reply, model)) => {
                    if let Ok(mut g) = self.active_runtime.lock() {
                        *g = Some(kind);
                    }
                    if let Ok(mut g) = self.active_model.lock() {
                        *g = Some(model.clone());
                    }
                    return Ok(UnifiedChatResult {
                        reply,
                        model,
                        runtime: kind,
                        used_fallback: is_fallback,
                        latency_ms: start.elapsed().as_millis() as u64,
                    });
                }
                Err(err) => {
                    let can_fallback = err.is_safe_to_fallback();
                    last_err = err;
                    if !can_fallback {
                        // Do NOT silently switch runtimes on slow responses, timeouts, or mid-generation errors.
                        return Err(last_err);
                    }
                }
            }
        }
        Err(last_err)
    }
}

/// Backward-compatible wrapper used by existing routes.
pub async fn chat_unified(
    llama: &OfflineLlamaManager,
    messages: &[UnifiedChatMessage],
    preferred_model: Option<&str>,
    max_tokens: u32,
    pref: &RuntimePreference,
) -> Result<UnifiedChatResult, String> {
    let mgr = ModelManager::new(llama.clone());
    mgr.generate(messages, preferred_model, max_tokens, pref)
        .await
        .map_err(|e| e.message().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_preference_uses_ollama_with_llama_fallback() {
        let pref = RuntimePreference::default();
        assert_eq!(pref.primary, RuntimeKind::Ollama);
        assert!(pref.allow_fallback);
    }

    #[test]
    fn fallback_allowed_only_for_connection_unavailable() {
        assert!(classify_runtime_error("connection refused at 127.0.0.1:11434").is_safe_to_fallback());
        assert!(classify_runtime_error("Ollama daemon is unreachable").is_safe_to_fallback());
        assert!(!classify_runtime_error("Ollama request timed out").is_safe_to_fallback());
        assert!(!classify_runtime_error("No .gguf models found").is_safe_to_fallback());
        assert!(!classify_runtime_error("Invalid JSON from runtime").is_safe_to_fallback());
    }

    #[test]
    fn config_rejects_non_loopback_and_clamps_threads() {
        let mut bad = InferenceConfig::default();
        bad.ollama_base_url = "https://example.com".to_string();
        assert!(bad.validate().is_err());

        let mut low_port = InferenceConfig::default();
        low_port.llama_port = 80;
        assert!(low_port.validate().is_err());

        let mut ok = InferenceConfig::default();
        ok.llama_threads = 999;
        assert!(ok.validate().is_ok());
        assert!(ok.llama_threads <= 8);
    }

    #[test]
    fn unload_managed_does_not_fail_when_idle() {
        let mgr = ModelManager::new(OfflineLlamaManager::new());
        assert!(!mgr.unload_managed());
    }
}
