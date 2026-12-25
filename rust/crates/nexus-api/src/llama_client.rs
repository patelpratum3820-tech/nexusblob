//! Pure-Rust built-in `llama-server.exe` manager & loopback OpenAI-compatible client.
//!
//! Enables 100% offline chat directly from `.gguf` files in `backend/models/`
//! without requiring the user to install or launch Ollama separately.
//! Strictly bound to `127.0.0.1` with CPU thread caps so laptop CPUs stay responsive.

use http_body_util::{BodyExt, Full};
use hyper::body::Bytes;
use hyper::{Method, Request};
use hyper_util::rt::TokioIo;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::net::TcpStream;

pub const DEFAULT_LLAMA_PORT: u16 = 11435;
pub const DEFAULT_LLAMA_ADDR: &str = "127.0.0.1:11435";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LocalGgufModel {
    pub file_name: String,
    pub path: String,
    pub size_gb: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OfflineLlmStatus {
    pub available: bool,
    pub running: bool,
    pub exe_path: Option<String>,
    pub addr: String,
    pub active_model: Option<String>,
    pub models_dir: String,
    pub models: Vec<LocalGgufModel>,
    pub cpu_threads: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OfflineChatMessage {
    pub role: String,
    pub content: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OfflineChatResponse {
    pub reply: String,
    pub model: String,
    pub provider: String,
}

struct RunningLlama {
    child: Child,
    model_name: String,
    port: u16,
}

impl Drop for RunningLlama {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[derive(Clone, Default)]
pub struct OfflineLlamaManager {
    inner: Arc<Mutex<Option<RunningLlama>>>,
}

/// Cap CPU threads to leave headroom for Windows, browsers, and audio.
pub fn safe_cpu_threads() -> usize {
    let cores = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4);
    (cores / 2).clamp(1, 4)
}

/// Resolve `backend/models/` relative to the executable or current working directory.
pub fn resolve_models_dir() -> PathBuf {
    if let Ok(env_dir) = std::env::var("NEXUS_MODELS_DIR") {
        let p = PathBuf::from(env_dir);
        if p.is_dir() {
            return p;
        }
    }
    let cwd_candidate = PathBuf::from("backend").join("models");
    if cwd_candidate.is_dir() {
        return cwd_candidate;
    }
    if let Ok(exe) = std::env::current_exe() {
        // Handle `rust/target/release/nexus-api.exe`
        let mut cur = exe.parent();
        for _ in 0..5 {
            if let Some(dir) = cur {
                let cand = dir.join("backend").join("models");
                if cand.is_dir() {
                    return cand;
                }
                cur = dir.parent();
            } else {
                break;
            }
        }
    }
    cwd_candidate
}

/// Locate `llama-server.exe` locally (bundled folder, PATH, or WinGet package dir).
pub fn find_llama_server_exe() -> Option<PathBuf> {
    let exe_name = if cfg!(windows) {
        "llama-server.exe"
    } else {
        "llama-server"
    };

    // 1. Project-local `backend/bin/`
    for base in [PathBuf::from("backend").join("bin"), resolve_models_dir().parent().map(|p| p.join("bin")).unwrap_or_default()] {
        let cand = base.join(exe_name);
        if cand.is_file() {
            return Some(cand);
        }
    }

    // 2. PATH lookup
    if let Ok(path_var) = std::env::var("PATH") {
        let sep = if cfg!(windows) { ';' } else { ':' };
        for dir in path_var.split(sep) {
            if dir.trim().is_empty() {
                continue;
            }
            let cand = PathBuf::from(dir.trim()).join(exe_name);
            if cand.is_file() {
                return Some(cand);
            }
        }
    }

    // 3. WinGet package directory (works even before a shell/PATH restart)
    #[cfg(windows)]
    if let Ok(local_app_data) = std::env::var("LOCALAPPDATA") {
        let winget_pkgs = PathBuf::from(local_app_data)
            .join("Microsoft")
            .join("WinGet")
            .join("Packages");
        if let Ok(entries) = std::fs::read_dir(&winget_pkgs) {
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
                if name.starts_with("ggml.llamacpp") {
                    if let Some(found) = find_file_recursive(&entry.path(), exe_name, 3) {
                        return Some(found);
                    }
                }
            }
        }
        let winget_link = PathBuf::from(std::env::var("LOCALAPPDATA").unwrap_or_default())
            .join("Microsoft")
            .join("WinGet")
            .join("Links")
            .join(exe_name);
        if winget_link.is_file() {
            return Some(winget_link);
        }
    }

    None
}

#[cfg(windows)]
fn find_file_recursive(dir: &Path, target_name: &str, max_depth: usize) -> Option<PathBuf> {
    if max_depth == 0 {
        return None;
    }
    let entries = std::fs::read_dir(dir).ok()?;
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_file()
            && p.file_name()
                .map(|n| n.to_string_lossy().eq_ignore_ascii_case(target_name))
                .unwrap_or(false)
        {
            return Some(p);
        }
        if p.is_dir() {
            if let Some(found) = find_file_recursive(&p, target_name, max_depth - 1) {
                return Some(found);
            }
        }
    }
    None
}

pub fn list_local_gguf_models(models_dir: &Path) -> Vec<LocalGgufModel> {
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(models_dir) else {
        return out;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let ext_ok = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.eq_ignore_ascii_case("gguf"))
            .unwrap_or(false);
        if !ext_ok {
            continue;
        }
        let bytes = entry.metadata().map(|m| m.len()).unwrap_or(0);
        if bytes < 10_000_000 {
            continue;
        }
        let file_name = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        out.push(LocalGgufModel {
            file_name,
            path: path.to_string_lossy().to_string(),
            size_gb: ((bytes as f64 / 1_073_741_824.0) * 100.0).round() / 100.0,
        });
    }
    out.sort_by(|a, b| a.size_gb.partial_cmp(&b.size_gb).unwrap_or(std::cmp::Ordering::Equal));
    out
}

fn pick_default_model(models: &[LocalGgufModel], preferred: Option<&str>) -> Option<LocalGgufModel> {
    if let Some(pref) = preferred.map(str::trim).filter(|s| !s.is_empty()) {
        let pref_low = pref.to_ascii_lowercase();
        if let Some(m) = models
            .iter()
            .find(|m| m.file_name.to_ascii_lowercase() == pref_low)
        {
            return Some(m.clone());
        }
        // Fuzzy match like "gemma3:1b" -> "gemma3-1b.gguf"
        let normalized = pref_low.replace(':', "-");
        if let Some(m) = models
            .iter()
            .find(|m| m.file_name.to_ascii_lowercase().contains(&normalized))
        {
            return Some(m.clone());
        }
    }
    // Prefer gemma3-1b or qwen2.5-3b for balanced fast offline chat.
    for target in ["gemma3-1b.gguf", "qwen2.5-3b.gguf", "qwen2.5-0.5b.gguf"] {
        if let Some(m) = models
            .iter()
            .find(|m| m.file_name.eq_ignore_ascii_case(target))
        {
            return Some(m.clone());
        }
    }
    models.first().cloned()
}

async fn http_json(
    addr: &str,
    method: Method,
    path: &str,
    body: Option<Vec<u8>>,
    timeout: Duration,
) -> Result<(u16, Vec<u8>), String> {
    let stream = tokio::time::timeout(Duration::from_secs(3), TcpStream::connect(addr))
        .await
        .map_err(|_| format!("Timed out connecting to offline LLM at {addr}"))?
        .map_err(|e| format!("Offline LLM unreachable at {addr}: {e}"))?;
    let io = TokioIo::new(stream);
    let (mut sender, conn) = hyper::client::conn::http1::handshake(io)
        .await
        .map_err(|e| format!("Offline LLM handshake failed: {e}"))?;
    tokio::spawn(async move {
        let _ = conn.await;
    });
    let mut builder = Request::builder()
        .method(method)
        .uri(path)
        .header("host", addr);
    if body.is_some() {
        builder = builder.header("content-type", "application/json");
    }
    let req = builder
        .body(Full::new(Bytes::from(body.unwrap_or_default())))
        .map_err(|e| format!("Failed to build request: {e}"))?;
    let res = tokio::time::timeout(timeout, sender.send_request(req))
        .await
        .map_err(|_| "Offline LLM request timed out".to_string())?
        .map_err(|e| format!("Offline LLM request failed: {e}"))?;
    let status = res.status().as_u16();
    let bytes = tokio::time::timeout(timeout, res.into_body().collect())
        .await
        .map_err(|_| "Timed out reading offline LLM response".to_string())?
        .map_err(|e| format!("Failed to read offline LLM body: {e}"))?
        .to_bytes()
        .to_vec();
    Ok((status, bytes))
}

impl OfflineLlamaManager {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn status(&self) -> OfflineLlmStatus {
        let models_dir = resolve_models_dir();
        let models = list_local_gguf_models(&models_dir);
        let exe = find_llama_server_exe();
        let mut active_model = None;
        let mut running = false;
        let mut port = DEFAULT_LLAMA_PORT;
        if let Ok(mut guard) = self.inner.lock() {
            if let Some(ref mut proc_state) = *guard {
                match proc_state.child.try_wait() {
                    Ok(None) => {
                        running = true;
                        active_model = Some(proc_state.model_name.clone());
                        port = proc_state.port;
                    }
                    _ => {
                        *guard = None;
                    }
                }
            }
        }
        OfflineLlmStatus {
            available: exe.is_some(),
            running,
            exe_path: exe.map(|p| p.to_string_lossy().to_string()),
            addr: format!("127.0.0.1:{port}"),
            active_model,
            models_dir: models_dir.to_string_lossy().to_string(),
            models,
            cpu_threads: safe_cpu_threads(),
        }
    }

    pub fn stop(&self) -> bool {
        if let Ok(mut guard) = self.inner.lock() {
            if guard.take().is_some() {
                return true;
            }
        }
        false
    }

    pub async fn ensure_started(&self, preferred_model: Option<&str>) -> Result<(String, String), String> {
        let models_dir = resolve_models_dir();
        let models = list_local_gguf_models(&models_dir);
        let target = pick_default_model(&models, preferred_model)
            .ok_or_else(|| "No .gguf models found in backend/models/.".to_string())?;
        let addr = DEFAULT_LLAMA_ADDR.to_string();

        // Reuse already-running llama-server if same model is loaded and healthy.
        let already_same = {
            if let Ok(mut guard) = self.inner.lock() {
                if let Some(ref mut proc_state) = *guard {
                    match proc_state.child.try_wait() {
                        Ok(None) => proc_state.model_name.eq_ignore_ascii_case(&target.file_name),
                        _ => {
                            *guard = None;
                            false
                        }
                    }
                } else {
                    false
                }
            } else {
                false
            }
        };
        if already_same {
            if let Ok((200, _)) = http_json(&addr, Method::GET, "/health", None, Duration::from_secs(2)).await {
                return Ok((addr, target.file_name));
            }
        }

        let exe = find_llama_server_exe().ok_or_else(|| {
            "llama-server.exe not found. Install ggml.llamacpp or place llama-server.exe in backend/bin/.".to_string()
        })?;

        // Stop any previous owned llama-server cleanly before switching models.
        self.stop();

        let threads = safe_cpu_threads().to_string();
        let mut cmd = Command::new(&exe);
        cmd.args([
            "-m",
            &target.path,
            "--host",
            "127.0.0.1",
            "--port",
            &DEFAULT_LLAMA_PORT.to_string(),
            "-t",
            &threads,
            "-c",
            "2048",
            "--no-webui",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());

        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }

        let child = cmd
            .spawn()
            .map_err(|e| format!("Failed to start llama-server.exe: {e}"))?;

        if let Ok(mut guard) = self.inner.lock() {
            *guard = Some(RunningLlama {
                child,
                model_name: target.file_name.clone(),
                port: DEFAULT_LLAMA_PORT,
            });
        }

        // Wait up to 30 seconds for model weights to load into RAM and `/health` to return 200.
        for _ in 0..60 {
            tokio::time::sleep(Duration::from_millis(500)).await;
            if let Ok((200, _)) = http_json(&addr, Method::GET, "/health", None, Duration::from_secs(2)).await {
                return Ok((addr, target.file_name));
            }
        }
        Err(format!(
            "Offline model {} is still loading or failed to start at {addr}.",
            target.file_name
        ))
    }

    pub async fn chat(
        &self,
        messages: &[OfflineChatMessage],
        preferred_model: Option<&str>,
        max_tokens: u32,
    ) -> Result<OfflineChatResponse, String> {
        let (addr, model_name) = self.ensure_started(preferred_model).await?;
        let payload = json!({
            "model": model_name,
            "messages": messages,
            "temperature": 0.4,
            "max_tokens": max_tokens.clamp(32, 1024),
            "stream": false
        });
        let body = serde_json::to_vec(&payload).map_err(|e| format!("JSON encode error: {e}"))?;
        let (status, resp_bytes) = http_json(
            &addr,
            Method::POST,
            "/v1/chat/completions",
            Some(body),
            Duration::from_secs(90),
        )
        .await?;
        if status != 200 {
            let txt = String::from_utf8_lossy(&resp_bytes);
            return Err(format!("Offline LLM returned HTTP {status}: {txt}"));
        }
        let parsed: Value = serde_json::from_slice(&resp_bytes)
            .map_err(|e| format!("Invalid JSON from offline LLM: {e}"))?;
        let reply = parsed["choices"][0]["message"]["content"]
            .as_str()
            .unwrap_or("")
            .trim()
            .to_string();
        if reply.is_empty() {
            return Err("Offline LLM returned an empty response.".to_string());
        }
        Ok(OfflineChatResponse {
            reply,
            model: model_name,
            provider: "llama_cpp_offline".to_string(),
        })
    }

    /// Stream tokens from `llama-server.exe` `/v1/chat/completions` (`"stream": true`),
    /// emitting parsed SSE delta chunks through `on_token`.
    pub async fn stream_chat<F>(
        &self,
        messages: &[OfflineChatMessage],
        preferred_model: Option<&str>,
        max_tokens: u32,
        mut on_token: F,
    ) -> Result<OfflineChatResponse, String>
    where
        F: FnMut(&str),
    {
        let (addr, model_name) = self.ensure_started(preferred_model).await?;
        let payload = json!({
            "model": model_name,
            "messages": messages,
            "temperature": 0.4,
            "max_tokens": max_tokens.clamp(32, 1024),
            "stream": true
        });
        let body = serde_json::to_vec(&payload).map_err(|e| format!("JSON encode error: {e}"))?;
        let stream = tokio::time::timeout(Duration::from_secs(3), TcpStream::connect(&addr))
            .await
            .map_err(|_| format!("Timed out connecting to offline LLM at {addr}"))?
            .map_err(|e| format!("Offline LLM unreachable at {addr}: {e}"))?;
        let io = TokioIo::new(stream);
        let (mut sender, conn) = hyper::client::conn::http1::handshake(io)
            .await
            .map_err(|e| format!("Offline LLM handshake failed: {e}"))?;
        tokio::spawn(async move {
            let _ = conn.await;
        });
        let req = Request::builder()
            .method(Method::POST)
            .uri("/v1/chat/completions")
            .header("host", &addr)
            .header("content-type", "application/json")
            .body(Full::new(Bytes::from(body)))
            .map_err(|e| format!("Failed to build streaming request: {e}"))?;
        let mut res = tokio::time::timeout(Duration::from_secs(90), sender.send_request(req))
            .await
            .map_err(|_| "Offline LLM stream timed out".to_string())?
            .map_err(|e| format!("Offline LLM stream failed: {e}"))?;
        if res.status().as_u16() != 200 {
            return Err(format!("Offline LLM stream returned HTTP {}", res.status().as_u16()));
        }

        let mut full_reply = String::new();
        let mut buf = String::new();
        while let Some(frame_res) = res.frame().await {
            let frame = frame_res.map_err(|e| format!("Stream read error: {e}"))?;
            if let Some(chunk) = frame.data_ref() {
                buf.push_str(&String::from_utf8_lossy(chunk));
                while let Some(nl) = buf.find('\n') {
                    let line = buf[..nl].trim().to_string();
                    buf.drain(..=nl);
                    if let Some(data) = line.strip_prefix("data:") {
                        let d = data.trim();
                        if d == "[DONE]" {
                            continue;
                        }
                        if let Ok(val) = serde_json::from_str::<Value>(d) {
                            if let Some(delta) = val["choices"][0]["delta"]["content"].as_str() {
                                if !delta.is_empty() {
                                    full_reply.push_str(delta);
                                    on_token(delta);
                                }
                            }
                        }
                    }
                }
            }
        }
        Ok(OfflineChatResponse {
            reply: full_reply.trim().to_string(),
            model: model_name,
            provider: "llama_cpp_offline".to_string(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cpu_threads_stay_bounded() {
        let t = safe_cpu_threads();
        assert!(t >= 1 && t <= 4);
    }

    #[test]
    fn pick_default_prefers_fast_gemma_or_qwen() {
        let models = vec![
            LocalGgufModel {
                file_name: "qwen2.5-coder-7b.gguf".into(),
                path: "x".into(),
                size_gb: 4.36,
            },
            LocalGgufModel {
                file_name: "gemma3-1b.gguf".into(),
                path: "y".into(),
                size_gb: 0.75,
            },
        ];
        let chosen = pick_default_model(&models, None).unwrap();
        assert_eq!(chosen.file_name, "gemma3-1b.gguf");
        let fuzzy = pick_default_model(&models, Some("qwen2.5-coder:7b")).unwrap();
        assert_eq!(fuzzy.file_name, "qwen2.5-coder-7b.gguf");
    }
}
