//! NexusBlob Rust Axum HTTP/SSE API skeleton (Stage R1).
//!
//! Mirrors `backend/app/main.py` pure-ASGI middleware ordering:
//!   HostValidation -> CORS -> SessionAuth -> Route Handlers
//!
//! Preserves exact baseline contracts for:
//! - `GET /`
//! - `GET /api/system/health`
//! - `POST /api/system/shutdown` (requires `X-NEXUS-Token` + `X-NEXUS-Confirm: shutdown`)

pub mod action_state;
pub mod adaptive_planner;
pub mod ai_core;
pub mod cdp_client;
pub mod conversations;
pub mod llama_client;
pub mod ocr_win;
pub mod ollama_client;
pub mod orchestrator;
pub mod projects;
pub mod prompt_enhancer;
pub mod recovery;
pub mod resources_limits;
pub mod safety_gateway;
pub mod voice_api;
pub mod workflows;

use axum::{
    body::Body,
    extract::{Path as AxumPath, Query, Request, State},
    http::{header, HeaderValue, Method, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{delete, get, post},
    Json, Router,
};
use hyper_util::rt::TokioIo;
use nexus_computer::{
    BoundTargetWindow, ControlledInputEngine, EmergencyStop, HeldInputTracker, InputCommand,
    InputRejected, InputSource, UnfamiliarAppSessionGate, WindowSnapshot,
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
    pub held_inputs: HeldInputTracker,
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
            held_inputs: HeldInputTracker::new(),
            screen_width: w,
            screen_height: h,
            engine: ControlledInputEngine::new(w, h),
        }
    }
}

#[derive(Clone, Debug)]
pub enum PendingSaveStage {
    AskWantSave,
    AskLocation,
}

#[derive(Clone, Debug)]
pub struct PendingSaveState {
    pub content: String,
    pub filename: String,
    pub stage: PendingSaveStage,
}

#[derive(Clone)]
pub struct AppState {
    pub expected_token: Arc<String>,
    pub allowed_hosts: Arc<HashSet<String>>,
    pub shutdown_signal: Arc<Notify>,
    pub sidecar_addr: Option<Arc<String>>,
    pub computer: Arc<ComputerControlState>,
    pub workflows: workflows::SharedWorkflowStore,
    pub recovery: recovery::SharedRecoveryStore,
    pub action_states: action_state::SharedActionStateStore,
    pub conversations: conversations::SharedConversationStore,
    pub projects: projects::SharedProjectStore,
    pub limits: resources_limits::SharedLimitsStore,
    pub voice: voice_api::SharedVoiceSettingsStore,
    pub speech: Arc<voice_api::ActiveSpeechTracker>,
    pub pending_save: Arc<std::sync::Mutex<Option<PendingSaveState>>>,
    /// Tracks the last automated web/app search `(service, query)` so conversational
    /// corrections like "no, I meant MrBeast" automatically know what to fix.
    pub last_action: Arc<std::sync::Mutex<Option<(String, String)>>>,
    /// Built-in zero-Ollama offline LLM manager (`llama-server.exe` on `127.0.0.1:11435`).
    pub offline_llm: llama_client::OfflineLlamaManager,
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
            workflows: Arc::new(
                workflows::WorkflowStore::open_in_memory()
                    .expect("Failed to open workflow store"),
            ),
            recovery: Arc::new(
                recovery::RecoveryStore::open_in_memory()
                    .expect("Failed to open recovery store"),
            ),
            action_states: Arc::new(
                action_state::ActionStateStore::open_in_memory()
                    .expect("Failed to open action state store"),
            ),
            conversations: Arc::new(
                conversations::ConversationStore::open_in_memory()
                    .expect("Failed to open conversation store"),
            ),
            projects: Arc::new(
                projects::ProjectStore::open_in_memory()
                    .expect("Failed to open project store"),
            ),
            limits: Arc::new(resources_limits::ResourceLimitsStore::in_memory()),
            voice: Arc::new(voice_api::VoiceSettingsStore::in_memory()),
            speech: Arc::new(voice_api::ActiveSpeechTracker::default()),
            pending_save: Arc::new(std::sync::Mutex::new(None)),
            last_action: Arc::new(std::sync::Mutex::new(None)),
            offline_llm: llama_client::OfflineLlamaManager::new(),
        }
    }

    pub fn with_workflow_db(mut self, path: &std::path::Path) -> Self {
        if let Ok(store) = workflows::WorkflowStore::open_file(path) {
            self.workflows = Arc::new(store);
        }
        if let Ok(rstore) = recovery::RecoveryStore::open_file(path) {
            self.recovery = Arc::new(rstore);
        }
        if let Ok(astore) = action_state::ActionStateStore::open_file(path) {
            self.action_states = Arc::new(astore);
        }
        self
    }

    pub fn with_conversations_db(mut self, path: &std::path::Path) -> Self {
        if let Ok(cstore) = conversations::ConversationStore::open_file(path) {
            self.conversations = Arc::new(cstore);
        }
        if let Ok(pstore) = projects::ProjectStore::open_file(path) {
            self.projects = Arc::new(pstore);
        }
        self.limits = Arc::new(resources_limits::ResourceLimitsStore::open_db(path));
        self.voice = Arc::new(voice_api::VoiceSettingsStore::open_db(path));
        self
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
    if !req.enabled {
        #[cfg(windows)]
        {
            let backend = nexus_computer::Win32InputBackend::new();
            let _ = state.computer.held_inputs.release_all(&backend);
        }
    } else {
        #[cfg(windows)]
        {
            // Independent ESC watcher: polls only while Armed, works even if AI model is busy.
            let watcher_state = state.clone();
            tokio::spawn(async move {
                while watcher_state.computer.enabled.load(Ordering::SeqCst)
                    && !watcher_state.computer.emergency_stop.is_stopped()
                {
                    if nexus_computer::poll_escape_pressed() {
                        watcher_state.computer.emergency_stop.trigger();
                        watcher_state.computer.enabled.store(false, Ordering::SeqCst);
                        let backend = nexus_computer::Win32InputBackend::new();
                        let _ = watcher_state.computer.held_inputs.release_all(&backend);
                        break;
                    }
                    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
                }
            });
        }
    }
    Json(computer_status_payload(&state))
}

async fn computer_emergency_stop(State(state): State<AppState>) -> Json<ComputerStatusResponse> {
    state.computer.emergency_stop.trigger();
    state.computer.enabled.store(false, Ordering::SeqCst);
    #[cfg(windows)]
    {
        let backend = nexus_computer::Win32InputBackend::new();
        let _ = state.computer.held_inputs.release_all(&backend);
    }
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
            Ok(()) => {
                state.computer.held_inputs.record_dispatch(&req.command);
                (
                    StatusCode::OK,
                    Json(serde_json::json!({
                        "ok": true,
                        "target_window": live_window.title,
                        "target_exe": live_window.exe_name,
                        "held_count": state.computer.held_inputs.held_count(),
                    })),
                )
                    .into_response()
            }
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

#[derive(Deserialize)]
struct SequenceStep {
    #[serde(default)]
    delay_ms: u64,
    command: InputCommand,
}

#[derive(Deserialize)]
struct ComputerSequenceRequest {
    steps: Vec<SequenceStep>,
    #[serde(default = "default_user_typed")]
    input_source: InputSource,
    #[serde(default)]
    explicit_confirm: bool,
    #[serde(default = "default_true")]
    allow_unfamiliar_app: bool,
}

async fn computer_sequence(
    State(state): State<AppState>,
    Json(req): Json<ComputerSequenceRequest>,
) -> Response {
    if req.input_source == InputSource::UntrustedContent {
        return (
            StatusCode::FORBIDDEN,
            Json(serde_json::json!({
                "ok": false,
                "error": "Prompt-injection guard: untrusted content cannot trigger input sequences."
            })),
        )
            .into_response();
    }
    if req.steps.is_empty() || req.steps.len() > 12 {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({
                "ok": false,
                "error": "Sequence must contain between 1 and 12 steps."
            })),
        )
            .into_response();
    }
    if state.computer.emergency_stop.is_stopped() {
        return (
            StatusCode::CONFLICT,
            Json(serde_json::json!({
                "ok": false,
                "error": "Emergency Stop is active. Reset it before running a sequence."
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
        let start_gen = state.computer.emergency_stop.generation();
        let mut executed = 0usize;
        for step in req.steps {
            let wait_ms = step.delay_ms.min(10_000);
            if wait_ms > 0 {
                tokio::time::sleep(std::time::Duration::from_millis(wait_ms)).await;
            }
            if state.computer.emergency_stop.is_cancelled_since(start_gen) {
                let backend = nexus_computer::Win32InputBackend::new();
                let _ = state.computer.held_inputs.release_all(&backend);
                return (
                    StatusCode::CONFLICT,
                    Json(serde_json::json!({
                        "ok": false,
                        "executed": executed,
                        "error": "Sequence aborted: Emergency Stop triggered."
                    })),
                )
                    .into_response();
            }
            if !state.computer.enabled.load(Ordering::SeqCst) {
                return (
                    StatusCode::FORBIDDEN,
                    Json(serde_json::json!({
                        "ok": false,
                        "executed": executed,
                        "error": "Sequence aborted: Mouse & keyboard control turned OFF."
                    })),
                )
                    .into_response();
            }
            let unlocked = nexus_computer::is_desktop_unlocked();
            let live_window = match nexus_computer::capture_foreground_window() {
                Ok(w) => w,
                Err(err) => {
                    return (
                        StatusCode::CONFLICT,
                        Json(serde_json::json!({ "ok": false, "executed": executed, "error": err })),
                    )
                        .into_response();
                }
            };
            if req.allow_unfamiliar_app && !live_window.blocked {
                state
                    .computer
                    .session_gate
                    .approve_for_session(&live_window.exe_name);
            }
            let bound = BoundTargetWindow {
                expected_hwnd: live_window.hwnd,
                expected_pid: live_window.pid,
                expected_exe: live_window.exe_name.clone(),
                is_builtin_allowlisted: false,
            };
            let backend = nexus_computer::Win32InputBackend::new();
            if let Err(reason) = state.computer.engine.validate_and_dispatch(
                &backend,
                &step.command,
                &bound,
                &live_window,
                &state.computer.emergency_stop,
                &state.computer.session_gate,
                unlocked,
                req.explicit_confirm,
                "",
            ) {
                let _ = state.computer.held_inputs.release_all(&backend);
                return (
                    StatusCode::CONFLICT,
                    Json(serde_json::json!({
                        "ok": false,
                        "executed": executed,
                        "error": format!("Step {} rejected: {reason:?}", executed + 1)
                    })),
                )
                    .into_response();
            }
            state.computer.held_inputs.record_dispatch(&step.command);
            executed += 1;
        }
        (
            StatusCode::OK,
            Json(serde_json::json!({ "ok": true, "executed": executed })),
        )
            .into_response()
    }
}

/// Use a fast local non-vision Ollama model (4s timeout) to fix speech-to-text typos
/// and extract only the clean search query (e.g. "Mister based new video" -> "MrBeast").
/// Always falls back cleanly to `draft_query` on timeout, error, or suspicious output.
async fn smart_clean_query_with_ai(
    raw_prompt: &str,
    service: &str,
    draft_query: &str,
    learned_rules: &str,
) -> String {
    // Fast CPU-saving path: if the deterministic parser already extracted a clean
    // short query (1-4 words, no stray punctuation) and there are no learned AI rules,
    // skip calling Ollama so CPU stays idle and launch happens immediately.
    let word_count = draft_query.split_whitespace().count();
    let looks_noisy = draft_query.contains('?')
        || draft_query.contains('!')
        || draft_query.contains("  ")
        || word_count == 0
        || word_count > 4;
    if !looks_noisy && learned_rules.trim().is_empty() {
        return draft_query.to_string();
    }

    let addr = ollama_client::configured_ollama_addr();
    let Ok(installed) = ollama_client::list_installed_models(&addr).await else {
        return draft_query.to_string();
    };
    // Prefer the smallest installed non-vision model so correction stays fast on laptop CPU.
    let mut text_models: Vec<&ollama_client::OllamaModelInfo> = installed
        .iter()
        .filter(|m| !prompt_enhancer::is_vision_only_model(&m.name))
        .collect();
    if text_models.is_empty() {
        return draft_query.to_string();
    }
    text_models.sort_by_key(|m| m.size_bytes);
    let model = text_models[0].name.clone();

    let req = ollama_client::OllamaChatRequest {
        model,
        messages: vec![
            ollama_client::OllamaChatMessage {
                role: "system".into(),
                content: {
                    let base = format!(
                        "Fix speech-to-text typos and extract ONLY the exact search query for {service} (creator, channel, song, artist, or topic). Remove filler words like open, play, start, new, latest, video, song, on {service}. Reply with ONLY the clean query (1-5 words), no quotes, no explanation."
                    );
                    if learned_rules.trim().is_empty() {
                        base
                    } else {
                        format!("{base}\nUser-taught corrections to follow:\n{learned_rules}")
                    }
                },
            },
            ollama_client::OllamaChatMessage {
                role: "user".into(),
                content: format!("Spoken/typed request: {raw_prompt}"),
            },
        ],
        stream: false,
        format: None,
    };

    let Ok(resp) =
        ollama_client::chat_once_with_timeout(&addr, &req, std::time::Duration::from_secs(4)).await
    else {
        return draft_query.to_string();
    };
    let cleaned = resp
        .content
        .lines()
        .next()
        .unwrap_or("")
        .trim()
        .trim_matches(|c: char| matches!(c, '"' | '\'' | '.' | ',' | '?' | '!' | '`' | '*'))
        .to_string();
    if cleaned.is_empty()
        || cleaned.len() > 60
        || cleaned.contains('\n')
        || cleaned.contains(';')
        || cleaned.contains('|')
        || cleaned.contains('&')
    {
        return draft_query.to_string();
    }
    cleaned
}

async fn orchestrator_run(
    State(state): State<AppState>,
    Json(mut req): Json<orchestrator::OrchestratorRequest>,
) -> Response {
    // 0a. Self-learning feedback: let the user talk back and teach NexusBlob corrections.
    // Never grants permission for sensitive operations — only stores query/phrase/preference lessons.
    if req.input_source.trim() == "user_typed" {
        let (last_service, last_query) = state
            .last_action
            .lock()
            .ok()
            .and_then(|g| g.clone())
            .map(|(s, q)| (Some(s), Some(q)))
            .unwrap_or((None, None));
        if let Some(fb) = workflows::parse_teaching_feedback(
            &req.message,
            last_service.as_deref(),
            last_query.as_deref(),
        ) {
            match state.workflows.upsert_correction(
                fb.kind,
                &fb.wrong_text,
                &fb.right_text,
                &fb.service,
            ) {
                Ok(saved) => {
                    let reply = if saved.kind == "instruction" {
                        format!("Got it! I learned this rule: \"{}\".", saved.right_text)
                    } else {
                        format!(
                            "Got it! Learned: next time I'll use \"{}\" instead of \"{}\".",
                            saved.right_text, saved.wrong_text
                        )
                    };
                    return (
                        StatusCode::OK,
                        Json(serde_json::json!({
                            "handled": true,
                            "layer": "fast_router",
                            "ok": true,
                            "mode": "learned",
                            "reply": reply,
                            "needs_confirmation": false,
                            "learned_correction": saved,
                            "steps": [{
                                "layer": "self_learning",
                                "action": "save_correction",
                                "target": saved.right_text,
                                "verified": true,
                                "detail": reply
                            }]
                        })),
                    )
                        .into_response();
                }
                Err(err) => {
                    return (
                        StatusCode::OK,
                        Json(serde_json::json!({
                            "handled": true,
                            "layer": "fast_router",
                            "ok": false,
                            "mode": "failed",
                            "reply": format!("Could not save that lesson: {err}"),
                            "needs_confirmation": false,
                            "steps": []
                        })),
                    )
                        .into_response();
                }
            }
        }
        // Apply any previously taught phrase/query corrections before routing.
        let corrected_msg = state.workflows.apply_text_corrections(&req.message, None);
        if corrected_msg != req.message {
            req.message = corrected_msg;
        }
    }

    // 0b. Interactive multi-turn follow-up for saving Notepad code ("yes" -> "in D drive").
    if req.input_source.trim() == "user_typed" {
        let low_msg = req.message.trim().to_ascii_lowercase();
        let mut guard = state.pending_save.lock().expect("pending_save mutex poisoned");
        if let Some(pending) = guard.clone() {
            let is_cancel = low_msg == "no"
                || low_msg == "nope"
                || low_msg.contains("don't save")
                || low_msg.contains("do not save")
                || low_msg.contains("cancel");
            if is_cancel {
                *guard = None;
                return (
                    StatusCode::OK,
                    Json(serde_json::json!({
                        "handled": true,
                        "layer": "fast_router",
                        "ok": true,
                        "mode": "executed",
                        "reply": "Okay, I won't save it.",
                        "needs_confirmation": false,
                        "steps": []
                    })),
                )
                    .into_response();
            }

            match pending.stage {
                PendingSaveStage::AskWantSave => {
                    let is_yes = low_msg == "yes"
                        || low_msg == "yeah"
                        || low_msg == "yep"
                        || low_msg == "yup"
                        || low_msg == "sure"
                        || low_msg.contains("save it")
                        || low_msg.contains("yes save");
                    if is_yes {
                        *guard = Some(PendingSaveState {
                            stage: PendingSaveStage::AskLocation,
                            ..pending
                        });
                        return (
                            StatusCode::OK,
                            Json(serde_json::json!({
                                "handled": true,
                                "layer": "fast_router",
                                "ok": true,
                                "mode": "executed",
                                "reply": "Sure! Where should I save it? (for example: D drive, E drive, Desktop, or Documents)",
                                "needs_confirmation": false,
                                "steps": []
                            })),
                        )
                            .into_response();
                    }
                    // Unrelated new command clears pending prompt cleanly.
                    *guard = None;
                }
                PendingSaveStage::AskLocation => {
                    match orchestrator::resolve_save_directory(&req.message) {
                        Ok(dir) => {
                            match orchestrator::write_non_overwriting_file(
                                &dir,
                                &pending.filename,
                                &pending.content,
                            ) {
                                Ok(saved_path) => {
                                    *guard = None;
                                    let reply = format!(
                                        "Saved! Your file is at {}.",
                                        saved_path.display()
                                    );
                                    return (
                                        StatusCode::OK,
                                        Json(serde_json::json!({
                                            "handled": true,
                                            "layer": "fast_router",
                                            "ok": true,
                                            "mode": "executed",
                                            "reply": reply,
                                            "needs_confirmation": false,
                                            "steps": []
                                        })),
                                    )
                                        .into_response();
                                }
                                Err(err) => {
                                    return (
                                        StatusCode::OK,
                                        Json(serde_json::json!({
                                            "handled": true,
                                            "layer": "fast_router",
                                            "ok": false,
                                            "mode": "failed",
                                            "reply": err,
                                            "needs_confirmation": false,
                                            "steps": []
                                        })),
                                    )
                                        .into_response();
                                }
                            }
                        }
                        Err(not_found_msg) => {
                            // Keep AskLocation active so user can give another drive/folder!
                            return (
                                StatusCode::OK,
                                Json(serde_json::json!({
                                    "handled": true,
                                    "layer": "fast_router",
                                    "ok": false,
                                    "mode": "executed",
                                    "reply": not_found_msg,
                                    "needs_confirmation": false,
                                    "steps": []
                                })),
                            )
                                .into_response();
                        }
                    }
                }
            }
        }
    }

    // Universal allowlisted "open Notepad and type <text>" using real Win32 SendInput.
    #[cfg(windows)]
    if req.input_source.trim() == "user_typed" {
        if let Some(task) = orchestrator::plan_open_and_type_task(&req.message) {
            if !state.computer.enabled.load(Ordering::SeqCst) {
                return (
                    StatusCode::OK,
                    Json(serde_json::json!({
                        "handled": true,
                        "layer": "fast_router",
                        "ok": false,
                        "mode": "failed",
                        "reply": "To type inside Notepad, please turn on Enable Control in Actions & Routines first.",
                        "needs_confirmation": false,
                        "steps": []
                    })),
                )
                    .into_response();
            }
            if state.computer.emergency_stop.is_stopped() {
                return (
                    StatusCode::OK,
                    Json(serde_json::json!({
                        "handled": true,
                        "layer": "gateway_blocked",
                        "ok": false,
                        "mode": "blocked",
                        "reply": "Emergency Stop is active. Click Reset Stop before running actions.",
                        "needs_confirmation": false,
                        "steps": []
                    })),
                )
                    .into_response();
            }
            // Reuse existing Notepad window if open (Phase 1 Window Manager), else launch it.
            let existing_hwnd = nexus_computer::list_open_windows()
                .into_iter()
                .find(|w| w.exe_name.eq_ignore_ascii_case(task.exe) && !w.is_blocked)
                .map(|w| w.hwnd);
            if let Some(hwnd) = existing_hwnd {
                let _ = nexus_computer::perform_window_action(
                    hwnd,
                    &nexus_computer::WindowAction::Activate,
                );
            } else if let Err(err) = std::process::Command::new(task.exe).spawn() {
                return (
                    StatusCode::OK,
                    Json(serde_json::json!({
                        "handled": true,
                        "layer": "fast_router",
                        "ok": false,
                        "mode": "failed",
                        "reply": format!("Could not launch {}: {err}", task.app_name),
                        "needs_confirmation": false,
                        "steps": []
                    })),
                )
                    .into_response();
            }

            let state_clone = state.clone();
            let text_to_type = task.text.clone();
            let start_gen = state.computer.emergency_stop.generation();
            tokio::spawn(async move {
                tokio::time::sleep(std::time::Duration::from_millis(1600)).await;
                if state_clone.computer.emergency_stop.is_cancelled_since(start_gen)
                    || !state_clone.computer.enabled.load(Ordering::SeqCst)
                {
                    return;
                }
                let unlocked = nexus_computer::is_desktop_unlocked();
                let Ok(live_window) = nexus_computer::capture_foreground_window() else {
                    return;
                };
                state_clone
                    .computer
                    .session_gate
                    .approve_for_session(&live_window.exe_name);
                let bound = BoundTargetWindow {
                    expected_hwnd: live_window.hwnd,
                    expected_pid: live_window.pid,
                    expected_exe: live_window.exe_name.clone(),
                    is_builtin_allowlisted: true,
                };
                let backend = nexus_computer::Win32InputBackend::new();
                let _ = state_clone.computer.engine.validate_and_dispatch(
                    &backend,
                    &InputCommand::TypeText { text: text_to_type },
                    &bound,
                    &live_window,
                    &state_clone.computer.emergency_stop,
                    &state_clone.computer.session_gate,
                    unlocked,
                    false,
                    "",
                );
            });

            // Store pending interactive save state so user can reply "yes" -> "in D drive".
            {
                let mut guard = state.pending_save.lock().expect("pending_save mutex poisoned");
                *guard = Some(PendingSaveState {
                    content: task.text.clone(),
                    filename: task.suggested_filename.clone(),
                    stage: PendingSaveStage::AskWantSave,
                });
            }

            let reply = if task.is_python_code {
                "Done! I typed Python Hello World in Notepad. Do you want to save this code?".to_string()
            } else {
                format!(
                    "Done! I typed \"{}\" in {}. Do you want to save it?",
                    task.text, task.app_name
                )
            };
            return (
                StatusCode::OK,
                Json(serde_json::json!({
                    "handled": true,
                    "layer": "fast_router",
                    "ok": true,
                    "mode": "executed",
                    "reply": reply,
                    "needs_confirmation": false,
                    "steps": [
                        {
                            "layer": "desktop_input",
                            "action": "open_and_type",
                            "target": task.app_name,
                            "verified": true,
                            "detail": reply
                        }
                    ]
                })),
            )
                .into_response();
        }
    }

    // When mouse & keyboard control is Armed, run the REAL visual workflow:
    // Open homepage -> wait -> move mouse to search bar & click -> type query -> Enter -> (optional) click first result!
    #[cfg(windows)]
    if req.input_source.trim() == "user_typed"
        && state.computer.enabled.load(Ordering::SeqCst)
        && !state.computer.emergency_stop.is_stopped()
    {
        let prev_service = state
            .last_action
            .lock()
            .ok()
            .and_then(|g| g.clone().map(|(s, _)| s));
        let explicit_new_page = orchestrator::wants_new_page(&req.message);
        let planned = orchestrator::plan_visual_web_task(&req.message).or_else(|| {
            prev_service
                .as_deref()
                .and_then(|svc| orchestrator::plan_follow_up_web_task(&req.message, svc))
        });

        if let Some(mut task) = planned {
            // Use the local AI brain (only when noisy) + any user-taught rules to fix typos & extract the clean query.
            let learned_rules = state.workflows.format_instruction_rules(Some(task.service));
            task.query = smart_clean_query_with_ai(&req.message, task.service, &task.query, &learned_rules).await;
            // Apply service-specific learned query aliases right after AI cleaning.
            task.query = state.workflows.apply_text_corrections(&task.query, Some(task.service));

            let reuse_same_tab = !explicit_new_page
                && prev_service.as_deref() == Some(task.service);

            if let Ok(mut guard) = state.last_action.lock() {
                *guard = Some((task.service.to_string(), task.query.clone()));
            }
            // Build the target search URL.
            let encoded = orchestrator::percent_encode_query(&task.query);
            let launch_url = match task.service {
                "spotify" => format!("https://open.spotify.com/search/{encoded}"),
                "youtube" => format!("https://www.youtube.com/results?search_query={encoded}"),
                _ => task.homepage_url.to_string(),
            };
            // Only open a brand-new browser tab when we're NOT reusing the already-open Spotify/YouTube tab.
            if !reuse_same_tab {
                if let Err(err) = orchestrator::launch_homepage_url(&launch_url) {
                    return (
                        StatusCode::OK,
                        Json(serde_json::json!({
                            "handled": true,
                            "layer": "fast_router",
                            "ok": false,
                            "mode": "failed",
                            "reply": err,
                            "needs_confirmation": false,
                            "steps": []
                        })),
                    )
                        .into_response();
                }
            }

            let state_clone = state.clone();
            let query = task.query.clone();
            let service = task.service;
            let auto_click = task.auto_click_result;
            let nav_url_same_tab = if reuse_same_tab {
                Some(launch_url.clone())
            } else {
                None
            };
            let sw = state.computer.screen_width;
            let sh = state.computer.screen_height;

            let start_gen = state.computer.emergency_stop.generation();
            tokio::spawn(async move {
                let run_step = |cmd: InputCommand| -> bool {
                    if state_clone.computer.emergency_stop.is_cancelled_since(start_gen)
                        || !state_clone.computer.enabled.load(Ordering::SeqCst)
                    {
                        return false;
                    }
                    let unlocked = nexus_computer::is_desktop_unlocked();
                    let Ok(live_window) = nexus_computer::capture_foreground_window() else {
                        return false;
                    };
                    if live_window.blocked {
                        return false;
                    }
                    state_clone
                        .computer
                        .session_gate
                        .approve_for_session(&live_window.exe_name);
                    let bound = BoundTargetWindow {
                        expected_hwnd: live_window.hwnd,
                        expected_pid: live_window.pid,
                        expected_exe: live_window.exe_name.clone(),
                        is_builtin_allowlisted: false,
                    };
                    let backend = nexus_computer::Win32InputBackend::new();
                    state_clone
                        .computer
                        .engine
                        .validate_and_dispatch(
                            &backend,
                            &cmd,
                            &bound,
                            &live_window,
                            &state_clone.computer.emergency_stop,
                            &state_clone.computer.session_gate,
                            unlocked,
                            false,
                            "",
                        )
                        .is_ok()
                };

                // Helper: bring the user's browser window to the foreground (Phase 1 Window Manager)
                // so clicks and typing always land inside the browser instead of behind NexusBlob.
                let focus_browser = || {
                    let browsers = ["chrome.exe", "msedge.exe", "brave.exe", "firefox.exe", "opera.exe"];
                    if let Some(w) = nexus_computer::list_open_windows().into_iter().find(|win| {
                        !win.is_blocked
                            && browsers
                                .iter()
                                .any(|b| win.exe_name.eq_ignore_ascii_case(b))
                    }) {
                        let _ = nexus_computer::perform_window_action(
                            w.hwnd,
                            &nexus_computer::WindowAction::Activate,
                        );
                    }
                };

                // When reusing the already-open Spotify/YouTube tab, focus the browser and navigate
                // inside the SAME tab with Ctrl+L instead of opening a new tab.
                if let Some(ref url_same) = nav_url_same_tab {
                    focus_browser();
                    tokio::time::sleep(std::time::Duration::from_millis(350)).await;
                    let _ = run_step(InputCommand::Hotkey {
                        keys: vec!["Ctrl".into(), "L".into()],
                    });
                    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
                    let _ = run_step(InputCommand::TypeText {
                        text: url_same.clone(),
                    });
                    tokio::time::sleep(std::time::Duration::from_millis(120)).await;
                    let _ = run_step(InputCommand::Hotkey {
                        keys: vec!["Enter".into()],
                    });
                }

                if service == "spotify" {
                    // Wait for Spotify search results to render, ensure browser is focused,
                    // then double-click the first song row in Songs list.
                    tokio::time::sleep(std::time::Duration::from_millis(4500)).await;
                    focus_browser();
                    tokio::time::sleep(std::time::Duration::from_millis(250)).await;
                    if auto_click {
                        let rx = (sw as f32 * 0.56) as i32;
                        let ry = (sh as f32 * 0.34) as i32;
                        if run_step(InputCommand::MouseMove { x: rx, y: ry }) {
                            tokio::time::sleep(std::time::Duration::from_millis(250)).await;
                            let _ = run_step(InputCommand::MouseClick {
                                x: rx,
                                y: ry,
                                button: nexus_computer::MouseButton::Left,
                            });
                            tokio::time::sleep(std::time::Duration::from_millis(120)).await;
                            let _ = run_step(InputCommand::MouseClick {
                                x: rx,
                                y: ry,
                                button: nexus_computer::MouseButton::Left,
                            });
                        }
                        // If the click opened a Playlist/Album page (like "Top Trending Songs"),
                        // click the big green Play button under the cover art.
                        tokio::time::sleep(std::time::Duration::from_millis(1800)).await;
                        let px = (sw as f32 * 0.095) as i32;
                        let py = (sh as f32 * 0.555) as i32;
                        if run_step(InputCommand::MouseMove { x: px, y: py }) {
                            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
                            let _ = run_step(InputCommand::MouseClick {
                                x: px,
                                y: py,
                                button: nexus_computer::MouseButton::Left,
                            });
                        }
                    }
                    return;
                }

                // 1. Wait for browser tab to load homepage and bring browser to foreground
                tokio::time::sleep(std::time::Duration::from_millis(3500)).await;
                focus_browser();
                tokio::time::sleep(std::time::Duration::from_millis(250)).await;

                // Skip re-typing into YouTube's search bar when we already navigated directly to /results?search_query=
                if nav_url_same_tab.is_none() || service != "youtube" {
                    let (sx, sy) = match service {
                        "youtube" => ((sw as f32 * 0.45) as i32, (sh as f32 * 0.145) as i32),
                        "amazon" => ((sw as f32 * 0.48) as i32, (sh as f32 * 0.145) as i32),
                        _ => ((sw as f32 * 0.45) as i32, (sh as f32 * 0.16) as i32),
                    };
                    if !run_step(InputCommand::MouseMove { x: sx, y: sy }) {
                        return;
                    }
                    tokio::time::sleep(std::time::Duration::from_millis(250)).await;
                    if !run_step(InputCommand::MouseClick {
                        x: sx,
                        y: sy,
                        button: nexus_computer::MouseButton::Left,
                    }) {
                        return;
                    }
                    tokio::time::sleep(std::time::Duration::from_millis(350)).await;

                    // 3. Type query visibly using real Win32 keyboard SendInput
                    if !run_step(InputCommand::TypeText { text: query }) {
                        return;
                    }
                    tokio::time::sleep(std::time::Duration::from_millis(300)).await;

                    // 4. Press Enter to submit search
                    if !run_step(InputCommand::Hotkey {
                        keys: vec!["Enter".into()],
                    }) {
                        return;
                    }
                }

                // 5. If user asked to play / open any video, scroll past top Sponsored ad on YouTube & click first real video
                if auto_click {
                    tokio::time::sleep(std::time::Duration::from_millis(3200)).await;
                    if service == "youtube" {
                        let _ = run_step(InputCommand::MouseScroll { delta_y: -420 });
                        tokio::time::sleep(std::time::Duration::from_millis(450)).await;
                    }
                    let (rx, ry) = match service {
                        "youtube" => ((sw as f32 * 0.35) as i32, (sh as f32 * 0.46) as i32),
                        "spotify" => ((sw as f32 * 0.42) as i32, (sh as f32 * 0.34) as i32),
                        _ => ((sw as f32 * 0.38) as i32, (sh as f32 * 0.45) as i32),
                    };
                    if run_step(InputCommand::MouseMove { x: rx, y: ry }) {
                        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
                        let _ = run_step(InputCommand::MouseClick {
                            x: rx,
                            y: ry,
                            button: nexus_computer::MouseButton::Left,
                        });
                    }

                    // For YouTube, watch for a skippable 5-second ad using offline Windows OCR
                    // on a blocking thread with gentle 2s polling (max 5 checks) so CPU stays low
                    // and the async HTTP server is never blocked.
                    if service == "youtube" {
                        for _ in 0..5 {
                            tokio::time::sleep(std::time::Duration::from_millis(2000)).await;
                            if state_clone.computer.emergency_stop.is_cancelled_since(start_gen)
                                || !state_clone.computer.enabled.load(Ordering::SeqCst)
                            {
                                break;
                            }
                            let Ok(ocr) =
                                tokio::task::spawn_blocking(ocr_win::observe_primary_screen).await
                            else {
                                continue;
                            };
                            if ocr.ok {
                                if let Some((bx, by)) =
                                    orchestrator::find_skip_ad_button(&ocr.boxes, sw, sh)
                                {
                                    if run_step(InputCommand::MouseMove { x: bx, y: by }) {
                                        tokio::time::sleep(std::time::Duration::from_millis(200))
                                            .await;
                                        let _ = run_step(InputCommand::MouseClick {
                                            x: bx,
                                            y: by,
                                            button: nexus_computer::MouseButton::Left,
                                        });
                                    }
                                    break;
                                }
                            }
                        }
                    }
                }
            });

            let service_label = match task.service {
                "spotify" => "Spotify",
                "youtube" => "YouTube",
                "amazon" => "Amazon",
                "github" => "GitHub",
                "wikipedia" => "Wikipedia",
                "reddit" => "Reddit",
                _ => "Google",
            };
            let reply = if task.auto_click_result {
                format!("Yes! Opening {service_label} and playing \"{}\".", task.query)
            } else {
                format!("Yes! Opening {service_label} and searching for \"{}\".", task.query)
            };
            return (
                StatusCode::OK,
                Json(serde_json::json!({
                    "handled": true,
                    "layer": "fast_router",
                    "ok": true,
                    "mode": "executed",
                    "reply": reply,
                    "needs_confirmation": false,
                    "steps": [
                        {
                            "layer": "desktop_input",
                            "action": "visual_web_search",
                            "target": task.query,
                            "verified": true,
                            "detail": reply
                        }
                    ],
                    "raw": {
                        "handled": true,
                        "executed": true,
                        "mode": "executed",
                        "action": "open_url",
                        "target": task.homepage_url,
                        "reply": reply
                    }
                })),
            )
                .into_response();
        }
    }

    let rust_res = orchestrator::run_rust_orchestrator(&req, true);
    if rust_res.handled {
        if rust_res.ok {
            if let Some(svc) = orchestrator::detect_bare_media_service(&req.message) {
                if let Ok(mut guard) = state.last_action.lock() {
                    *guard = Some((svc.to_string(), String::new()));
                }
            }
        }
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

#[derive(Deserialize)]
struct RegistryUpsertRequest {
    name: String,
    kind: String,
    target: String,
}

async fn registry_list(State(state): State<AppState>) -> Response {
    match state.workflows.list_registry() {
        Ok(items) => (StatusCode::OK, Json(items)).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({ "error": e }))).into_response(),
    }
}

async fn registry_upsert(
    State(state): State<AppState>,
    Json(req): Json<RegistryUpsertRequest>,
) -> Response {
    match state.workflows.upsert_registry(&req.name, &req.kind, &req.target) {
        Ok(item) => (StatusCode::OK, Json(item)).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, Json(serde_json::json!({ "error": e }))).into_response(),
    }
}

async fn registry_delete(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<i64>,
) -> Response {
    match state.workflows.delete_registry(id) {
        Ok(deleted) => (StatusCode::OK, Json(serde_json::json!({ "deleted": deleted, "id": id }))).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({ "error": e }))).into_response(),
    }
}

#[derive(Deserialize)]
struct WorkflowSaveRequest {
    name: String,
    app_name: String,
    intent: String,
    steps: Vec<workflows::WorkflowStep>,
}

#[derive(Deserialize)]
struct WorkflowInstantiateRequest {
    #[serde(default)]
    params: std::collections::HashMap<String, String>,
}

#[derive(Deserialize)]
struct WorkflowOutcomeRequest {
    succeeded: bool,
}

async fn workflows_list(State(state): State<AppState>) -> Response {
    match state.workflows.list_workflows() {
        Ok(items) => (StatusCode::OK, Json(items)).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({ "error": e }))).into_response(),
    }
}

async fn workflows_save(
    State(state): State<AppState>,
    Json(req): Json<WorkflowSaveRequest>,
) -> Response {
    match state.workflows.save_workflow(&req.name, &req.app_name, &req.intent, req.steps) {
        Ok(item) => (StatusCode::OK, Json(item)).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, Json(serde_json::json!({ "error": e }))).into_response(),
    }
}

async fn workflows_instantiate(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<i64>,
    Json(req): Json<WorkflowInstantiateRequest>,
) -> Response {
    match state.workflows.get_workflow(id) {
        Ok(wf) => {
            let steps = workflows::instantiate_steps(&wf.steps, &req.params);
            let needs_fresh_approval = steps.iter().any(|s| s.requires_fresh_approval);
            (
                StatusCode::OK,
                Json(serde_json::json!({
                    "workflow_id": wf.id,
                    "name": wf.name,
                    "version": wf.version,
                    "confidence": wf.confidence,
                    "needs_fresh_approval": needs_fresh_approval,
                    "steps": steps,
                })),
            )
                .into_response()
        }
        Err(e) => (StatusCode::NOT_FOUND, Json(serde_json::json!({ "error": e }))).into_response(),
    }
}

async fn workflows_outcome(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<i64>,
    Json(req): Json<WorkflowOutcomeRequest>,
) -> Response {
    match state.workflows.record_outcome(id, req.succeeded) {
        Ok(item) => (StatusCode::OK, Json(item)).into_response(),
        Err(e) => (StatusCode::NOT_FOUND, Json(serde_json::json!({ "error": e }))).into_response(),
    }
}

#[derive(Deserialize)]
struct LearningUpsertRequest {
    #[serde(default = "default_learning_kind")]
    kind: String,
    #[serde(default)]
    wrong_text: String,
    right_text: String,
    #[serde(default = "default_learning_service")]
    service: String,
}

fn default_learning_kind() -> String {
    "phrase_fix".to_string()
}

fn default_learning_service() -> String {
    "any".to_string()
}

async fn learning_list(State(state): State<AppState>) -> Response {
    match state.workflows.list_corrections() {
        Ok(items) => (StatusCode::OK, Json(serde_json::json!({ "corrections": items }))).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({ "error": e }))).into_response(),
    }
}

async fn learning_upsert(
    State(state): State<AppState>,
    Json(req): Json<LearningUpsertRequest>,
) -> Response {
    match state.workflows.upsert_correction(&req.kind, &req.wrong_text, &req.right_text, &req.service) {
        Ok(item) => (StatusCode::OK, Json(item)).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, Json(serde_json::json!({ "error": e }))).into_response(),
    }
}

async fn learning_delete(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<i64>,
) -> Response {
    match state.workflows.delete_correction(id) {
        Ok(true) => (StatusCode::OK, Json(serde_json::json!({ "deleted": true, "id": id }))).into_response(),
        Ok(false) => (StatusCode::NOT_FOUND, Json(serde_json::json!({ "error": "Correction not found" }))).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({ "error": e }))).into_response(),
    }
}

#[derive(Deserialize)]
struct RecoveryRecordRequest {
    operation: String,
    original_path: String,
    #[serde(default)]
    dest_path: String,
    #[serde(default = "default_journal_move")]
    recovery_method: String,
    #[serde(default)]
    backup_path: String,
    #[serde(default)]
    detail: String,
}

fn default_journal_move() -> String {
    "journal_move".to_string()
}

#[derive(Deserialize)]
struct RecoveryStatusRequest {
    status: String,
    #[serde(default)]
    detail: String,
}

async fn recovery_list(State(state): State<AppState>) -> Response {
    match state.recovery.list_entries(50) {
        Ok(items) => (StatusCode::OK, Json(items)).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({ "error": e }))).into_response(),
    }
}

async fn recovery_record(
    State(state): State<AppState>,
    Json(req): Json<RecoveryRecordRequest>,
) -> Response {
    match state.recovery.prepare_entry(
        &req.operation,
        &req.original_path,
        &req.dest_path,
        &req.recovery_method,
        &req.backup_path,
        &req.detail,
    ) {
        Ok(item) => (StatusCode::OK, Json(item)).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, Json(serde_json::json!({ "error": e }))).into_response(),
    }
}

async fn recovery_update_status(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<i64>,
    Json(req): Json<RecoveryStatusRequest>,
) -> Response {
    match state.recovery.update_status(id, &req.status, &req.detail) {
        Ok(item) => (StatusCode::OK, Json(item)).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, Json(serde_json::json!({ "error": e }))).into_response(),
    }
}

async fn recovery_undo(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<i64>,
) -> Response {
    match state.recovery.undo_entry(id) {
        Ok(item) => (StatusCode::OK, Json(item)).into_response(),
        Err(recovery::UndoError::NotFound(e)) => {
            (StatusCode::NOT_FOUND, Json(serde_json::json!({ "error": e }))).into_response()
        }
        Err(recovery::UndoError::Conflict(e)) => {
            (StatusCode::CONFLICT, Json(serde_json::json!({ "error": e }))).into_response()
        }
        Err(recovery::UndoError::NotRecoverable(e)) => (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(serde_json::json!({ "error": e })),
        )
            .into_response(),
        Err(recovery::UndoError::Io(e)) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "error": e })),
        )
            .into_response(),
    }
}

#[derive(Deserialize)]
struct WaitWindowRequest {
    #[serde(default)]
    expected_contains: String,
    #[serde(default = "default_wait_timeout_ms")]
    timeout_ms: u64,
}

fn default_wait_timeout_ms() -> u64 {
    5000
}

async fn safety_evaluate(
    Json(req): Json<safety_gateway::ActionEvaluationRequest>,
) -> Json<safety_gateway::ActionEvaluationResult> {
    Json(safety_gateway::evaluate_action(&req))
}

fn action_state_err_response(err: action_state::ActionStateError) -> Response {
    match err {
        action_state::ActionStateError::NotFound(msg) => {
            (StatusCode::NOT_FOUND, Json(serde_json::json!({ "detail": msg }))).into_response()
        }
        action_state::ActionStateError::Conflict(msg) => {
            (StatusCode::CONFLICT, Json(serde_json::json!({ "detail": msg }))).into_response()
        }
        action_state::ActionStateError::BadRequest(msg) => {
            (StatusCode::BAD_REQUEST, Json(serde_json::json!({ "detail": msg }))).into_response()
        }
        action_state::ActionStateError::Db(msg) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "detail": msg })),
        )
            .into_response(),
    }
}

#[derive(Deserialize)]
struct ActionExecListQuery {
    limit: Option<usize>,
}

async fn action_exec_list(
    State(state): State<AppState>,
    Query(q): Query<ActionExecListQuery>,
) -> Response {
    match state.action_states.list(q.limit.unwrap_or(50)) {
        Ok(items) => (StatusCode::OK, Json(serde_json::json!({ "executions": items }))).into_response(),
        Err(e) => action_state_err_response(e),
    }
}

async fn action_exec_create(
    State(state): State<AppState>,
    Json(req): Json<action_state::CreateActionExecRequest>,
) -> Response {
    match state.action_states.create(&req) {
        Ok(item) => (StatusCode::OK, Json(item)).into_response(),
        Err(e) => action_state_err_response(e),
    }
}

async fn action_exec_transition(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
    Json(req): Json<action_state::TransitionActionExecRequest>,
) -> Response {
    match state.action_states.transition(&id, &req) {
        Ok(item) => (StatusCode::OK, Json(item)).into_response(),
        Err(e) => action_state_err_response(e),
    }
}

async fn action_exec_retry(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    match state.action_states.retry(&id) {
        Ok(item) => (StatusCode::OK, Json(item)).into_response(),
        Err(e) => action_state_err_response(e),
    }
}

async fn computer_list_windows() -> Json<serde_json::Value> {
    #[cfg(windows)]
    let windows = nexus_computer::list_open_windows();
    #[cfg(not(windows))]
    let windows: Vec<serde_json::Value> = vec![];
    Json(serde_json::json!({ "windows": windows, "engine": "rust" }))
}

async fn computer_desktop_info() -> Json<serde_json::Value> {
    #[cfg(windows)]
    let info = nexus_computer::desktop_info();
    #[cfg(not(windows))]
    let info = serde_json::json!({ "error": "Desktop info is Windows-only" });
    Json(serde_json::json!({ "info": info, "engine": "rust" }))
}

#[derive(Deserialize)]
struct WindowActionRequest {
    hwnd: isize,
    #[serde(default = "default_user_typed_string")]
    input_source: String,
    #[cfg(windows)]
    #[serde(flatten)]
    action: nexus_computer::WindowAction,
}

async fn computer_window_action(
    State(state): State<AppState>,
    Json(req): Json<WindowActionRequest>,
) -> Response {
    if req.input_source.trim() != "user_typed" {
        return (
            StatusCode::FORBIDDEN,
            Json(serde_json::json!({ "error": "Window actions require user_typed input source." })),
        )
            .into_response();
    }
    if !state.computer.enabled.load(Ordering::SeqCst) {
        return (
            StatusCode::FORBIDDEN,
            Json(serde_json::json!({ "error": "Computer control is disabled." })),
        )
            .into_response();
    }
    if state.computer.emergency_stop.is_stopped() {
        return (
            StatusCode::CONFLICT,
            Json(serde_json::json!({ "error": "Emergency Stop is active." })),
        )
            .into_response();
    }
    #[cfg(windows)]
    {
        match nexus_computer::perform_window_action(req.hwnd, &req.action) {
            Ok(()) => (
                StatusCode::OK,
                Json(serde_json::json!({ "ok": true, "hwnd": req.hwnd })),
            )
                .into_response(),
            Err(e) => (
                StatusCode::BAD_REQUEST,
                Json(serde_json::json!({ "ok": false, "error": e })),
            )
                .into_response(),
        }
    }
    #[cfg(not(windows))]
    {
        let _ = req.hwnd;
        (
            StatusCode::NOT_IMPLEMENTED,
            Json(serde_json::json!({ "ok": false, "error": "Windows only" })),
        )
            .into_response()
    }
}

#[derive(Deserialize)]
struct HorizontalScrollRequest {
    delta_x: i32,
    #[serde(default = "default_user_typed_string")]
    input_source: String,
}

async fn computer_scroll_horizontal(
    State(state): State<AppState>,
    Json(req): Json<HorizontalScrollRequest>,
) -> Response {
    if req.input_source.trim() != "user_typed" {
        return (
            StatusCode::FORBIDDEN,
            Json(serde_json::json!({ "error": "Horizontal scroll requires user_typed input source." })),
        )
            .into_response();
    }
    if !state.computer.enabled.load(Ordering::SeqCst) || state.computer.emergency_stop.is_stopped() {
        return (
            StatusCode::FORBIDDEN,
            Json(serde_json::json!({ "error": "Computer control is disabled or Emergency Stop is active." })),
        )
            .into_response();
    }
    #[cfg(windows)]
    {
        match nexus_computer::scroll_horizontal(req.delta_x) {
            Ok(()) => (
                StatusCode::OK,
                Json(serde_json::json!({ "ok": true, "delta_x": req.delta_x })),
            )
                .into_response(),
            Err(e) => (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(serde_json::json!({ "ok": false, "error": e })),
            )
                .into_response(),
        }
    }
    #[cfg(not(windows))]
    {
        let _ = req.delta_x;
        (
            StatusCode::NOT_IMPLEMENTED,
            Json(serde_json::json!({ "ok": false, "error": "Windows only" })),
        )
            .into_response()
    }
}

async fn computer_wait_window(
    State(state): State<AppState>,
    Json(req): Json<WaitWindowRequest>,
) -> Response {
    #[cfg(not(windows))]
    {
        let _ = (state, req);
        return (
            StatusCode::NOT_IMPLEMENTED,
            Json(serde_json::json!({ "ok": false, "error": "Windows only." })),
        )
            .into_response();
    }
    #[cfg(windows)]
    {
        let initial = nexus_computer::capture_foreground_window().ok();
        let initial_hwnd = initial.as_ref().map(|w| w.hwnd).unwrap_or(0);
        let needle = req.expected_contains.trim().to_ascii_lowercase();
        let max_wait = std::time::Duration::from_millis(req.timeout_ms.clamp(200, 15_000));
        let start = std::time::Instant::now();
        let start_gen = state.computer.emergency_stop.generation();

        loop {
            if state.computer.emergency_stop.is_cancelled_since(start_gen) {
                return (
                    StatusCode::CONFLICT,
                    Json(serde_json::json!({ "ok": false, "reason": "emergency_stopped" })),
                )
                    .into_response();
            }
            if let Ok(win) = nexus_computer::capture_foreground_window() {
                let hay = format!("{} {}", win.title, win.exe_name).to_ascii_lowercase();
                let matched = if !needle.is_empty() {
                    hay.contains(&needle)
                } else {
                    win.hwnd != 0 && win.hwnd != initial_hwnd
                };
                if matched {
                    return (
                        StatusCode::OK,
                        Json(serde_json::json!({
                            "ok": true,
                            "elapsed_ms": start.elapsed().as_millis() as u64,
                            "window": win,
                        })),
                    )
                        .into_response();
                }
            }
            if start.elapsed() >= max_wait {
                return (
                    StatusCode::OK,
                    Json(serde_json::json!({
                        "ok": false,
                        "reason": "timeout",
                        "elapsed_ms": start.elapsed().as_millis() as u64,
                        "window": nexus_computer::capture_foreground_window().ok(),
                    })),
                )
                    .into_response();
            }
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
    }
}

fn default_user_typed_string() -> String {
    "user_typed".to_string()
}

#[derive(Deserialize)]
struct PlannerValidateRequest {
    plan_json: String,
    user_task: String,
    #[serde(default = "default_user_typed_string")]
    input_source: String,
    #[serde(default)]
    explicit_fresh_approval: bool,
}

#[derive(Deserialize)]
struct PlannerReplayRequest {
    #[serde(default)]
    params: std::collections::HashMap<String, String>,
    #[serde(default)]
    user_task: String,
    #[serde(default = "default_user_typed_string")]
    input_source: String,
    #[serde(default)]
    explicit_fresh_approval: bool,
}

async fn planner_validate(Json(req): Json<PlannerValidateRequest>) -> Response {
    match adaptive_planner::validate_plan_json(
        &req.plan_json,
        &req.user_task,
        &req.input_source,
        req.explicit_fresh_approval,
    ) {
        Ok(report) => (StatusCode::OK, Json(report)).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, Json(serde_json::json!({ "error": e }))).into_response(),
    }
}

async fn planner_replay(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<i64>,
    Json(req): Json<PlannerReplayRequest>,
) -> Response {
    match adaptive_planner::prepare_verified_replay(
        &state.workflows,
        id,
        &req.params,
        &req.user_task,
        &req.input_source,
        req.explicit_fresh_approval,
    ) {
        Ok(report) => (StatusCode::OK, Json(report)).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, Json(serde_json::json!({ "error": e }))).into_response(),
    }
}

#[derive(Deserialize)]
struct ConversationSearchQuery {
    q: String,
    limit: Option<usize>,
}

#[derive(Deserialize)]
struct ConversationListQuery {
    limit: Option<usize>,
    #[serde(default)]
    include_archived: bool,
    project_id: Option<String>,
}

#[derive(Deserialize)]
struct ConversationGetQuery {
    branch_id: Option<String>,
}

fn conv_err_response(err: conversations::ConversationError) -> Response {
    match err {
        conversations::ConversationError::BadRequest(msg) => {
            (StatusCode::BAD_REQUEST, Json(serde_json::json!({ "detail": msg }))).into_response()
        }
        conversations::ConversationError::NotFound(msg) => {
            (StatusCode::NOT_FOUND, Json(serde_json::json!({ "detail": msg }))).into_response()
        }
        conversations::ConversationError::Db(msg) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "detail": msg })),
        )
            .into_response(),
    }
}

async fn conversations_search(
    State(state): State<AppState>,
    Query(q): Query<ConversationSearchQuery>,
) -> Response {
    let query = q.q.trim();
    if query.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "detail": "Search query cannot be empty" })),
        )
            .into_response();
    }
    match state.conversations.search_conversations(query, q.limit.unwrap_or(25)) {
        Ok(hits) => (StatusCode::OK, Json(hits)).into_response(),
        Err(e) => conv_err_response(e),
    }
}

async fn conversations_list(
    State(state): State<AppState>,
    Query(q): Query<ConversationListQuery>,
) -> Response {
    match state.conversations.list_conversations(
        q.limit.unwrap_or(50),
        q.include_archived,
        q.project_id.as_deref(),
    ) {
        Ok(items) => (StatusCode::OK, Json(items)).into_response(),
        Err(e) => conv_err_response(e),
    }
}

async fn conversations_create(
    State(state): State<AppState>,
    Json(req): Json<conversations::CreateConversationRequest>,
) -> Response {
    match state.conversations.create_conversation(
        &req.title,
        req.project_id.as_deref(),
        req.model_name.as_deref(),
    ) {
        Ok(conv) => (StatusCode::OK, Json(conv)).into_response(),
        Err(e) => conv_err_response(e),
    }
}

async fn conversations_get(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
    Query(q): Query<ConversationGetQuery>,
) -> Response {
    match state.conversations.get_conversation(&id, q.branch_id.as_deref()) {
        Ok(Some(conv)) => (StatusCode::OK, Json(conv)).into_response(),
        Ok(None) => (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({ "detail": "Conversation not found" })),
        )
            .into_response(),
        Err(e) => conv_err_response(e),
    }
}

async fn conversations_append_message(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
    Json(req): Json<conversations::AppendMessageRequest>,
) -> Response {
    match state.conversations.append_message(&id, &req) {
        Ok(Some(msg)) => (StatusCode::OK, Json(msg)).into_response(),
        Ok(None) => (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({ "detail": "Conversation not found" })),
        )
            .into_response(),
        Err(e) => conv_err_response(e),
    }
}

async fn conversations_edit_message(
    State(state): State<AppState>,
    AxumPath((id, message_id)): AxumPath<(String, i64)>,
    Json(req): Json<conversations::EditMessageRequest>,
) -> Response {
    match state.conversations.edit_user_message(&id, message_id, &req.content) {
        Ok(Some(val)) => (StatusCode::OK, Json(val)).into_response(),
        Ok(None) => (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({ "detail": "Conversation or message not found" })),
        )
            .into_response(),
        Err(e) => conv_err_response(e),
    }
}

async fn conversations_regenerate_message(
    State(state): State<AppState>,
    AxumPath((id, message_id)): AxumPath<(String, i64)>,
) -> Response {
    match state.conversations.prepare_regenerate(&id, message_id) {
        Ok(Some(val)) => (StatusCode::OK, Json(val)).into_response(),
        Ok(None) => (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({ "detail": "Conversation or message not found" })),
        )
            .into_response(),
        Err(e) => conv_err_response(e),
    }
}

async fn conversations_delete_message(
    State(state): State<AppState>,
    AxumPath((id, message_id)): AxumPath<(String, i64)>,
) -> Response {
    match state.conversations.delete_message(&id, message_id) {
        Ok(Some(conv)) => (
            StatusCode::OK,
            Json(serde_json::json!({
                "status": "deleted",
                "message_id": message_id,
                "conversation": conv
            })),
        )
            .into_response(),
        Ok(None) => (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({ "detail": "Conversation or message not found" })),
        )
            .into_response(),
        Err(e) => conv_err_response(e),
    }
}

async fn conversations_select_branch(
    State(state): State<AppState>,
    AxumPath((id, branch_id)): AxumPath<(String, String)>,
) -> Response {
    match state.conversations.switch_branch(&id, &branch_id) {
        Ok(Some(conv)) => (StatusCode::OK, Json(conv)).into_response(),
        Ok(None) => (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({ "detail": "Conversation or branch not found" })),
        )
            .into_response(),
        Err(e) => conv_err_response(e),
    }
}

async fn conversations_update(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
    Json(req): Json<conversations::UpdateConversationRequest>,
) -> Response {
    match state.conversations.update_conversation(&id, &req) {
        Ok(Some(conv)) => (StatusCode::OK, Json(conv)).into_response(),
        Ok(None) => (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({ "detail": "Conversation not found" })),
        )
            .into_response(),
        Err(e) => conv_err_response(e),
    }
}

async fn conversations_delete(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    match state.conversations.delete_conversation(&id) {
        Ok(true) => (
            StatusCode::OK,
            Json(serde_json::json!({ "status": "deleted", "id": id })),
        )
            .into_response(),
        Ok(false) => (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({ "detail": "Conversation not found" })),
        )
            .into_response(),
        Err(e) => conv_err_response(e),
    }
}

async fn rust_ai_status() -> Json<ai_core::AiStatusResponse> {
    Json(ai_core::build_status().await)
}

async fn rust_ai_models() -> Json<serde_json::Value> {
    Json(ai_core::list_installed_models_json().await)
}

async fn rust_ai_hardware() -> Json<serde_json::Value> {
    Json(ai_core::build_hardware_snapshot())
}

async fn rust_ai_chat(Json(req): Json<ai_core::AiChatRequest>) -> Response {
    match ai_core::handle_chat(req).await {
        Ok(resp) => (StatusCode::OK, Json(resp)).into_response(),
        Err(e) => (
            StatusCode::BAD_GATEWAY,
            Json(serde_json::json!({ "error": e })),
        )
            .into_response(),
    }
}

async fn rust_ai_enhance_prompt(
    Json(req): Json<prompt_enhancer::EnhancePromptRequest>,
) -> Json<prompt_enhancer::EnhancedPromptResponse> {
    Json(prompt_enhancer::enhance_prompt(&req).await)
}

async fn rust_ollama_health() -> Json<serde_json::Value> {
    let addr = ollama_client::configured_ollama_addr();
    let online = ollama_client::check_health(&addr).await;
    Json(serde_json::json!({
        "online": online,
        "addr": addr,
        "engine": "rust"
    }))
}

async fn rust_ollama_models() -> Response {
    let addr = ollama_client::configured_ollama_addr();
    match ollama_client::list_installed_models(&addr).await {
        Ok(models) => (
            StatusCode::OK,
            Json(serde_json::json!({ "models": models, "engine": "rust" })),
        )
            .into_response(),
        Err(e) => (
            StatusCode::BAD_GATEWAY,
            Json(serde_json::json!({ "error": e, "models": [] })),
        )
            .into_response(),
    }
}

async fn rust_ollama_chat(Json(req): Json<ollama_client::OllamaChatRequest>) -> Response {
    let addr = ollama_client::configured_ollama_addr();
    match ollama_client::chat_once(&addr, &req).await {
        Ok(resp) => (StatusCode::OK, Json(resp)).into_response(),
        Err(e) => (
            StatusCode::BAD_GATEWAY,
            Json(serde_json::json!({ "error": e })),
        )
            .into_response(),
    }
}

struct MpscSseBody(tokio::sync::mpsc::Receiver<Result<hyper::body::Bytes, std::convert::Infallible>>);

impl hyper::body::Body for MpscSseBody {
    type Data = hyper::body::Bytes;
    type Error = std::convert::Infallible;

    fn poll_frame(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Result<hyper::body::Frame<Self::Data>, Self::Error>>> {
        self.0
            .poll_recv(cx)
            .map(|opt| opt.map(|res| res.map(hyper::body::Frame::data)))
    }
}

async fn rust_ollama_chat_stream(Json(req): Json<ollama_client::OllamaChatRequest>) -> Response {
    let addr = ollama_client::configured_ollama_addr();
    match ollama_client::start_chat_sse_stream(addr, req).await {
        Ok(rx) => Response::builder()
            .status(StatusCode::OK)
            .header(header::CONTENT_TYPE, "text/event-stream; charset=utf-8")
            .header(header::CACHE_CONTROL, "no-cache")
            .body(Body::new(MpscSseBody(rx)))
            .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response()),
        Err(e) => (
            StatusCode::BAD_GATEWAY,
            Json(serde_json::json!({ "error": e })),
        )
            .into_response(),
    }
}

#[derive(Deserialize)]
struct CdpPortQuery {
    port: Option<u16>,
}

#[derive(Deserialize)]
struct CdpOpenTabRequest {
    url: String,
    port: Option<u16>,
}

#[derive(Deserialize)]
struct CdpCloseTabRequest {
    id: String,
    port: Option<u16>,
}

async fn rust_browser_status(Query(q): Query<CdpPortQuery>) -> Json<cdp_client::CdpStatus> {
    Json(cdp_client::get_status(q.port.unwrap_or(cdp_client::DEFAULT_CDP_PORT)).await)
}

async fn rust_browser_tabs(Query(q): Query<CdpPortQuery>) -> Response {
    match cdp_client::list_tabs(q.port.unwrap_or(cdp_client::DEFAULT_CDP_PORT)).await {
        Ok(tabs) => (StatusCode::OK, Json(serde_json::json!({ "tabs": tabs, "engine": "rust" }))).into_response(),
        Err(e) => (StatusCode::CONFLICT, Json(serde_json::json!({ "error": e }))).into_response(),
    }
}

async fn rust_browser_open(Json(req): Json<CdpOpenTabRequest>) -> Response {
    match cdp_client::open_tab(req.port.unwrap_or(cdp_client::DEFAULT_CDP_PORT), &req.url).await {
        Ok(tab) => (StatusCode::OK, Json(tab)).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, Json(serde_json::json!({ "error": e }))).into_response(),
    }
}

async fn rust_browser_close(Json(req): Json<CdpCloseTabRequest>) -> Response {
    match cdp_client::close_tab(req.port.unwrap_or(cdp_client::DEFAULT_CDP_PORT), &req.id).await {
        Ok(()) => (StatusCode::OK, Json(serde_json::json!({ "closed": true, "id": req.id }))).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, Json(serde_json::json!({ "error": e }))).into_response(),
    }
}

async fn projects_list(State(state): State<AppState>) -> Response {
    match state.projects.list() {
        Ok(items) => (StatusCode::OK, Json(items)).into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "detail": e })),
        )
            .into_response(),
    }
}

async fn projects_create(
    State(state): State<AppState>,
    Json(req): Json<projects::ProjectCreateRequest>,
) -> Response {
    match state.projects.create(&req) {
        Ok(item) => (StatusCode::OK, Json(item)).into_response(),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "detail": e })),
        )
            .into_response(),
    }
}

async fn projects_get(
    State(state): State<AppState>,
    AxumPath(project_id): AxumPath<String>,
) -> Response {
    match state.projects.get(&project_id) {
        Ok(Some(item)) => (StatusCode::OK, Json(item)).into_response(),
        Ok(None) => (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({ "detail": "Project not found" })),
        )
            .into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "detail": e })),
        )
            .into_response(),
    }
}

async fn projects_approve(
    State(state): State<AppState>,
    AxumPath(project_id): AxumPath<String>,
) -> Response {
    match state.projects.approve(&project_id) {
        Ok(true) => (
            StatusCode::OK,
            Json(serde_json::json!({
                "status": "approved",
                "project_id": project_id,
                "new_state": "active"
            })),
        )
            .into_response(),
        Ok(false) => (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({ "detail": "Project not found" })),
        )
            .into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "detail": e })),
        )
            .into_response(),
    }
}

async fn resources_get_limits(
    State(state): State<AppState>,
) -> Json<resources_limits::ResourceLimitsSnapshot> {
    Json(state.limits.get_snapshot())
}

async fn resources_update_limits(
    State(state): State<AppState>,
    Json(req): Json<resources_limits::LimitUpdateRequest>,
) -> Response {
    match state.limits.update(&req) {
        Ok(limits) => (
            StatusCode::OK,
            Json(serde_json::json!({ "status": "updated", "limits": limits })),
        )
            .into_response(),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "detail": e })),
        )
            .into_response(),
    }
}

async fn voice_get_status(State(state): State<AppState>) -> Json<serde_json::Value> {
    let settings = state.voice.get_settings();
    Json(serde_json::json!({
        "voice_enabled": settings.voice_enabled,
        "tts_enabled": settings.tts_enabled,
        "settings": settings,
        "stt_engine": "sidecar_pending_rust_whisper",
        "tts_engine": "windows_sapi",
        "cloning_allowed": false,
        "engine": "rust"
    }))
}

async fn voice_update_settings(
    State(state): State<AppState>,
    Json(req): Json<voice_api::VoiceSettingsUpdateRequest>,
) -> Response {
    match state.voice.update(&req) {
        Ok(updated) => (
            StatusCode::OK,
            Json(serde_json::json!({
                "status": "updated",
                "settings": updated,
            })),
        )
            .into_response(),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "detail": e })),
        )
            .into_response(),
    }
}

async fn voice_get_profiles() -> Json<serde_json::Value> {
    Json(voice_api::voice_profiles_json())
}

#[derive(Deserialize)]
struct VoiceSpeakRequest {
    text: String,
    #[serde(default)]
    force: bool,
}

async fn voice_speak(
    State(state): State<AppState>,
    Json(req): Json<VoiceSpeakRequest>,
) -> Response {
    let settings = state.voice.get_settings();
    if !settings.tts_enabled && !req.force {
        return (
            StatusCode::OK,
            Json(serde_json::json!({ "spoken": false, "reason": "tts_disabled" })),
        )
            .into_response();
    }
    match state.speech.speak(&req.text, settings.tts_rate) {
        Ok(()) => (
            StatusCode::OK,
            Json(serde_json::json!({ "spoken": true, "engine": "windows_sapi" })),
        )
            .into_response(),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "detail": e })),
        )
            .into_response(),
    }
}

async fn voice_stop_playback(State(state): State<AppState>) -> Json<serde_json::Value> {
    let stopped = state.speech.stop();
    Json(serde_json::json!({ "stopped": stopped, "engine": "rust" }))
}

async fn system_lifecycle() -> Json<serde_json::Value> {
    Json(serde_json::json!({
        "state": "running",
        "auto_startup_enabled": false,
        "background_services_count": 0,
        "active_models_count": 0,
        "loaded_model": serde_json::Value::Null,
        "process_id": std::process::id(),
        "engine": "rust"
    }))
}

async fn observe_screen_ocr() -> Response {
    let result = tokio::task::spawn_blocking(ocr_win::observe_primary_screen)
        .await
        .unwrap_or_else(|e| ocr_win::OcrObserveResponse {
            ok: false,
            engine: "windows_media_ocr".into(),
            text: String::new(),
            lines: vec![],
            boxes: vec![],
            error: Some(format!("OCR task join error: {e}")),
        });
    let status = if result.ok {
        StatusCode::OK
    } else {
        StatusCode::INTERNAL_SERVER_ERROR
    };
    (status, Json(result)).into_response()
}

async fn shutdown(State(state): State<AppState>) -> Json<serde_json::Value> {
    state.offline_llm.stop();
    state.shutdown_signal.notify_waiters();
    Json(serde_json::json!({ "status": "shutting_down", "engine": "rust" }))
}

#[derive(Deserialize)]
struct OfflineLlmStartRequest {
    #[serde(default)]
    model: Option<String>,
}

#[derive(Deserialize)]
struct OfflineLlmChatRequest {
    messages: Vec<llama_client::OfflineChatMessage>,
    #[serde(default)]
    model: Option<String>,
    #[serde(default = "default_offline_max_tokens")]
    max_tokens: u32,
}

fn default_offline_max_tokens() -> u32 {
    256
}

async fn offline_llm_status(State(state): State<AppState>) -> Json<llama_client::OfflineLlmStatus> {
    Json(state.offline_llm.status())
}

async fn offline_llm_start(
    State(state): State<AppState>,
    Json(req): Json<OfflineLlmStartRequest>,
) -> Response {
    match state.offline_llm.ensure_started(req.model.as_deref()).await {
        Ok((addr, model)) => (
            StatusCode::OK,
            Json(serde_json::json!({ "ok": true, "addr": addr, "model": model })),
        )
            .into_response(),
        Err(err) => (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(serde_json::json!({ "ok": false, "error": err })),
        )
            .into_response(),
    }
}

async fn offline_llm_stop(State(state): State<AppState>) -> Json<serde_json::Value> {
    let stopped = state.offline_llm.stop();
    Json(serde_json::json!({ "ok": true, "stopped": stopped }))
}

async fn offline_llm_chat(
    State(state): State<AppState>,
    Json(req): Json<OfflineLlmChatRequest>,
) -> Response {
    match state
        .offline_llm
        .chat(&req.messages, req.model.as_deref(), req.max_tokens)
        .await
    {
        Ok(resp) => (StatusCode::OK, Json(resp)).into_response(),
        Err(err) => (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(serde_json::json!({ "error": err })),
        )
            .into_response(),
    }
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
        .route("/api/system/lifecycle", get(system_lifecycle))
        .route("/api/resources/live", get(resources_live))
        .route("/api/resources/metrics", get(resources_live))
        .route(
            "/api/resources/limits",
            get(resources_get_limits).post(resources_update_limits),
        )
        .route("/api/voice/status", get(voice_get_status))
        .route("/api/voice/settings", post(voice_update_settings))
        .route("/api/voice/profiles", get(voice_get_profiles))
        .route("/api/voice/speak", post(voice_speak))
        .route("/api/voice/stop", post(voice_stop_playback))
        .route("/api/computer/status", get(computer_status))
        .route("/api/computer/enable", post(computer_enable))
        .route("/api/computer/emergency-stop", post(computer_emergency_stop))
        .route("/api/computer/reset-stop", post(computer_reset_stop))
        .route("/api/computer/act", post(computer_act))
        .route(
            "/api/actions/executions",
            get(action_exec_list).post(action_exec_create),
        )
        .route(
            "/api/actions/executions/{id}/transition",
            post(action_exec_transition),
        )
        .route("/api/actions/executions/{id}/retry", post(action_exec_retry))
        .route("/api/computer/windows", get(computer_list_windows))
        .route("/api/computer/window-action", post(computer_window_action))
        .route("/api/computer/desktop-info", get(computer_desktop_info))
        .route("/api/computer/scroll-horizontal", post(computer_scroll_horizontal))
        .route("/api/computer/sequence", post(computer_sequence))
        .route("/api/orchestrator/run", post(orchestrator_run))
        .route("/api/registry", get(registry_list).post(registry_upsert))
        .route("/api/registry/{id}", delete(registry_delete))
        .route("/api/workflows", get(workflows_list).post(workflows_save))
        .route("/api/workflows/{id}/instantiate", post(workflows_instantiate))
        .route("/api/workflows/{id}/outcome", post(workflows_outcome))
        .route("/api/learning/corrections", get(learning_list).post(learning_upsert))
        .route("/api/learning/corrections/{id}", delete(learning_delete))
        .route("/api/offline-llm/status", get(offline_llm_status))
        .route("/api/offline-llm/start", post(offline_llm_start))
        .route("/api/offline-llm/stop", post(offline_llm_stop))
        .route("/api/offline-llm/chat", post(offline_llm_chat))
        .route("/api/recovery", get(recovery_list))
        .route("/api/recovery/record", post(recovery_record))
        .route("/api/recovery/{id}/status", post(recovery_update_status))
        .route("/api/recovery/{id}/undo", post(recovery_undo))
        .route("/api/safety/evaluate", post(safety_evaluate))
        .route("/api/planner/validate", post(planner_validate))
        .route("/api/planner/replay/{id}", post(planner_replay))
        .route("/api/computer/wait-window", post(computer_wait_window))
        .route("/api/conversations/search", get(conversations_search))
        .route(
            "/api/conversations",
            get(conversations_list).post(conversations_create),
        )
        .route(
            "/api/conversations/",
            get(conversations_list).post(conversations_create),
        )
        .route(
            "/api/conversations/{id}",
            get(conversations_get)
                .patch(conversations_update)
                .delete(conversations_delete),
        )
        .route(
            "/api/conversations/{id}/messages",
            post(conversations_append_message),
        )
        .route(
            "/api/conversations/{id}/messages/{message_id}/edit",
            post(conversations_edit_message),
        )
        .route(
            "/api/conversations/{id}/messages/{message_id}/regenerate",
            post(conversations_regenerate_message),
        )
        .route(
            "/api/conversations/{id}/messages/{message_id}",
            delete(conversations_delete_message),
        )
        .route(
            "/api/conversations/{id}/branches/{branch_id}/select",
            post(conversations_select_branch),
        )
        .route("/api/rust/ai/status", get(rust_ai_status))
        .route("/api/rust/ai/models", get(rust_ai_models))
        .route("/api/rust/ai/hardware", get(rust_ai_hardware))
        .route("/api/rust/ai/chat", post(rust_ai_chat))
        .route("/api/rust/ai/enhance-prompt", post(rust_ai_enhance_prompt))
        .route("/api/rust/ollama/health", get(rust_ollama_health))
        .route("/api/rust/ollama/models", get(rust_ollama_models))
        .route("/api/rust/ollama/chat", post(rust_ollama_chat))
        .route("/api/rust/ollama/chat/stream", post(rust_ollama_chat_stream))
        .route("/api/rust/browser/status", get(rust_browser_status))
        .route("/api/rust/browser/tabs", get(rust_browser_tabs))
        .route("/api/rust/browser/open", post(rust_browser_open))
        .route("/api/rust/browser/close", post(rust_browser_close))
        .route("/api/projects/list", get(projects_list))
        .route("/api/projects/create", post(projects_create))
        .route("/api/projects/{project_id}", get(projects_get))
        .route("/api/projects/{project_id}/approve", post(projects_approve))
        .route("/api/observe/screen", post(observe_screen_ocr))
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
    async fn end_to_end_rust_routes_require_token_and_work() {
        let app = build_router(test_state());

        // 1. Unauthenticated access to /api/conversations must be rejected with 401.
        let unauth = Request::builder()
            .uri("/api/conversations")
            .header(header::HOST, "127.0.0.1:8765")
            .body(Body::empty())
            .unwrap();
        let res = app.clone().oneshot(unauth).await.unwrap();
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);

        // 2. Authenticated create conversation -> 200 OK.
        let create_conv = Request::builder()
            .method(Method::POST)
            .uri("/api/conversations")
            .header(header::HOST, "127.0.0.1:8765")
            .header(header::CONTENT_TYPE, "application/json")
            .header("x-nexus-token", "test-session-token-123")
            .body(Body::from(r#"{"title":"Parity Check"}"#))
            .unwrap();
        let res = app.clone().oneshot(create_conv).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK);

        // 3. Authenticated projects list -> 200 OK.
        let proj = Request::builder()
            .uri("/api/projects/list")
            .header(header::HOST, "127.0.0.1:8765")
            .header("x-nexus-token", "test-session-token-123")
            .body(Body::empty())
            .unwrap();
        let res = app.clone().oneshot(proj).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK);

        // 4. Authenticated resources limits -> 200 OK.
        let lim = Request::builder()
            .uri("/api/resources/limits")
            .header(header::HOST, "127.0.0.1:8765")
            .header("x-nexus-token", "test-session-token-123")
            .body(Body::empty())
            .unwrap();
        let res = app.clone().oneshot(lim).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK);

        // 5. Authenticated voice status -> 200 OK.
        let voice = Request::builder()
            .uri("/api/voice/status")
            .header(header::HOST, "127.0.0.1:8765")
            .header("x-nexus-token", "test-session-token-123")
            .body(Body::empty())
            .unwrap();
        let res = app.clone().oneshot(voice).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK);

        // 6. Authenticated Rust AI hardware snapshot -> 200 OK.
        let hw = Request::builder()
            .uri("/api/rust/ai/hardware")
            .header(header::HOST, "127.0.0.1:8765")
            .header("x-nexus-token", "test-session-token-123")
            .body(Body::empty())
            .unwrap();
        let res = app.clone().oneshot(hw).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK);

        // 7. Authenticated safety gateway blocks untrusted OCR source.
        let sg = Request::builder()
            .method(Method::POST)
            .uri("/api/safety/evaluate")
            .header(header::HOST, "127.0.0.1:8765")
            .header(header::CONTENT_TYPE, "application/json")
            .header("x-nexus-token", "test-session-token-123")
            .body(Body::from(
                r#"{"intended_operation":"delete_file","target_label":"Delete","target_object":"file.txt","user_task":"clean up","input_source":"ocr_screen"}"#,
            ))
            .unwrap();
        let res = app.oneshot(sg).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let bytes = http_body_util::BodyExt::collect(res.into_body())
            .await
            .unwrap()
            .to_bytes();
        let json: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(json["decision"], "block");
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
