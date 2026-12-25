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

/// Match a browser tab by 1-based index (e.g. `"2"`) or title/URL substring.
pub fn find_tab_by_query(tabs: &[CdpTabInfo], query: &str) -> Option<CdpTabInfo> {
    let q = query.trim().to_ascii_lowercase();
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
