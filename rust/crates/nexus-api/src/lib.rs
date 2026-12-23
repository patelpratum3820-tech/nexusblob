//! NexusBlob Rust Axum HTTP/SSE API skeleton (Stage R1).
//!
//! Mirrors `backend/app/main.py` pure-ASGI middleware ordering:
//!   HostValidation -> CORS -> SessionAuth -> Route Handlers
//!
//! Preserves exact baseline contracts for:
//! - `GET /`
//! - `GET /api/system/health`
//! - `POST /api/system/shutdown` (requires `X-NEXUS-Token` + `X-NEXUS-Confirm: shutdown`)

pub mod orchestrator;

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
use nexus_computer::{
    BoundTargetWindow, ControlledInputEngine, EmergencyStop, InputCommand, InputRejected,
    InputSource, UnfamiliarAppSessionGate, WindowSnapshot,
};
use nexus_core::security::{
    allowed_hosts, constant_time_token_eq, generate_ephemeral_token, is_host_allowed,
    is_public_get_path, is_valid_shutdown_confirmation, ALLOWED_CORS_ORIGINS,
};
use nexus_resource::ResourceMetrics;
use nexus_workspace::{route_self_query, SelfQueryResponse};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tokio::sync::Notify;
use tower_http::cors::CorsLayer;

pub struct ComputerControlState {
    pub enabled: AtomicBool,
    pub emergency_stop: EmergencyStop,
    pub session_gate: UnfamiliarAppSessionGate,
    pub screen_width: i32,
    pub screen_height: i32,
    pub engine: ControlledInputEngine,
}

impl Default for ComputerControlState {
    fn default() -> Self {
        #[cfg(windows)]
        let (w, h) = nexus_computer::primary_screen_size();
        #[cfg(not(windows))]
        let (w, h) = (1920, 1080);
        Self {
            enabled: AtomicBool::new(false),
            emergency_stop: EmergencyStop::new(),
            session_gate: UnfamiliarAppSessionGate::new(),
            screen_width: w,
            screen_height: h,
            engine: ControlledInputEngine::new(w, h),
        }
    }
}

#[derive(Clone)]
pub struct AppState {
    pub expected_token: Arc<String>,
    pub allowed_hosts: Arc<HashSet<String>>,
    pub shutdown_signal: Arc<Notify>,
    pub sidecar_addr: Option<Arc<String>>,
    pub computer: Arc<ComputerControlState>,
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
            computer: Arc::new(ComputerControlState::default()),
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

#[derive(Serialize)]
struct ComputerStatusResponse {
    enabled: bool,
    emergency_stopped: bool,
    screen_width: i32,
    screen_height: i32,
    foreground_window: Option<WindowSnapshot>,
    backend: &'static str,
}

#[derive(Deserialize)]
struct ComputerEnableRequest {
    enabled: bool,
}

#[derive(Deserialize)]
struct ComputerActRequest {
    command: InputCommand,
    #[serde(default = "default_user_typed")]
    input_source: InputSource,
    #[serde(default)]
    explicit_confirm: bool,
    #[serde(default = "default_true")]
    allow_unfamiliar_app: bool,
    #[serde(default)]
    idempotency_key: String,
}

fn default_user_typed() -> InputSource {
    InputSource::UserTyped
}

fn default_true() -> bool {
    true
}

fn computer_status_payload(state: &AppState) -> ComputerStatusResponse {
    #[cfg(windows)]
    let foreground_window = nexus_computer::capture_foreground_window().ok();
    #[cfg(not(windows))]
    let foreground_window = None;

    ComputerStatusResponse {
        enabled: state.computer.enabled.load(Ordering::SeqCst),
        emergency_stopped: state.computer.emergency_stop.is_stopped(),
        screen_width: state.computer.screen_width,
        screen_height: state.computer.screen_height,
        foreground_window,
        backend: if cfg!(windows) { "win32_sendinput" } else { "unsupported" },
    }
}

async fn computer_status(State(state): State<AppState>) -> Json<ComputerStatusResponse> {
    Json(computer_status_payload(&state))
}

async fn computer_enable(
    State(state): State<AppState>,
    Json(req): Json<ComputerEnableRequest>,
) -> Json<ComputerStatusResponse> {
    state.computer.enabled.store(req.enabled, Ordering::SeqCst);
    Json(computer_status_payload(&state))
}

async fn computer_emergency_stop(State(state): State<AppState>) -> Json<ComputerStatusResponse> {
    state.computer.emergency_stop.trigger();
    state.computer.enabled.store(false, Ordering::SeqCst);
    Json(computer_status_payload(&state))
}

async fn computer_reset_stop(State(state): State<AppState>) -> Json<ComputerStatusResponse> {
    state.computer.emergency_stop.reset();
    Json(computer_status_payload(&state))
}

async fn computer_act(
    State(state): State<AppState>,
    Json(req): Json<ComputerActRequest>,
) -> Response {
    if req.input_source == InputSource::UntrustedContent {
        return (
            StatusCode::FORBIDDEN,
            Json(serde_json::json!({
                "ok": false,
                "error": "Prompt-injection guard: untrusted content cannot trigger mouse/keyboard input."
            })),
        )
            .into_response();
    }

    if state.computer.emergency_stop.is_stopped() {
        return (
            StatusCode::CONFLICT,
            Json(serde_json::json!({
                "ok": false,
                "error": "Emergency Stop is active. Reset it before sending mouse/keyboard input."
            })),
        )
            .into_response();
    }

    if !state.computer.enabled.load(Ordering::SeqCst) {
        return (
            StatusCode::FORBIDDEN,
            Json(serde_json::json!({
                "ok": false,
                "error": "Mouse & keyboard control is disabled. Turn it ON in Actions & Routines first."
            })),
        )
            .into_response();
    }

    #[cfg(not(windows))]
    {
        return (
            StatusCode::NOT_IMPLEMENTED,
            Json(serde_json::json!({
                "ok": false,
                "error": "Live Win32 SendInput is only available on Windows."
            })),
        )
            .into_response();
    }

    #[cfg(windows)]
    {
        let unlocked = nexus_computer::is_desktop_unlocked();
        let live_window = match nexus_computer::capture_foreground_window() {
            Ok(win) => win,
            Err(err) => {
                return (
                    StatusCode::CONFLICT,
                    Json(serde_json::json!({ "ok": false, "error": err })),
                )
                    .into_response();
            }
        };

        if req.allow_unfamiliar_app && !live_window.blocked {
            state.computer.session_gate.approve_for_session(&live_window.exe_name);
        }

        let bound = BoundTargetWindow {
            expected_hwnd: live_window.hwnd,
            expected_pid: live_window.pid,
            expected_exe: live_window.exe_name.clone(),
            is_builtin_allowlisted: false,
        };

        let backend = nexus_computer::Win32InputBackend::new();
        match state.computer.engine.validate_and_dispatch(
            &backend,
            &req.command,
            &bound,
            &live_window,
            &state.computer.emergency_stop,
            &state.computer.session_gate,
            unlocked,
            req.explicit_confirm,
            &req.idempotency_key,
        ) {
            Ok(()) => (
                StatusCode::OK,
                Json(serde_json::json!({
                    "ok": true,
                    "target_window": live_window.title,
                    "target_exe": live_window.exe_name,
                })),
            )
                .into_response(),
            Err(reason) => {
                let (status, msg) = match reason {
                    InputRejected::EmergencyStopped => (
                        StatusCode::CONFLICT,
                        "Emergency Stop is active.".to_string(),
                    ),
                    InputRejected::SessionLocked => (
                        StatusCode::LOCKED,
                        "Windows desktop session is locked.".to_string(),
                    ),
                    InputRejected::WindowReboundOrClosed => (
                        StatusCode::CONFLICT,
                        "Target window changed before input could be dispatched.".to_string(),
                    ),
                    InputRejected::SystemProcessBlocked(exe) => (
                        StatusCode::FORBIDDEN,
                        format!("Protected system process blocked: {exe}"),
                    ),
                    InputRejected::UnfamiliarAppNotOptedIn(exe) => (
                        StatusCode::FORBIDDEN,
                        format!("App '{exe}' is not opted in for this session."),
                    ),
                    InputRejected::DangerousHotkeyRequiresConfirm(hk) => (
                        StatusCode::FORBIDDEN,
                        format!("Dangerous hotkey '{hk}' requires explicit confirmation."),
                    ),
                    InputRejected::OutOfBounds { x, y } => (
                        StatusCode::BAD_REQUEST,
                        format!("Coordinates ({x}, {y}) are outside the primary screen."),
                    ),
                    InputRejected::DuplicateIdempotencyKey(k) => (
                        StatusCode::CONFLICT,
                        format!("Duplicate idempotency key rejected: {k}"),
                    ),
                    InputRejected::BackendError(e) => (StatusCode::INTERNAL_SERVER_ERROR, e),
                };
                (
                    status,
                    Json(serde_json::json!({ "ok": false, "error": msg })),
                )
                    .into_response()
            }
        }
    }
}

async fn orchestrator_run(
    State(state): State<AppState>,
    Json(req): Json<orchestrator::OrchestratorRequest>,
) -> Response {
    let rust_res = orchestrator::run_rust_orchestrator(&req, true);
    if rust_res.handled {
        return (StatusCode::OK, Json(rust_res)).into_response();
    }
    // Forward unmigrated commands (e.g., OCR click, 3B CDP browser goals) to sidecar if configured.
    if let Some(sidecar_addr) = state.sidecar_addr.as_deref() {
        if let Ok(stream) = tokio::net::TcpStream::connect(sidecar_addr).await {
            let io = TokioIo::new(stream);
            if let Ok((mut sender, conn)) = hyper::client::conn::http1::handshake(io).await {
                tokio::spawn(async move {
                    let _ = conn.await;
                });
                let body_bytes = serde_json::json!({
                    "message": req.message,
                    "input_source": req.input_source,
                })
                .to_string();
                let builder = Request::builder()
                    .method(Method::POST)
                    .uri("/api/orchestrator/run")
                    .header(header::HOST, sidecar_addr)
                    .header(header::CONTENT_TYPE, "application/json")
                    .header("x-nexus-token", state.expected_token.as_str());
                if let Ok(proxied_req) = builder.body(Body::from(body_bytes)) {
                    if let Ok(resp) = sender.send_request(proxied_req).await {
                        let (parts, body) = resp.into_parts();
                        return Response::from_parts(parts, Body::new(body));
                    }
                }
            }
        }
    }
    (StatusCode::OK, Json(rust_res)).into_response()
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
        .route("/api/computer/status", get(computer_status))
        .route("/api/computer/enable", post(computer_enable))
        .route("/api/computer/emergency-stop", post(computer_emergency_stop))
        .route("/api/computer/reset-stop", post(computer_reset_stop))
        .route("/api/computer/act", post(computer_act))
        .route("/api/orchestrator/run", post(orchestrator_run))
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

    #[tokio::test]
    async fn computer_act_blocks_untrusted_disabled_and_emergency_stop() {
        let app = build_router(test_state());

        let status_unauth = Request::builder()
            .uri("/api/computer/status")
            .header(header::HOST, "127.0.0.1:8765")
            .body(Body::empty())
            .unwrap();
        assert_eq!(
            app.clone().oneshot(status_unauth).await.unwrap().status(),
            StatusCode::UNAUTHORIZED
        );

        let untrusted = Request::builder()
            .method(Method::POST)
            .uri("/api/computer/act")
            .header(header::HOST, "127.0.0.1:8765")
            .header("x-nexus-token", "test-session-token-123")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                r#"{"command":{"MouseScroll":{"delta_y":-120}},"input_source":"UntrustedContent"}"#,
            ))
            .unwrap();
        assert_eq!(
            app.clone().oneshot(untrusted).await.unwrap().status(),
            StatusCode::FORBIDDEN
        );

        let disabled = Request::builder()
            .method(Method::POST)
            .uri("/api/computer/act")
            .header(header::HOST, "127.0.0.1:8765")
            .header("x-nexus-token", "test-session-token-123")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                r#"{"command":{"MouseScroll":{"delta_y":-120}},"input_source":"UserTyped"}"#,
            ))
            .unwrap();
        assert_eq!(
            app.clone().oneshot(disabled).await.unwrap().status(),
            StatusCode::FORBIDDEN
        );

        let stop_req = Request::builder()
            .method(Method::POST)
            .uri("/api/computer/emergency-stop")
            .header(header::HOST, "127.0.0.1:8765")
            .header("x-nexus-token", "test-session-token-123")
            .body(Body::empty())
            .unwrap();
        assert_eq!(
            app.clone().oneshot(stop_req).await.unwrap().status(),
            StatusCode::OK
        );

        let blocked_by_stop = Request::builder()
            .method(Method::POST)
            .uri("/api/computer/act")
            .header(header::HOST, "127.0.0.1:8765")
            .header("x-nexus-token", "test-session-token-123")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                r#"{"command":{"MouseScroll":{"delta_y":-120}},"input_source":"UserTyped"}"#,
            ))
            .unwrap();
        assert_eq!(
            app.oneshot(blocked_by_stop).await.unwrap().status(),
            StatusCode::CONFLICT
        );
    }
}
