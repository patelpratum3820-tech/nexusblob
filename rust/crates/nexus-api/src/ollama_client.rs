//! Pure-Rust Ollama loopback HTTP/1.1 client (Step 6.2).
//!
//! Talks directly to `127.0.0.1:11434` (or `NEXUS_OLLAMA_HOST`) using `hyper`
//! with zero Python dependency and zero extra crates.

use http_body_util::{BodyExt, Full};
use hyper::body::Bytes;
use hyper::{Method, Request};
use hyper_util::rt::TokioIo;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::time::Duration;
use tokio::net::TcpStream;

pub const DEFAULT_OLLAMA_ADDR: &str = "127.0.0.1:11434";
/// Preferred default local model for structured action planning when installed.
pub const DEFAULT_PLANNER_MODEL: &str = "qwen3:4b";

/// Select the best installed non-vision, non-embedding text model for planning.
/// Order: explicit `override_model` (if installed) -> `DEFAULT_PLANNER_MODEL` (`qwen3:4b`,
/// if installed) -> first installed text model. Never triggers downloads.
pub fn select_preferred_planner_model(
    models: &[OllamaModelInfo],
    override_model: Option<&str>,
) -> Option<String> {
    let is_non_text = |name: &str| {
        let low = name.to_ascii_lowercase();
        low.contains("embed")
            || low.contains("-vl")
            || low.contains("llava")
            || low.contains("vision")
    };
    if let Some(pref) = override_model.map(str::trim).filter(|s| !s.is_empty()) {
        if let Some(found) = models.iter().find(|m| m.name.eq_ignore_ascii_case(pref)) {
            return Some(found.name.clone());
        }
    }
    if let Some(default_found) = models
        .iter()
        .find(|m| m.name.eq_ignore_ascii_case(DEFAULT_PLANNER_MODEL))
    {
        return Some(default_found.name.clone());
    }
    models
        .iter()
        .find(|m| !is_non_text(&m.name))
        .map(|m| m.name.clone())
}

pub fn configured_ollama_addr() -> String {
    std::env::var("OLLAMA_HOST")
        .ok()
        .map(|s| {
            let trimmed = s.trim();
            let without_scheme = trimmed
                .strip_prefix("http://")
                .or_else(|| trimmed.strip_prefix("https://"))
                .unwrap_or(trimmed);
            without_scheme.trim_end_matches('/').to_string()
        })
        .filter(|s| !s.is_empty() && (s.starts_with("127.0.0.1") || s.starts_with("localhost")))
        .unwrap_or_else(|| DEFAULT_OLLAMA_ADDR.to_string())
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OllamaModelInfo {
    pub name: String,
    pub size_bytes: u64,
    pub parameter_size: Option<String>,
    pub family: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OllamaChatMessage {
    pub role: String,
    pub content: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OllamaChatRequest {
    pub model: String,
    pub messages: Vec<OllamaChatMessage>,
    #[serde(default)]
    pub stream: bool,
    pub format: Option<Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OllamaChatResponse {
    pub model: String,
    pub content: String,
    pub done: bool,
    pub eval_count: Option<i64>,
    pub tokens_per_second: Option<f64>,
}

async fn send_json(
    addr: &str,
    method: Method,
    path: &str,
    body: Option<Vec<u8>>,
    timeout: Duration,
) -> Result<(u16, Vec<u8>), String> {
    let connect = tokio::time::timeout(timeout, TcpStream::connect(addr))
        .await
        .map_err(|_| format!("Timed out connecting to Ollama at {addr}"))?
        .map_err(|e| format!("Failed to connect to Ollama at {addr}: {e}"))?;

    let io = TokioIo::new(connect);
    let (mut sender, conn) = hyper::client::conn::http1::handshake(io)
        .await
        .map_err(|e| format!("Ollama HTTP handshake failed: {e}"))?;

    tokio::spawn(async move {
        let _ = conn.await;
    });

    let payload = body.unwrap_or_default();
    let req = Request::builder()
        .method(method)
        .uri(path)
        .header("Host", addr)
        .header("Content-Type", "application/json")
        .body(Full::new(Bytes::from(payload)))
        .map_err(|e| format!("Failed to build Ollama request: {e}"))?;

    let res = tokio::time::timeout(timeout, sender.send_request(req))
        .await
        .map_err(|_| "Ollama request timed out".to_string())?
        .map_err(|e| format!("Ollama request failed: {e}"))?;

    let status = res.status().as_u16();
    let bytes = res
        .into_body()
        .collect()
        .await
        .map_err(|e| format!("Failed to read Ollama response body: {e}"))?
        .to_bytes()
        .to_vec();
    Ok((status, bytes))
}

/// List actually installed local models from Ollama `/api/tags`.
pub async fn list_installed_models(addr: &str) -> Result<Vec<OllamaModelInfo>, String> {
    let (status, bytes) = send_json(addr, Method::GET, "/api/tags", None, Duration::from_secs(5)).await?;
    if status != 200 {
        return Err(format!("Ollama /api/tags returned HTTP {status}"));
    }
    let val: Value = serde_json::from_slice(&bytes)
        .map_err(|e| format!("Invalid JSON from Ollama /api/tags: {e}"))?;
    let mut out = Vec::new();
    if let Some(arr) = val.get("models").and_then(Value::as_array) {
        for item in arr {
            let name = match item.get("name").and_then(Value::as_str) {
                Some(n) if !n.is_empty() => n.to_string(),
                _ => continue,
            };
            let size_bytes = item.get("size").and_then(Value::as_u64).unwrap_or(0);
            let details = item.get("details");
            let parameter_size = details
                .and_then(|d| d.get("parameter_size"))
                .and_then(Value::as_str)
                .map(ToString::to_string);
            let family = details
                .and_then(|d| d.get("family"))
                .and_then(Value::as_str)
                .map(ToString::to_string);
            out.push(OllamaModelInfo {
                name,
                size_bytes,
                parameter_size,
                family,
            });
        }
    }
    Ok(out)
}

/// Run a non-streaming local chat completion via Ollama `/api/chat`.
pub async fn chat_once(
    addr: &str,
    req: &OllamaChatRequest,
) -> Result<OllamaChatResponse, String> {
    chat_once_with_timeout(addr, req, Duration::from_secs(120)).await
}

/// Run a non-streaming local chat completion with a custom timeout.
pub async fn chat_once_with_timeout(
    addr: &str,
    req: &OllamaChatRequest,
    timeout: Duration,
) -> Result<OllamaChatResponse, String> {
    let mut body_val = serde_json::json!({
        "model": req.model,
        "messages": req.messages,
        "stream": false,
    });
    if let Some(ref fmt) = req.format {
        body_val["format"] = fmt.clone();
    }
    let body = serde_json::to_vec(&body_val).map_err(|e| e.to_string())?;
    let (status, bytes) = send_json(addr, Method::POST, "/api/chat", Some(body), timeout).await?;
    if status != 200 {
        let text = String::from_utf8_lossy(&bytes);
        return Err(format!("Ollama /api/chat returned HTTP {status}: {text}"));
    }
    let val: Value = serde_json::from_slice(&bytes)
        .map_err(|e| format!("Invalid JSON from Ollama /api/chat: {e}"))?;
    let content = val
        .get("message")
        .and_then(|m| m.get("content"))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let eval_count = val.get("eval_count").and_then(Value::as_i64);
    let eval_duration_ns = val.get("eval_duration").and_then(Value::as_f64);
    let tokens_per_second = match (eval_count, eval_duration_ns) {
        (Some(c), Some(ns)) if ns > 0.0 => Some(((c as f64) / (ns / 1e9) * 10.0).round() / 10.0),
        _ => None,
    };
    Ok(OllamaChatResponse {
        model: val
            .get("model")
            .and_then(Value::as_str)
            .unwrap_or(&req.model)
            .to_string(),
        content,
        done: val.get("done").and_then(Value::as_bool).unwrap_or(true),
        eval_count,
        tokens_per_second,
    })
}

/// Run a low-variance JSON-mode chat completion (`temperature: 0.0`, `format: "json"`)
/// for repeatable benchmarking and structured planning. Never pulls or unloads models.
pub async fn chat_once_deterministic(
    addr: &str,
    model: &str,
    messages: Vec<OllamaChatMessage>,
    timeout: Duration,
) -> Result<OllamaChatResponse, String> {
    chat_once_with_schema_and_keep_alive(
        addr,
        model,
        messages,
        Value::String("json".into()),
        None,
        timeout,
    )
    .await
}

/// Low-variance JSON-mode chat completion with explicit slot `keep_alive`.
pub async fn chat_once_deterministic_with_keep_alive(
    addr: &str,
    model: &str,
    messages: Vec<OllamaChatMessage>,
    keep_alive: Option<&str>,
    timeout: Duration,
) -> Result<OllamaChatResponse, String> {
    chat_once_with_schema_and_keep_alive(
        addr,
        model,
        messages,
        Value::String("json".into()),
        keep_alive,
        timeout,
    )
    .await
}

/// Run a low-variance structured chat completion constrained by an explicit JSON Schema
/// (e.g., `enum` allowlists for fixed recipe/app selection). Verified on Ollama 0.40.3.
/// Never pulls or unloads models.
pub async fn chat_once_with_schema(
    addr: &str,
    model: &str,
    messages: Vec<OllamaChatMessage>,
    format_schema: Value,
    timeout: Duration,
) -> Result<OllamaChatResponse, String> {
    chat_once_with_schema_and_keep_alive(addr, model, messages, format_schema, None, timeout).await
}

/// Same as `chat_once_with_schema`, optionally passing Ollama `keep_alive` (e.g. `"5m"`).
/// Never pulls or unloads external models.
pub async fn chat_once_with_schema_and_keep_alive(
    addr: &str,
    model: &str,
    messages: Vec<OllamaChatMessage>,
    format_schema: Value,
    keep_alive: Option<&str>,
    timeout: Duration,
) -> Result<OllamaChatResponse, String> {
    let mut body_val = serde_json::json!({
        "model": model,
        "messages": messages,
        "stream": false,
        "think": false,
        "format": format_schema,
        "options": {
            "temperature": 0.0,
            "num_predict": 160
        }
    });
    if let Some(ka) = keep_alive.map(str::trim).filter(|s| !s.is_empty()) {
        body_val["keep_alive"] = Value::String(ka.to_string());
    }
    let body = serde_json::to_vec(&body_val).map_err(|e| e.to_string())?;
    let (status, bytes) = send_json(addr, Method::POST, "/api/chat", Some(body), timeout).await?;
    if status != 200 {
        let text = String::from_utf8_lossy(&bytes);
        return Err(format!("Ollama /api/chat returned HTTP {status}: {text}"));
    }
    let val: Value = serde_json::from_slice(&bytes)
        .map_err(|e| format!("Invalid JSON from Ollama /api/chat: {e}"))?;
    let content = val
        .get("message")
        .and_then(|m| m.get("content"))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let eval_count = val.get("eval_count").and_then(Value::as_i64);
    let eval_duration_ns = val.get("eval_duration").and_then(Value::as_f64);
    let tokens_per_second = match (eval_count, eval_duration_ns) {
        (Some(c), Some(ns)) if ns > 0.0 => Some(((c as f64) / (ns / 1e9) * 10.0).round() / 10.0),
        _ => None,
    };
    let used_model = val
        .get("model")
        .and_then(Value::as_str)
        .unwrap_or(model)
        .to_string();
    record_nexus_managed_model(&used_model);
    Ok(OllamaChatResponse {
        model: used_model,
        content,
        done: val.get("done").and_then(Value::as_bool).unwrap_or(true),
        eval_count,
        tokens_per_second,
    })
}

/// Persist the last model loaded by NexusBlob into `backend/data/nexus_managed_model.json`
/// so the Python Ollama sidecar recognizes its own resident model across restarts.
/// Best-effort only: never blocks or fails inference.
pub fn record_nexus_managed_model(model_name: &str) {
    let clean = model_name.trim();
    if clean.is_empty() {
        return;
    }
    let path = std::env::var("NEXUS_MANAGED_MODEL_STATE_PATH")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|_| std::path::PathBuf::from("backend/data/nexus_managed_model.json"));
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let now_s = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0);
    let payload = serde_json::json!({
        "model": clean,
        "updated_at": now_s,
    });
    if let Ok(bytes) = serde_json::to_vec(&payload) {
        let _ = std::fs::write(path, bytes);
    }
}

/// Check if Ollama loopback daemon is reachable right now.
pub async fn check_health(addr: &str) -> bool {
    matches!(
        send_json(addr, Method::GET, "/api/tags", None, Duration::from_secs(2)).await,
        Ok((200, _))
    )
}

/// Start a streaming `/api/chat` request and emit Server-Sent Event frames (`data: {...}\n\n`).
///
/// Uses a bounded `tokio::sync::mpsc` channel so backpressure is respected and the
/// upstream Ollama socket closes automatically when the client disconnects.
pub async fn start_chat_sse_stream(
    addr: String,
    req: OllamaChatRequest,
) -> Result<tokio::sync::mpsc::Receiver<Result<Bytes, std::convert::Infallible>>, String> {
    let connect = tokio::time::timeout(Duration::from_secs(5), TcpStream::connect(&addr))
        .await
        .map_err(|_| format!("Timed out connecting to Ollama at {addr}"))?
        .map_err(|e| format!("Failed to connect to Ollama at {addr}: {e}"))?;

    let io = TokioIo::new(connect);
    let (mut sender, conn) = hyper::client::conn::http1::handshake(io)
        .await
        .map_err(|e| format!("Ollama HTTP handshake failed: {e}"))?;

    tokio::spawn(async move {
        let _ = conn.await;
    });

    let mut body_val = serde_json::json!({
        "model": req.model,
        "messages": req.messages,
        "stream": true,
    });
    if let Some(ref fmt) = req.format {
        body_val["format"] = fmt.clone();
    }
    let body = serde_json::to_vec(&body_val).map_err(|e| e.to_string())?;
    let http_req = Request::builder()
        .method(Method::POST)
        .uri("/api/chat")
        .header("Host", &addr)
        .header("Content-Type", "application/json")
        .body(Full::new(Bytes::from(body)))
        .map_err(|e| format!("Failed to build Ollama stream request: {e}"))?;

    let res = tokio::time::timeout(Duration::from_secs(15), sender.send_request(http_req))
        .await
        .map_err(|_| "Ollama stream request timed out".to_string())?
        .map_err(|e| format!("Ollama stream request failed: {e}"))?;

    if !res.status().is_success() {
        return Err(format!("Ollama /api/chat returned HTTP {}", res.status()));
    }

    let (tx, rx) = tokio::sync::mpsc::channel(32);
    let mut incoming = res.into_body();
    tokio::spawn(async move {
        let mut buf = String::new();
        while let Some(frame_res) = incoming.frame().await {
            let chunk = match frame_res {
                Ok(frame) => match frame.into_data() {
                    Ok(bytes) => bytes,
                    Err(_) => continue,
                },
                Err(err) => {
                    let err_event = serde_json::json!({ "error": err.to_string(), "done": true });
                    let _ = tx
                        .send(Ok(Bytes::from(format!("data: {err_event}\n\n"))))
                        .await;
                    break;
                }
            };
            buf.push_str(&String::from_utf8_lossy(&chunk));
            while let Some(nl) = buf.find('\n') {
                let line = buf[..nl].trim().to_string();
                buf.drain(..=nl);
                if line.is_empty() {
                    continue;
                }
                let out_frame = format!("data: {line}\n\n");
                if tx.send(Ok(Bytes::from(out_frame))).await.is_err() {
                    return; // Client disconnected.
                }
            }
        }
        let leftover = buf.trim();
        if !leftover.is_empty() {
            let _ = tx
                .send(Ok(Bytes::from(format!("data: {leftover}\n\n"))))
                .await;
        }
        let _ = tx.send(Ok(Bytes::from("data: [DONE]\n\n"))).await;
    });

    Ok(rx)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_ollama_addr_is_loopback() {
        let addr = configured_ollama_addr();
        assert!(addr.starts_with("127.0.0.1") || addr.starts_with("localhost"));
    }

    #[tokio::test]
    async fn unreachable_port_returns_clean_error() {
        let res = list_installed_models("127.0.0.1:1").await;
        assert!(res.is_err());
    }

    #[test]
    fn select_preferred_planner_model_prefers_override_then_qwen3_4b_then_text_fallback() {
        let m = |name: &str| OllamaModelInfo {
            name: name.to_string(),
            size_bytes: 0,
            parameter_size: None,
            family: None,
        };
        let models = vec![
            m("nomic-embed-text:latest"),
            m("qwen3-vl:2b"),
            m("gemma3:1b"),
            m("qwen3:4b"),
        ];
        // Explicit override wins when installed.
        assert_eq!(
            select_preferred_planner_model(&models, Some("gemma3:1b")).as_deref(),
            Some("gemma3:1b")
        );
        // Without override, prefers qwen3:4b when installed.
        assert_eq!(
            select_preferred_planner_model(&models, None).as_deref(),
            Some("qwen3:4b")
        );
        // Missing override falls back to qwen3:4b when installed.
        assert_eq!(
            select_preferred_planner_model(&models, Some("missing:model")).as_deref(),
            Some("qwen3:4b")
        );
        // When qwen3:4b is not installed, falls back gracefully to first non-vision text model.
        let without_4b = vec![m("nomic-embed-text:latest"), m("qwen3-vl:2b"), m("gemma3:1b")];
        assert_eq!(
            select_preferred_planner_model(&without_4b, None).as_deref(),
            Some("gemma3:1b")
        );
    }
}
