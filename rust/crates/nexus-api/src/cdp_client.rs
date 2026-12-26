//! Pure-Rust loopback Chrome/Edge CDP discovery & tab control client (Step 6.3).
//!
//! Strictly loopback-bound (`127.0.0.1:<port>`). Never accepts public hosts or
//! non-HTTPS navigation URLs. Uses `hyper` + `hyper-util` with zero extra crates.

use http_body_util::{BodyExt, Full};
use hyper::body::Bytes;
use hyper::{Method, Request};
use hyper_util::rt::TokioIo;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::time::Duration;
use tokio::net::TcpStream;

pub const DEFAULT_CDP_PORT: u16 = 9222;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CdpStatus {
    pub connected: bool,
    pub port: u16,
    pub browser: Option<String>,
    pub protocol_version: Option<String>,
    pub websocket_debugger_url: Option<String>,
    pub engine: String,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CdpTabInfo {
    pub id: String,
    pub title: String,
    pub url: String,
    #[serde(rename = "type")]
    pub target_type: String,
}

fn validate_cdp_port(port: u16) -> Result<u16, String> {
    if port < 1024 {
        return Err("CDP port must be >= 1024".into());
    }
    Ok(port)
}

pub fn validate_https_url(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 2048 {
        return Err("URL must be between 1 and 2048 characters".into());
    }
    if !trimmed.starts_with("https://") {
        return Err("Only https:// URLs are permitted for browser automation".into());
    }
    if trimmed.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err("URL must not contain whitespace or control characters".into());
    }
    Ok(trimmed.to_string())
}

/// Validate a URL strictly to `http://` or `https://` with a non-empty host.
/// Explicitly rejects `file://`, `javascript:`, `data:`, `vbscript:`, `chrome://`,
/// `about:`, whitespace/control chars, and oversized URLs.
pub fn validate_http_or_https_url(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 2048 {
        return Err("URL must be between 1 and 2048 characters".into());
    }
    if trimmed.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err("URL must not contain whitespace or control characters".into());
    }
    let low = trimmed.to_ascii_lowercase();
    let rest = if let Some(r) = low.strip_prefix("https://") {
        r
    } else if let Some(r) = low.strip_prefix("http://") {
        r
    } else {
        return Err(
            "Only http:// or https:// URLs are permitted (blocked unsafe scheme).".into(),
        );
    };
    let host = rest
        .split(&['/', '?', '#'][..])
        .next()
        .unwrap_or("")
        .trim();
    if host.is_empty() || host.contains('@') {
        return Err("URL must include a valid host without embedded credentials.".into());
    }
    Ok(trimmed.to_string())
}

/// Strictly validate a CDP `webSocketDebuggerUrl` so NexusBlob never connects
/// to an unexpected host, mismatched port, or path-traversal endpoint.
pub fn validate_cdp_ws_url(raw: &str, expected_port: u16) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err("Invalid CDP WebSocket URL.".into());
    }
    if trimmed.contains('@') || trimmed.contains("..") {
        return Err("CDP WebSocket URL contains disallowed characters.".into());
    }
    let prefix_ip = format!("ws://127.0.0.1:{expected_port}/devtools/");
    let prefix_lh = format!("ws://localhost:{expected_port}/devtools/");
    if !trimmed.starts_with(&prefix_ip) && !trimmed.starts_with(&prefix_lh) {
        return Err(format!(
            "CDP WebSocket URL must bind strictly to loopback port {expected_port} under /devtools/."
        ));
    }
    Ok(trimmed.to_string())
}

/// Verify an HTTP/WebSocket Origin header belongs strictly to loopback (or is absent for native clients).
pub fn is_cdp_origin_allowed(origin: Option<&str>) -> bool {
    match origin.map(str::trim).filter(|s| !s.is_empty()) {
        None => true,
        Some(o) => {
            o.starts_with("http://127.0.0.1:")
                || o.starts_with("http://localhost:")
                || o == "http://127.0.0.1"
                || o == "http://localhost"
        }
    }
}

/// Redact sensitive OAuth/session/API-key query parameters from tab URLs before
/// exposing them to AI prompts or logs.
pub fn sanitize_tab_url(raw: &str) -> String {
    let Some(q_idx) = raw.find('?') else {
        return raw.to_string();
    };
    let (base, rest) = raw.split_at(q_idx);
    let query = &rest[1..];
    const SECRET_KEYS: &[&str] = &[
        "access_token",
        "id_token",
        "refresh_token",
        "token",
        "api_key",
        "apikey",
        "key",
        "secret",
        "password",
        "session",
        "code",
        "cookie",
    ];
    let parts: Vec<String> = query
        .split('&')
        .map(|pair| {
            if let Some((k, _v)) = pair.split_once('=') {
                let kl = k.to_ascii_lowercase();
                if SECRET_KEYS.iter().any(|s| kl == *s) {
                    return format!("{k}=[REDACTED]");
                }
            }
            pair.to_string()
        })
        .collect();
    format!("{base}?{}", parts.join("&"))
}

async fn cdp_request(port: u16, method: Method, path: &str) -> Result<(u16, Vec<u8>), String> {
    let p = validate_cdp_port(port)?;
    let addr = format!("127.0.0.1:{p}");
    let stream = tokio::time::timeout(Duration::from_secs(3), TcpStream::connect(&addr))
        .await
        .map_err(|_| format!("Timed out connecting to CDP at {addr}"))?
        .map_err(|e| format!("CDP not reachable at {addr}: {e}"))?;

    let io = TokioIo::new(stream);
    let (mut sender, conn) = hyper::client::conn::http1::handshake(io)
        .await
        .map_err(|e| format!("CDP HTTP handshake failed: {e}"))?;
    tokio::spawn(async move {
        let _ = conn.await;
    });

    let req = Request::builder()
        .method(method)
        .uri(path)
        .header("Host", &addr)
        .body(Full::new(Bytes::new()))
        .map_err(|e| format!("Failed to build CDP request: {e}"))?;

    let res = tokio::time::timeout(Duration::from_secs(5), sender.send_request(req))
        .await
        .map_err(|_| "CDP request timed out".to_string())?
        .map_err(|e| format!("CDP request failed: {e}"))?;

    let status = res.status().as_u16();
    let bytes = res
        .into_body()
        .collect()
        .await
        .map_err(|e| format!("Failed to read CDP body: {e}"))?
        .to_bytes()
        .to_vec();
    Ok((status, bytes))
}

pub async fn get_status(port: u16) -> CdpStatus {
    match cdp_request(port, Method::GET, "/json/version").await {
        Ok((200, bytes)) => {
            let val: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
            let raw_ws = val.get("webSocketDebuggerUrl").and_then(Value::as_str);
            let verified_ws = match raw_ws {
                Some(ws) => match validate_cdp_ws_url(ws, port) {
                    Ok(valid) => Some(valid),
                    Err(err) => {
                        return CdpStatus {
                            connected: false,
                            port,
                            browser: None,
                            protocol_version: None,
                            websocket_debugger_url: None,
                            engine: "rust".into(),
                            error: Some(format!("Rejected untrusted CDP endpoint: {err}")),
                        };
                    }
                },
                None => None,
            };
            CdpStatus {
                connected: true,
                port,
                browser: val.get("Browser").and_then(Value::as_str).map(ToString::to_string),
                protocol_version: val
                    .get("Protocol-Version")
                    .and_then(Value::as_str)
                    .map(ToString::to_string),
                websocket_debugger_url: verified_ws,
                engine: "rust".into(),
                error: None,
            }
        }
        Ok((status, _)) => CdpStatus {
            connected: false,
            port,
            browser: None,
            protocol_version: None,
            websocket_debugger_url: None,
            engine: "rust".into(),
            error: Some(format!("CDP returned HTTP {status}")),
        },
        Err(err) => CdpStatus {
            connected: false,
            port,
            browser: None,
            protocol_version: None,
            websocket_debugger_url: None,
            engine: "rust".into(),
            error: Some(err),
        },
    }
}

pub async fn list_tabs(port: u16) -> Result<Vec<CdpTabInfo>, String> {
    let (status, bytes) = cdp_request(port, Method::GET, "/json/list").await?;
    if status != 200 {
        return Err(format!("CDP /json/list returned HTTP {status}"));
    }
    let arr: Vec<Value> = serde_json::from_slice(&bytes)
        .map_err(|e| format!("Invalid JSON from CDP /json/list: {e}"))?;
    let mut tabs = Vec::new();
    for item in arr {
        let target_type = item
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        if target_type != "page" {
            continue;
        }
        tabs.push(CdpTabInfo {
            id: item.get("id").and_then(Value::as_str).unwrap_or_default().to_string(),
            title: item.get("title").and_then(Value::as_str).unwrap_or_default().to_string(),
            url: sanitize_tab_url(item.get("url").and_then(Value::as_str).unwrap_or_default()),
            target_type,
        });
    }
    Ok(tabs)
}

pub async fn open_tab(port: u16, url: &str) -> Result<CdpTabInfo, String> {
    let safe_url = validate_https_url(url)?;
    let path = format!("/json/new?{safe_url}");
    let (status, bytes) = cdp_request(port, Method::PUT, &path).await?;
    if status != 200 {
        return Err(format!("CDP /json/new returned HTTP {status}"));
    }
    let item: Value = serde_json::from_slice(&bytes)
        .map_err(|e| format!("Invalid JSON from CDP /json/new: {e}"))?;
    Ok(CdpTabInfo {
        id: item.get("id").and_then(Value::as_str).unwrap_or_default().to_string(),
        title: item.get("title").and_then(Value::as_str).unwrap_or_default().to_string(),
        url: item.get("url").and_then(Value::as_str).unwrap_or_default().to_string(),
        target_type: item.get("type").and_then(Value::as_str).unwrap_or("page").to_string(),
    })
}

/// Open a new browser tab to a validated `http://` or `https://` URL.
pub async fn open_tab_http_or_https(port: u16, url: &str) -> Result<CdpTabInfo, String> {
    let safe_url = validate_http_or_https_url(url)?;
    let path = format!("/json/new?{safe_url}");
    let (status, bytes) = cdp_request(port, Method::PUT, &path).await?;
    if status != 200 {
        return Err(format!("CDP /json/new returned HTTP {status}"));
    }
    let item: Value = serde_json::from_slice(&bytes)
        .map_err(|e| format!("Invalid JSON from CDP /json/new: {e}"))?;
    Ok(CdpTabInfo {
        id: item.get("id").and_then(Value::as_str).unwrap_or_default().to_string(),
        title: item.get("title").and_then(Value::as_str).unwrap_or_default().to_string(),
        url: sanitize_tab_url(item.get("url").and_then(Value::as_str).unwrap_or_default()),
        target_type: item.get("type").and_then(Value::as_str).unwrap_or("page").to_string(),
    })
}

/// Open a new blank browser tab (`about:blank`) without allowing arbitrary user schemes.
pub async fn open_blank_tab(port: u16) -> Result<CdpTabInfo, String> {
    let (status, bytes) = cdp_request(port, Method::PUT, "/json/new?about:blank").await?;
    if status != 200 {
        return Err(format!("CDP /json/new returned HTTP {status}"));
    }
    let item: Value = serde_json::from_slice(&bytes)
        .map_err(|e| format!("Invalid JSON from CDP /json/new: {e}"))?;
    Ok(CdpTabInfo {
        id: item.get("id").and_then(Value::as_str).unwrap_or_default().to_string(),
        title: item.get("title").and_then(Value::as_str).unwrap_or_default().to_string(),
        url: sanitize_tab_url(item.get("url").and_then(Value::as_str).unwrap_or_default()),
        target_type: item.get("type").and_then(Value::as_str).unwrap_or("page").to_string(),
    })
}

/// Navigate an existing tab to a validated `http://` or `https://` URL via CDP `Page.navigate`.
pub async fn navigate_tab_url(port: u16, target_id: &str, url: &str) -> Result<(), String> {
    let safe_url = validate_http_or_https_url(url)?;
    let ws = get_tab_ws_url(port, target_id).await?;
    let res = cdp_ws_call(
        &ws,
        port,
        "Page.navigate",
        serde_json::json!({ "url": safe_url }),
    )
    .await?;
    if let Some(err_text) = res.get("errorText").and_then(Value::as_str) {
        if !err_text.is_empty() {
            return Err(format!("CDP Page.navigate error: {err_text}"));
        }
    }
    Ok(())
}

pub async fn close_tab(port: u16, target_id: &str) -> Result<(), String> {
    if target_id.is_empty()
        || !target_id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err("Invalid CDP target id".into());
    }
    let path = format!("/json/close/{target_id}");
    let (status, _) = cdp_request(port, Method::GET, &path).await?;
    if status != 200 {
        return Err(format!("CDP /json/close returned HTTP {status}"));
    }
    Ok(())
}

/// Bring a specific browser tab to the foreground via CDP `/json/activate/{id}`.
pub async fn activate_tab(port: u16, target_id: &str) -> Result<(), String> {
    if target_id.is_empty()
        || !target_id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err("Invalid CDP target id".into());
    }
    let path = format!("/json/activate/{target_id}");
    let (status, _) = cdp_request(port, Method::GET, &path).await?;
    if status != 200 {
        return Err(format!("CDP /json/activate returned HTTP {status}"));
    }
    Ok(())
}

/// Fetch and strictly validate the `webSocketDebuggerUrl` for a specific tab ID.
pub async fn get_tab_ws_url(port: u16, target_id: &str) -> Result<String, String> {
    let (status, bytes) = cdp_request(port, Method::GET, "/json/list").await?;
    if status != 200 {
        return Err(format!("CDP /json/list returned HTTP {status}"));
    }
    let arr: Vec<Value> = serde_json::from_slice(&bytes)
        .map_err(|e| format!("Invalid JSON from CDP /json/list: {e}"))?;
    for item in arr {
        if item.get("id").and_then(Value::as_str) == Some(target_id) {
            let raw_ws = item
                .get("webSocketDebuggerUrl")
                .and_then(Value::as_str)
                .ok_or_else(|| "Tab is missing webSocketDebuggerUrl.".to_string())?;
            return validate_cdp_ws_url(raw_ws, port);
        }
    }
    Err(format!("CDP tab '{target_id}' not found."))
}

/// Minimal zero-dependency RFC 6455 loopback WebSocket RPC for Chrome CDP.
/// Always validates `ws_url` strictly against `expected_port` on `127.0.0.1` / `localhost`.
pub async fn cdp_ws_call(
    ws_url: &str,
    expected_port: u16,
    method: &str,
    params: Value,
) -> Result<Value, String> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let valid_ws = validate_cdp_ws_url(ws_url, expected_port)?;
    let path = valid_ws
        .find("/devtools/")
        .map(|i| &valid_ws[i..])
        .ok_or_else(|| "Missing /devtools/ path in CDP WebSocket URL.".to_string())?;

    let addr = format!("127.0.0.1:{expected_port}");
    let mut stream = tokio::time::timeout(
        Duration::from_secs(4),
        tokio::net::TcpStream::connect(&addr),
    )
    .await
    .map_err(|_| "CDP WebSocket connect timed out.".to_string())?
    .map_err(|e| format!("CDP WebSocket connect failed: {e}"))?;

    let req = format!(
        "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{expected_port}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n"
    );
    stream
        .write_all(req.as_bytes())
        .await
        .map_err(|e| format!("CDP WS handshake write failed: {e}"))?;

    // Read HTTP 101 response headers (bounded to 8 KB).
    let mut hdr_buf = Vec::with_capacity(512);
    let mut byte = [0u8; 1];
    loop {
        tokio::time::timeout(Duration::from_secs(4), stream.read_exact(&mut byte))
            .await
            .map_err(|_| "CDP WS handshake read timed out.".to_string())?
            .map_err(|e| format!("CDP WS handshake read failed: {e}"))?;
        hdr_buf.push(byte[0]);
        if hdr_buf.len() >= 4 && &hdr_buf[hdr_buf.len() - 4..] == b"\r\n\r\n" {
            break;
        }
        if hdr_buf.len() > 8192 {
            return Err("CDP WS handshake header exceeded 8 KB.".into());
        }
    }
    let hdr_str = String::from_utf8_lossy(&hdr_buf);
    if !hdr_str.starts_with("HTTP/1.1 101") {
        return Err(format!("CDP WS upgrade rejected: {}", hdr_str.lines().next().unwrap_or("")));
    }

    // Build and mask one RFC 6455 client text frame (`FIN | opcode=1`).
    let payload = serde_json::json!({
        "id": 1,
        "method": method,
        "params": params,
    })
    .to_string();
    let pbytes = payload.as_bytes();
    let mask = [0x37u8, 0xFA, 0x21, 0x3D];
    let mut frame = Vec::with_capacity(pbytes.len() + 14);
    frame.push(0x81);
    if pbytes.len() < 126 {
        frame.push(0x80 | (pbytes.len() as u8));
    } else if pbytes.len() <= u16::MAX as usize {
        frame.push(0x80 | 126);
        frame.extend_from_slice(&(pbytes.len() as u16).to_be_bytes());
    } else {
        frame.push(0x80 | 127);
        frame.extend_from_slice(&(pbytes.len() as u64).to_be_bytes());
    }
    frame.extend_from_slice(&mask);
    for (i, b) in pbytes.iter().enumerate() {
        frame.push(b ^ mask[i % 4]);
    }
    stream
        .write_all(&frame)
        .await
        .map_err(|e| format!("CDP WS frame write failed: {e}"))?;

    // Read frames until we see our response matching `"id": 1` (bounded timeout & frame cap).
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while tokio::time::Instant::now() < deadline {
        let mut h2 = [0u8; 2];
        tokio::time::timeout(Duration::from_secs(5), stream.read_exact(&mut h2))
            .await
            .map_err(|_| "CDP WS response timed out.".to_string())?
            .map_err(|e| format!("CDP WS read failed: {e}"))?;
        let opcode = h2[0] & 0x0F;
        let masked = (h2[1] & 0x80) != 0;
        let len_code = (h2[1] & 0x7F) as u64;
        let len = if len_code < 126 {
            len_code
        } else if len_code == 126 {
            let mut ext = [0u8; 2];
            stream.read_exact(&mut ext).await.map_err(|e| format!("CDP WS ext16 read failed: {e}"))?;
            u16::from_be_bytes(ext) as u64
        } else {
            let mut ext = [0u8; 8];
            stream.read_exact(&mut ext).await.map_err(|e| format!("CDP WS ext64 read failed: {e}"))?;
            u64::from_be_bytes(ext)
        };
        if len > 4 * 1024 * 1024 {
            return Err("CDP WS frame exceeded 4 MB safety limit.".into());
        }
        let mut srv_mask = [0u8; 4];
        if masked {
            stream.read_exact(&mut srv_mask).await.map_err(|e| format!("CDP WS mask read failed: {e}"))?;
        }
        let mut data = vec![0u8; len as usize];
        stream.read_exact(&mut data).await.map_err(|e| format!("CDP WS payload read failed: {e}"))?;
        if masked {
            for (i, b) in data.iter_mut().enumerate() {
                *b ^= srv_mask[i % 4];
            }
        }
        if opcode == 8 {
            return Err("CDP WebSocket closed by browser.".into());
        }
        if opcode == 9 {
            // Ping -> ignore or break cleanly
            continue;
        }
        if opcode != 1 {
            continue;
        }
        if let Ok(msg) = serde_json::from_slice::<Value>(&data) {
            if msg.get("id").and_then(Value::as_i64) == Some(1) {
                if let Some(err) = msg.get("error") {
                    return Err(format!("CDP error: {err}"));
                }
                return Ok(msg.get("result").cloned().unwrap_or(Value::Null));
            }
        }
    }
    Err("Timed out waiting for CDP response id=1.".into())
}

/// Execute a bounded JS expression inside a validated loopback CDP tab and return its JSON value.
pub async fn cdp_eval_json(port: u16, target_id: &str, expression: &str) -> Result<Value, String> {
    let ws = get_tab_ws_url(port, target_id).await?;
    let result = cdp_ws_call(
        &ws,
        port,
        "Runtime.evaluate",
        serde_json::json!({
            "expression": expression,
            "returnByValue": true,
            "awaitPromise": true,
        }),
    )
    .await?;
    if let Some(exc) = result.get("exceptionDetails") {
        return Err(format!("CDP JS exception: {exc}"));
    }
    Ok(result
        .get("result")
        .and_then(|r| r.get("value"))
        .cloned()
        .unwrap_or(Value::Null))
}

/// Strip common natural-language boilerplate around a tab keyword so queries like
/// `"switch to the github tab in chrome"` resolve cleanly to `"github"`.
/// Returns an empty string if nothing meaningful remains (preventing fuzzy wrong-tab matches).
fn normalize_tab_query(raw: &str) -> String {
    let mut s = raw.trim().to_ascii_lowercase();
    for phrase in [
        "in google chrome",
        "in microsoft edge",
        "in chrome",
        "in edge",
        "on chrome",
        "on edge",
        "switch to",
        "go to",
        "close",
        "activate",
        "focus",
        "select",
    ] {
        s = s.replace(phrase, " ");
    }
    let kept: Vec<&str> = s
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '-' && c != '_')
        .filter(|tok| !tok.is_empty() && !matches!(*tok, "the" | "a" | "an" | "my" | "tab" | "tabs" | "page"))
        .collect();
    kept.join(" ")
}

/// Match a browser tab by 1-based index (e.g. `"2"`) or title/URL substring.
pub fn find_tab_by_query(tabs: &[CdpTabInfo], query: &str) -> Option<CdpTabInfo> {
    let q = normalize_tab_query(query);
    if q.is_empty() {
        return None;
    }
    if let Ok(idx_1) = q.parse::<usize>() {
        if idx_1 >= 1 && idx_1 <= tabs.len() {
            return Some(tabs[idx_1 - 1].clone());
        }
    }
    tabs.iter()
        .find(|t| {
            t.title.to_ascii_lowercase().contains(&q) || t.url.to_ascii_lowercase().contains(&q)
        })
        .cloned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn https_url_guard_rejects_http_and_file() {
        assert!(validate_https_url("https://www.youtube.com").is_ok());
        assert!(validate_https_url("http://example.com").is_err());
        assert!(validate_https_url("file:///C:/Windows/System32").is_err());
        assert!(validate_https_url("javascript:alert(1)").is_err());
        assert!(validate_https_url("https://example.com/a b").is_err());
    }

    #[test]
    fn http_or_https_url_guard_allows_web_and_blocks_unsafe_schemes() {
        assert!(validate_http_or_https_url("https://example.com/docs").is_ok());
        assert!(validate_http_or_https_url("http://127.0.0.1:8080/health").is_ok());
        assert!(validate_http_or_https_url("file:///C:/Windows/System32").is_err());
        assert!(validate_http_or_https_url("javascript:alert(1)").is_err());
        assert!(validate_http_or_https_url("data:text/html,<script>alert(1)</script>").is_err());
        assert!(validate_http_or_https_url("vbscript:msgbox(1)").is_err());
        assert!(validate_http_or_https_url("chrome://settings").is_err());
        assert!(validate_http_or_https_url("about:blank").is_err());
        assert!(validate_http_or_https_url("https://").is_err());
        assert!(validate_http_or_https_url("https://user:pass@example.com").is_err());
        assert!(validate_http_or_https_url("https://example.com/a b").is_err());
    }

    #[test]
    fn cdp_port_guard_rejects_privileged_ports() {
        assert!(validate_cdp_port(80).is_err());
        assert!(validate_cdp_port(9222).is_ok());
    }

    #[test]
    fn find_tab_matches_index_or_title_substring() {
        let tabs = vec![
            CdpTabInfo {
                id: "t1".into(),
                title: "Google Calendar".into(),
                url: "https://calendar.google.com".into(),
                target_type: "page".into(),
            },
            CdpTabInfo {
                id: "t2".into(),
                title: "YouTube".into(),
                url: "https://www.youtube.com".into(),
                target_type: "page".into(),
            },
        ];
        assert_eq!(find_tab_by_query(&tabs, "2").unwrap().id, "t2");
        assert_eq!(find_tab_by_query(&tabs, "calendar").unwrap().id, "t1");
        assert_eq!(find_tab_by_query(&tabs, "switch to the youtube tab in chrome").unwrap().id, "t2");
        assert_eq!(find_tab_by_query(&tabs, "close the calendar tab in edge").unwrap().id, "t1");
        assert!(find_tab_by_query(&tabs, "close the tab in chrome").is_none());
        assert!(find_tab_by_query(&tabs, "nonexistent").is_none());
    }

    #[tokio::test]
    async fn offline_cdp_reports_disconnected_cleanly() {
        let status = get_status(19222).await;
        assert!(!status.connected);
        assert_eq!(status.engine, "rust");
        assert!(status.error.is_some());
    }

    #[test]
    fn ws_url_validator_blocks_external_hosts_and_mismatch_ports() {
        assert!(validate_cdp_ws_url("ws://127.0.0.1:9222/devtools/browser/abc", 9222).is_ok());
        assert!(validate_cdp_ws_url("ws://localhost:9222/devtools/browser/abc", 9222).is_ok());
        assert!(validate_cdp_ws_url("ws://evil.com:9222/devtools/browser/abc", 9222).is_err());
        assert!(validate_cdp_ws_url("ws://127.0.0.1:9333/devtools/browser/abc", 9222).is_err());
        assert!(validate_cdp_ws_url("ws://127.0.0.1:9222/devtools/../admin", 9222).is_err());
        assert!(validate_cdp_ws_url("ws://user@127.0.0.1:9222/devtools/browser/abc", 9222).is_err());
    }

    #[test]
    fn origin_guard_and_tab_url_redaction_protect_secrets() {
        assert!(is_cdp_origin_allowed(None));
        assert!(is_cdp_origin_allowed(Some("http://127.0.0.1:8765")));
        assert!(!is_cdp_origin_allowed(Some("https://attacker.example")));

        let cleaned = sanitize_tab_url(
            "https://example.com/cb?code=secret123&access_token=abc&page=2",
        );
        assert!(cleaned.contains("code=[REDACTED]"));
        assert!(cleaned.contains("access_token=[REDACTED]"));
        assert!(cleaned.contains("page=2"));
        assert!(!cleaned.contains("secret123"));
    }
}
