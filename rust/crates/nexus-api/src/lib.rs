//! NexusBlob Rust Axum HTTP/SSE API skeleton (Stage R1).
//!
//! Mirrors `backend/app/main.py` pure-ASGI middleware ordering:
//!   HostValidation -> CORS -> SessionAuth -> Route Handlers
//!
//! Preserves exact baseline contracts for:
//! - `GET /`
//! - `GET /api/system/health`
//! - `POST /api/system/shutdown` (requires `X-NEXUS-Token` + `X-NEXUS-Confirm: shutdown`)

use axum::{
    body::Body,
    extract::{Request, State},
    http::{header, HeaderValue, Method, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use hyper_util::rt::TokioIo;
use nexus_core::security::{
    allowed_hosts, constant_time_token_eq, generate_ephemeral_token, is_host_allowed,
    is_public_get_path, is_valid_shutdown_confirmation, ALLOWED_CORS_ORIGINS,
};
use nexus_resource::ResourceMetrics;
use nexus_workspace::{route_self_query, SelfQueryResponse};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::sync::Arc;
use tokio::sync::Notify;
use tower_http::cors::CorsLayer;

#[derive(Clone)]
pub struct AppState {
    pub expected_token: Arc<String>,
    pub allowed_hosts: Arc<HashSet<String>>,
    pub shutdown_signal: Arc<Notify>,
    pub sidecar_addr: Option<Arc<String>>,
}

impl AppState {
    pub fn new(port: u16, configured_token: Option<String>, testing_enabled: bool) -> Self {
        Self::with_sidecar(port, configured_token, testing_enabled, None)
    }

    pub fn with_sidecar(
        port: u16,
        configured_token: Option<String>,
        testing_enabled: bool,
        sidecar_addr: Option<String>,
    ) -> Self {
        let token = configured_token
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty())
            .unwrap_or_else(generate_ephemeral_token);
        let hosts = allowed_hosts(port, testing_enabled, None);
        Self {
            expected_token: Arc::new(token),
            allowed_hosts: Arc::new(hosts),
            shutdown_signal: Arc::new(Notify::new()),
            sidecar_addr: sidecar_addr
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .map(Arc::new),
        }
    }
}

#[derive(Serialize)]
struct RootResponse {
    name: &'static str,
    description: &'static str,
    status: &'static str,
    engine: &'static str,
    stage: &'static str,
}

#[derive(Serialize)]
struct HealthResponse {
    status: &'static str,
    service: &'static str,
    version: &'static str,
    engine: &'static str,
}

#[derive(Serialize)]
struct ErrorBody {
    detail: &'static str,
}

fn json_error(status: StatusCode, detail: &'static str) -> Response {
    (
        status,
        [(header::CACHE_CONTROL, "no-store")],
        Json(ErrorBody { detail }),
    )
        .into_response()
}

async fn host_validation_middleware(
    State(state): State<AppState>,
    req: Request,
    next: Next,
) -> Response {
    let host = req
        .headers()
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    if !is_host_allowed(host, &state.allowed_hosts) {
        return json_error(StatusCode::FORBIDDEN, "Forbidden: invalid Host header.");
    }
    next.run(req).await
}

async fn session_auth_middleware(
    State(state): State<AppState>,
    req: Request,
    next: Next,
) -> Response {
    if req.method() == Method::OPTIONS {
        return next.run(req).await;
    }

    let path = req.uri().path();
    if req.method() == Method::GET && is_public_get_path(path) {
        return next.run(req).await;
    }

    let provided = req
        .headers()
        .get("x-nexus-token")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");

    if !constant_time_token_eq(provided, &state.expected_token) {
        return json_error(
            StatusCode::UNAUTHORIZED,
            "Unauthorized: missing or invalid X-NEXUS-Token.",
        );
    }

    if path == "/api/system/shutdown" {
        let confirm = req
            .headers()
            .get("x-nexus-confirm")
            .and_then(|v| v.to_str().ok());
        if !is_valid_shutdown_confirmation(confirm) {
            return json_error(
                StatusCode::FORBIDDEN,
                "Forbidden: X-NEXUS-Confirm: shutdown header required.",
            );
        }
    }

    next.run(req).await
}

async fn root() -> Json<RootResponse> {
    Json(RootResponse {
        name: "NexusBlob Core",
        description: "Local-First Personal AI Operating System Backend (Rust Stage R1)",
        status: "ready",
        engine: "rust",
        stage: "R1",
    })
}

async fn health() -> Json<HealthResponse> {
    Json(HealthResponse {
        status: "healthy",
        service: "NexusBlob Core Backend",
        version: "1.5.0",
        engine: "rust",
    })
}

#[derive(Deserialize)]
struct SelfQueryRequest {
    message: String,
}

async fn resources_live() -> Json<ResourceMetrics> {
    #[cfg(windows)]
    {
        Json(nexus_resource::sample_host_memory())
    }
    #[cfg(not(windows))]
    {
        Json(ResourceMetrics {
            cpu_percent: None,
            ram_total_gb: None,
            ram_available_gb: None,
            ram_used_gb: None,
            ram_load_percent: None,
            telemetry_available: false,
            status: "constrained",
            can_start_heavy_task: false,
        })
    }
}

async fn self_query(Json(req): Json<SelfQueryRequest>) -> Json<SelfQueryResponse> {
    #[cfg(windows)]
    let metrics = nexus_resource::sample_host_memory();
    #[cfg(not(windows))]
    let metrics = ResourceMetrics {
        cpu_percent: None,
        ram_total_gb: None,
        ram_available_gb: None,
        ram_used_gb: None,
        ram_load_percent: None,
        telemetry_available: false,
        status: "constrained",
        can_start_heavy_task: false,
    };
    Json(route_self_query(&req.message, "gemma3:1b", "ollama", &metrics))
}

async fn proxy_to_sidecar(State(state): State<AppState>, mut req: Request) -> Response {
    let Some(sidecar_addr) = state.sidecar_addr.as_deref() else {
        return json_error(StatusCode::NOT_FOUND, "Route not migrated to Rust backend.");
    };

    let stream = match tokio::net::TcpStream::connect(sidecar_addr).await {
        Ok(s) => s,
        Err(_) => {
            return json_error(
                StatusCode::BAD_GATEWAY,
                "Python sidecar unavailable for unmigrated route.",
            );
        }
    };

    let io = TokioIo::new(stream);
    let (mut sender, conn) = match hyper::client::conn::http1::handshake(io).await {
        Ok(pair) => pair,
        Err(_) => {
            return json_error(StatusCode::BAD_GATEWAY, "Sidecar handshake failed.");
        }
    };
    tokio::spawn(async move {
        let _ = conn.await;
    });

    if let Ok(host_val) = HeaderValue::from_str(sidecar_addr) {
        req.headers_mut().insert(header::HOST, host_val);
    }

    match sender.send_request(req).await {
        Ok(resp) => {
            let (parts, body) = resp.into_parts();
            Response::from_parts(parts, Body::new(body))
        }
        Err(_) => json_error(StatusCode::BAD_GATEWAY, "Sidecar request failed."),
    }
}

async fn shutdown(State(state): State<AppState>) -> Json<serde_json::Value> {
    state.shutdown_signal.notify_waiters();
    Json(serde_json::json!({ "status": "shutting_down", "engine": "rust" }))
}

pub fn build_router(state: AppState) -> Router {
    let origins: Vec<HeaderValue> = ALLOWED_CORS_ORIGINS
        .iter()
        .filter_map(|o| HeaderValue::from_str(o).ok())
        .collect();

    let cors = CorsLayer::new()
        .allow_origin(origins)
        .allow_methods([
            Method::GET,
            Method::POST,
            Method::PUT,
            Method::DELETE,
            Method::OPTIONS,
        ])
        .allow_headers([
            header::CONTENT_TYPE,
            header::HeaderName::from_static("x-nexus-token"),
            header::HeaderName::from_static("x-nexus-confirm"),
            header::HeaderName::from_static("x-nexus-device-token"),
        ]);

    // Tower wraps layers outermost-first (last `.layer(...)` runs first on request).
    Router::new()
        .route("/", get(root))
        .route("/api/system/health", get(health))
        .route("/api/system/self-query", post(self_query))
        .route("/api/resources/live", get(resources_live))
        .route("/api/system/shutdown", post(shutdown))
        .fallback(proxy_to_sidecar)
        .with_state(state.clone())
        .layer(middleware::from_fn_with_state(
            state.clone(),
            session_auth_middleware,
        ))
        .layer(cors)
        .layer(middleware::from_fn_with_state(
            state,
            host_validation_middleware,
        ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use tower::ServiceExt;

    fn test_state() -> AppState {
        AppState::new(8765, Some("test-session-token-123".to_string()), true)
    }

    #[tokio::test]
    async fn health_endpoint_is_public_on_allowed_host() {
        let app = build_router(test_state());
        let req = Request::builder()
            .uri("/api/system/health")
            .header(header::HOST, "127.0.0.1:8765")
            .body(Body::empty())
            .unwrap();
        let res = app.oneshot(req).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn invalid_host_is_rejected_with_403() {
        let app = build_router(test_state());
        let req = Request::builder()
            .uri("/api/system/health")
            .header(header::HOST, "attacker.example.com")
            .body(Body::empty())
            .unwrap();
        let res = app.oneshot(req).await.unwrap();
        assert_eq!(res.status(), StatusCode::FORBIDDEN);
    }

    #[tokio::test]
    async fn shutdown_requires_token_and_confirm_header() {
        let app = build_router(test_state());

        let no_token = Request::builder()
            .method(Method::POST)
            .uri("/api/system/shutdown")
            .header(header::HOST, "127.0.0.1:8765")
            .body(Body::empty())
            .unwrap();
        assert_eq!(
            app.clone().oneshot(no_token).await.unwrap().status(),
            StatusCode::UNAUTHORIZED
        );

        let no_confirm = Request::builder()
            .method(Method::POST)
            .uri("/api/system/shutdown")
            .header(header::HOST, "127.0.0.1:8765")
            .header("x-nexus-token", "test-session-token-123")
            .body(Body::empty())
            .unwrap();
        assert_eq!(
            app.clone().oneshot(no_confirm).await.unwrap().status(),
            StatusCode::FORBIDDEN
        );

        let ok_req = Request::builder()
            .method(Method::POST)
            .uri("/api/system/shutdown")
            .header(header::HOST, "127.0.0.1:8765")
            .header("x-nexus-token", "test-session-token-123")
            .header("x-nexus-confirm", "shutdown")
            .body(Body::empty())
            .unwrap();
        assert_eq!(app.oneshot(ok_req).await.unwrap().status(), StatusCode::OK);
    }
}
