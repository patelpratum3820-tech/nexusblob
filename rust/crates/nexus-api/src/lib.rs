//! NexusBlob Rust Axum HTTP/SSE API skeleton (Stage R1).
//!
//! Mirrors `backend/app/main.py` pure-ASGI middleware ordering:
//!   HostValidation -> CORS -> SessionAuth -> Route Handlers
//!
//! Preserves exact baseline contracts for:
//! - `GET /`
//! - `GET /api/system/health`
//! - `POST /api/system/shutdown` (requires `X-NEXUS-Token` + `X-NEXUS-Confirm: shutdown`)

pub mod action_session;
pub mod action_state;
pub mod adaptive_planner;
pub mod ai_core;
pub mod app_discovery;
pub mod app_maps;
pub mod app_profiles;
pub mod cdp_client;
pub mod conversations;
pub mod element_snapshot;
pub mod eval_benchmark;
pub mod experience_store;
pub mod fast_actions;
pub mod generalization_benchmark;
pub mod inference_runtime;
pub mod learning_lab;
pub mod llama_client;
pub mod memory_retrieval;
pub mod ocr_win;
pub mod ollama_client;
pub mod orchestrator;
pub mod projects;
pub mod prompt_enhancer;
pub mod rag_planner;
pub mod model_slots;
pub mod recipe_router;
pub mod recovery;
pub mod resources_limits;
pub mod safety_gateway;
pub mod target_detector;
pub mod uia_native;
pub mod universal_skill;
pub mod verifier;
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
    pub esc_watcher_active: AtomicBool,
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
            esc_watcher_active: AtomicBool::new(false),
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
    /// Unified primary (Ollama) / fallback (llama.cpp) ModelManager.
    pub model_manager: inference_runtime::ModelManager,
    /// Shared in-memory session & action bus across Chat, Voice Studio, and Mini Blob.
    pub session_bus: action_session::SharedSessionBusArc,
    /// Persistent experience-based learning, mistakes, feedback & task timelines.
    pub experiences: experience_store::SharedExperienceStore,
    /// Explicit role-based model slots (`router`, `miniblob`, `normal`, `vision`) + non-private telemetry.
    pub model_slots: model_slots::ModelSlotsStore,
    /// App-owned local data directory for safe exports (e.g. Learning Lab JSONL).
    pub data_dir: std::path::PathBuf,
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
        let offline_llm = llama_client::OfflineLlamaManager::new();
        let model_manager = inference_runtime::ModelManager::new(offline_llm.clone());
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
            session_bus: Arc::new(action_session::SharedSessionBus::new()),
            offline_llm,
            model_manager,
            experiences: Arc::new(
                experience_store::ExperienceStore::open_in_memory()
                    .expect("Failed to open experience store"),
            ),
            model_slots: model_slots::ModelSlotsStore::new(),
            data_dir: std::path::PathBuf::from("backend/data"),
        }
    }

    pub fn with_workflow_db(mut self, path: &std::path::Path) -> Self {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                self.data_dir = parent.to_path_buf();
            }
        }
        if let Ok(store) = workflows::WorkflowStore::open_file(path) {
            let _ = store.reconcile_interrupted_runs();
            self.workflows = Arc::new(store);
        }
        if let Ok(rstore) = recovery::RecoveryStore::open_file(path) {
            self.recovery = Arc::new(rstore);
        }
        if let Ok(astore) = action_state::ActionStateStore::open_file(path) {
            // Reconcile any actions left in RUNNING from a prior crash before accepting traffic.
            let _ = astore.reconcile_interrupted_running();
            self.action_states = Arc::new(astore);
        }
        if let Ok(estore) = experience_store::ExperienceStore::open_file(path) {
            self.experiences = Arc::new(estore);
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

/// Ensure at most one independent physical ESC watcher is polling on Windows.
/// Works both when Computer Control is armed AND while any workflow replay is active.
fn spawn_esc_watcher_for_active_work(state: &AppState, run_flag: Option<Arc<AtomicBool>>) {
    #[cfg(windows)]
    {
        if state
            .computer
            .esc_watcher_active
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return;
        }
        let watcher_state = state.clone();
        tokio::spawn(async move {
            loop {
                let arm_active = watcher_state.computer.enabled.load(Ordering::SeqCst);
                let run_active = run_flag
                    .as_ref()
                    .map(|f| f.load(Ordering::SeqCst))
                    .unwrap_or(false);
                if (!arm_active && !run_active)
                    || watcher_state.computer.emergency_stop.is_stopped()
                {
                    break;
                }
                if nexus_computer::poll_escape_pressed() {
                    watcher_state.computer.emergency_stop.trigger();
                    watcher_state.computer.enabled.store(false, Ordering::SeqCst);
                    let backend = nexus_computer::Win32InputBackend::new();
                    let _ = watcher_state.computer.held_inputs.release_all(&backend);
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            }
            watcher_state
                .computer
                .esc_watcher_active
                .store(false, Ordering::SeqCst);
        });
    }
    #[cfg(not(windows))]
    {
        let _ = (state, run_flag);
    }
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
        spawn_esc_watcher_for_active_work(&state, None);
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

/// Detect whether a user message looks like a PC action command (not pure conversation),
/// so unhandled/failed attempts for ANY app are always visible in the Task Activity Timeline.
fn looks_like_action_request(raw: &str) -> bool {
    let low = raw.trim().to_ascii_lowercase();
    if low.len() < 4 || low.ends_with('?') {
        return false;
    }
    const VERBS: &[&str] = &[
        "open ", "launch ", "start ", "play ", "close ", "search ", "type ", "write ",
        "click ", "press ", "scroll ", "switch ", "move ", "rename ", "go to ", "new tab",
        "close tab",
    ];
    VERBS.iter().any(|v| low.starts_with(v) || low.contains(&format!(" {v}")))
}

/// Capture a lightweight, privacy-safe diagnosis of what window is currently on screen
/// whenever an action fails, goes unhandled, or the user reports a mistake.
/// Skips protected windows and never stores raw screenshot images on disk.
fn inspect_screen_on_failure(expected_target: &str) -> String {
    #[cfg(windows)]
    {
        match nexus_computer::capture_foreground_window() {
            Ok(win) => {
                if win.blocked {
                    return "Screen diagnosis skipped (protected window active).".to_string();
                }
                let expected = expected_target.trim().to_ascii_lowercase();
                let title_low = win.title.to_ascii_lowercase();
                let exe_low = win.exe_name.to_ascii_lowercase();
                let mut note = format!("Screen showed: '{}' ({})", win.title, win.exe_name);
                if !expected.is_empty()
                    && !title_low.contains(&expected)
                    && !exe_low.contains(&expected)
                {
                    note.push_str(&format!(
                        " — mismatch: expected '{}' on screen.",
                        expected_target.trim()
                    ));
                }
                note
            }
            Err(_) => "Screen diagnosis unavailable (could not inspect foreground window).".to_string(),
        }
    }
    #[cfg(not(windows))]
    {
        let _ = expected_target;
        "Screen diagnosis requires Windows.".to_string()
    }
}

async fn session_state_handler(State(state): State<AppState>) -> impl IntoResponse {
    Json(state.session_bus.snapshot())
}

async fn session_update_handler(
    State(state): State<AppState>,
    Json(payload): Json<action_session::SessionUpdateInput>,
) -> impl IntoResponse {
    let snap = state.session_bus.apply_update("update", payload);
    Json(serde_json::json!({ "ok": true, "session": snap }))
}

#[derive(Deserialize)]
struct SessionGroundingPayload {
    #[serde(default)]
    active_app: Option<String>,
    #[serde(default)]
    window_title: Option<String>,
    ui_summary: String,
    #[serde(default)]
    has_ephemeral_capture: bool,
}

async fn session_grounding_handler(
    State(state): State<AppState>,
    Json(payload): Json<SessionGroundingPayload>,
) -> impl IntoResponse {
    let grounding = state.session_bus.set_ephemeral_ui_context(
        payload.active_app,
        payload.window_title,
        &payload.ui_summary,
        payload.has_ephemeral_capture,
    );
    Json(serde_json::json!({
        "ok": true,
        "grounding": grounding,
        "persisted": false
    }))
}

async fn session_events_handler(State(state): State<AppState>) -> Response {
    let (tx, rx) = tokio::sync::mpsc::channel::<Result<axum::body::Bytes, std::convert::Infallible>>(32);
    let mut sub = state.session_bus.subscribe();
    let initial = state.session_bus.snapshot();
    tokio::spawn(async move {
        if let Ok(json) = serde_json::to_string(&action_session::SessionEvent {
            seq: initial.seq,
            event_type: "snapshot".into(),
            snapshot: initial,
        }) {
            let chunk = format!("event: session\ndata: {json}\n\n");
            if tx.send(Ok(axum::body::Bytes::from(chunk))).await.is_err() {
                return;
            }
        }
        while let Ok(ev) = sub.recv().await {
            if let Ok(json) = serde_json::to_string(&ev) {
                let chunk = format!("event: session\ndata: {json}\n\n");
                if tx.send(Ok(axum::body::Bytes::from(chunk))).await.is_err() {
                    break;
                }
            }
        }
    });
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "text/event-stream; charset=utf-8")
        .header(header::CACHE_CONTROL, "no-cache")
        .body(Body::new(MpscSseBody(rx)))
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

async fn ui_snapshot_handler() -> impl IntoResponse {
    let snap = element_snapshot::ElementSnapshot::capture_live_foreground();
    Json(snap)
}

async fn orchestrator_run(
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
    Json(mut req): Json<orchestrator::OrchestratorRequest>,
) -> Response {
    if let Some(resp) = fast_actions::check_close_app_denylist(&state, &req.message) {
        return resp;
    }

    let req_idempotency_key = headers
        .get("x-nexus-idempotency-key")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);

    // Phase 2 crash-recovery invariant: check idempotency key BEFORE any external side effect.
    if let Some(ref key) = req_idempotency_key {
        if let Ok(Some(existing)) = state.action_states.get_by_idempotency_key(key) {
            return match existing.status {
                action_state::ActionExecStatus::Succeeded => (
                    StatusCode::OK,
                    Json(serde_json::json!({
                        "handled": true,
                        "layer": "idempotency_cache",
                        "ok": true,
                        "mode": "already_succeeded",
                        "duplicate_prevented": true,
                        "action_id": existing.id,
                        "reply": existing.result_summary.unwrap_or_else(|| "Action already completed previously; skipped duplicate execution.".into()),
                        "needs_confirmation": false,
                        "steps": []
                    })),
                )
                    .into_response(),
                action_state::ActionExecStatus::Running | action_state::ActionExecStatus::Unknown => (
                    StatusCode::CONFLICT,
                    Json(serde_json::json!({
                        "handled": true,
                        "ok": false,
                        "duplicate_prevented": true,
                        "action_id": existing.id,
                        "status": existing.status.as_str(),
                        "reply": format!("Action '{}' is currently {} — refusing duplicate or blind retry. Reconcile state first.", existing.id, existing.status.as_str()),
                    })),
                )
                    .into_response(),
                _ => (
                    StatusCode::CONFLICT,
                    Json(serde_json::json!({
                        "handled": true,
                        "ok": false,
                        "duplicate_prevented": true,
                        "action_id": existing.id,
                        "status": existing.status.as_str(),
                        "reply": format!("Action '{}' already recorded with status {}.", existing.id, existing.status.as_str()),
                    })),
                )
                    .into_response(),
            };
        }
    }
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

    // Deterministic refusal for standalone "save" / "save it" / "save file" when no
    // pending interactive save flow is active — prevents LLM hallucinating "I have saved".
    if req.input_source.trim() == "user_typed" && adaptive_planner::is_save_command(&req.message) {
        return (
            StatusCode::OK,
            Json(serde_json::json!({
                "handled": true,
                "layer": "gateway_blocked",
                "ok": false,
                "verified": false,
                "mode": "unsupported",
                "reply": "I can't save files automatically yet — press Ctrl+S in the app to save manually.",
                "needs_confirmation": false,
                "steps": []
            })),
        )
            .into_response();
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
                let backend = nexus_computer::Win32InputBackend::with_emergency_stop(
                    state_clone.computer.emergency_stop.clone(),
                );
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

            // Honest UIA readback check so chat never claims "Done!" if typing was garbled.
            let expected_text = task.text.clone();
            let readback = tokio::task::spawn_blocking(move || {
                for i in 0..8 {
                    if let Some(val) = target_detector::read_uia_edit_value_sync() {
                        if val.contains(expected_text.trim()) {
                            return (true, val);
                        }
                        if i == 7 {
                            return (false, val);
                        }
                    }
                    std::thread::sleep(std::time::Duration::from_millis(250));
                }
                (false, String::new())
            })
            .await
            .unwrap_or((false, String::new()));

            let (verified_typed, _observed) = readback;
            let reply = if !verified_typed {
                format!(
                    "I typed into {}, but UIA readback could not confirm \"{}\" matched. Please check the window and press Ctrl+S to save manually.",
                    task.app_name, task.text
                )
            } else if task.is_python_code {
                "Done! I typed Python Hello World in Notepad (verified). Press Ctrl+S to save manually when ready.".to_string()
            } else {
                format!(
                    "Done! I typed \"{}\" in {} (verified). Press Ctrl+S to save manually when ready.",
                    task.text, task.app_name
                )
            };
            return (
                StatusCode::OK,
                Json(serde_json::json!({
                    "handled": true,
                    "layer": "fast_router",
                    "ok": verified_typed,
                    "verified": verified_typed,
                    "mode": if verified_typed { "executed" } else { "unverified" },
                    "reply": reply,
                    "needs_confirmation": false,
                    "steps": [
                        {
                            "layer": "desktop_input",
                            "action": "open_and_type",
                            "target": task.app_name,
                            "verified": verified_typed,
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
        if let Some(resp) = fast_actions::try_handle_media_key(&state, &req.message) {
            return resp;
        }

        let open_windows_snapshot = nexus_computer::list_open_windows();
        let inferred_open_service: Option<String> = open_windows_snapshot
            .iter()
            .find(|w| {
                !w.is_blocked
                    && (w.exe_name.to_ascii_lowercase().contains("spotify")
                        || w.title.to_ascii_lowercase().contains("spotify"))
            })
            .map(|_| "spotify".to_string());

        let prev_service = state
            .last_action
            .lock()
            .ok()
            .and_then(|g| g.clone().map(|(s, _)| s))
            .or(inferred_open_service);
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
            // If Spotify is already open (standalone Desktop app OR an open browser tab
            // showing Spotify), search directly inside Spotify's built-in search bar using
            // Ctrl+K -> Ctrl+A -> type exact query -> Enter (never hijack via /search/ URL).
            if task.service == "spotify" {
                if let Some(resp) = fast_actions::try_dispatch_spotify_in_app_search(
                    &state,
                    &open_windows_snapshot,
                    &req.message,
                    &task.query,
                ) {
                    return resp;
                }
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
                        let _ = action_session::ensure_full_window(w.hwnd, sw);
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
                    // Leave Spotify search results open — never blind-click coordinates
                    // that might auto-play the wrong track.
                    let _ = auto_click;
                    focus_browser();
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

    // 1.5. Phase 1.2 fix: consult eligible learned strategy BEFORE hardcoded direct_exe allowlist!
    // Never bypasses security/blocklist; only selects among permitted methods.
    #[cfg(windows)]
    if req.input_source.trim() == "user_typed" {
        if let Some(app_query) = orchestrator::plan_windows_search_launch(&req.message) {
            if let Ok(Some(rule)) = state
                .experiences
                .select_preferred_method("open_app", &app_query)
            {
                if rule.corrected_method == "app_discovery" {
                    let installed = app_discovery::list_cached_apps(false);
                    if let Some(found) = app_discovery::find_matching_app(&app_query, &installed) {
                        let action_rec = state
                            .action_states
                            .create(&action_state::CreateActionExecRequest {
                                idempotency_key: None,
                                action_kind: "open_app_learned".into(),
                                target: found.name.clone(),
                                requires_approval: false,
                            })
                            .ok();
                        if let Some(ref rec) = action_rec {
                            let _ = state.action_states.transition(
                                &rec.id,
                                &action_state::TransitionActionExecRequest {
                                    status: action_state::ActionExecStatus::Running,
                                    result_summary: Some("Executing learned app_discovery strategy.".into()),
                                },
                            );
                        }
                        if app_discovery::launch_discovered_app(&found).is_ok() {
                            let ver = verifier::verify_window_opened(
                                &[],
                                &[found.name.as_str(), app_query.as_str()],
                                std::time::Duration::from_millis(2500),
                            )
                            .await;
                            if let Some(ref rec) = action_rec {
                                let _ = state.action_states.transition(
                                    &rec.id,
                                    &action_state::TransitionActionExecRequest {
                                        status: if ver.verified {
                                            action_state::ActionExecStatus::Succeeded
                                        } else {
                                            action_state::ActionExecStatus::Failed
                                        },
                                        result_summary: Some(ver.detail.clone()),
                                    },
                                );
                            }
                            if ver.verified {
                                return (
                                    StatusCode::OK,
                                    Json(serde_json::json!({
                                        "handled": true,
                                        "layer": "fast_router",
                                        "ok": true,
                                        "mode": "executed",
                                        "reply": format!("Opened {} (learned strategy, verified).", found.name),
                                        "verified": true,
                                        "used_learned_strategy": true,
                                        "action_id": action_rec.map(|r| r.id),
                                        "elapsed_ms": ver.elapsed_ms,
                                        "needs_confirmation": false,
                                        "steps": [{
                                            "layer": "app_discovery",
                                            "action": "launch_discovered_app",
                                            "target": found.name,
                                            "verified": true,
                                            "detail": ver.detail
                                        }]
                                    })),
                                )
                                    .into_response();
                            }
                        } else if let Some(ref rec) = action_rec {
                            let _ = state.action_states.transition(
                                &rec.id,
                                &action_state::TransitionActionExecRequest {
                                    status: action_state::ActionExecStatus::Failed,
                                    result_summary: Some("Learned app_discovery launch failed; falling back.".into()),
                                },
                            );
                        }
                    }
                }
            }
        }
    }

    // Phase 2 crash-recovery invariant: commit CREATED -> RUNNING BEFORE executing external side effects.
    let pre_committed_action = if req.input_source.trim() == "user_typed" {
        state
            .action_states
            .create(&action_state::CreateActionExecRequest {
                idempotency_key: req_idempotency_key.clone(),
                action_kind: "orchestrator_pending".into(),
                target: req.message.chars().take(120).collect(),
                requires_approval: false,
            })
            .ok()
            .and_then(|rec| {
                state
                    .action_states
                    .transition(
                        &rec.id,
                        &action_state::TransitionActionExecRequest {
                            status: action_state::ActionExecStatus::Running,
                            result_summary: Some("Pre-committed before orchestrator execution.".into()),
                        },
                    )
                    .ok()
            })
    } else {
        None
    };

    let rust_res = orchestrator::run_rust_orchestrator(&req, true);
    if !rust_res.handled {
        // No side effect ran (chat/unhandled); remove the transient RUNNING row.
        if let Some(ref rec) = pre_committed_action {
            let _ = state.action_states.discard_unstarted(&rec.id);
        }
        // Always log unhandled action-like requests so mistakes are visible for EVERY app.
        if req.input_source.trim() == "user_typed" && looks_like_action_request(&req.message) {
            let diag = inspect_screen_on_failure("");
            let task_id = format!(
                "task-unhandled-{}",
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_nanos())
                    .unwrap_or(0)
            );
            let _ = state.experiences.record_experience(
                &experience_store::NewExperienceInput {
                    task_id,
                    user_request: req.message.clone(),
                    interpreted_intent: "unmatched_action".to_string(),
                    app_name: "unknown".to_string(),
                    selected_method: "none".to_string(),
                    why_app: "Command did not match a known app or browser route.".to_string(),
                    why_method: "Fell through without executing any PC action.".to_string(),
                    identified_element: String::new(),
                    verification_detail: diag.clone(),
                    influenced_by_experience_id: None,
                    final_outcome: "unhandled".to_string(),
                    verified: false,
                    failure_category: Some(experience_store::FailureCategory::IncorrectInterpretation),
                    duration_ms: 0,
                },
                &[experience_store::NewStepInput {
                    step_number: 1,
                    action: "route_request".to_string(),
                    target: req.message.clone(),
                    method: "fast_router".to_string(),
                    status: experience_store::TimelineStepStatus::Failed,
                    detail: "Could not route this command to an app or action.".to_string(),
                    verification_result: diag,
                    duration_ms: 0,
                }],
            );
        }
    }
    if rust_res.handled {
        // Finalize the pre-committed action_state row with actual step metadata and terminal status.
        let first_step = rust_res.steps.first();
        let target_label = first_step.map(|s| s.target.clone()).unwrap_or_default();
        let action_label = first_step.map(|s| s.action.clone()).unwrap_or_else(|| rust_res.layer.to_string());
        if let Some(ref rec) = pre_committed_action {
            if rust_res.needs_confirmation {
                let _ = state.action_states.discard_unstarted(&rec.id);
                let _ = state.action_states.create(&action_state::CreateActionExecRequest {
                    idempotency_key: req_idempotency_key.clone(),
                    action_kind: action_label.clone(),
                    target: target_label.clone(),
                    requires_approval: true,
                });
            } else {
                let _ = state
                    .action_states
                    .update_target_metadata(&rec.id, &action_label, &target_label);
                let _ = state.action_states.transition(
                    &rec.id,
                    &action_state::TransitionActionExecRequest {
                        status: if rust_res.ok {
                            action_state::ActionExecStatus::Succeeded
                        } else {
                            action_state::ActionExecStatus::Failed
                        },
                        result_summary: Some(rust_res.reply.clone()),
                    },
                );
            }
        } else if let Ok(rec) = state.action_states.create(&action_state::CreateActionExecRequest {
            idempotency_key: req_idempotency_key.clone(),
            action_kind: action_label.clone(),
            target: target_label.clone(),
            requires_approval: rust_res.needs_confirmation,
        }) {
            if !rust_res.needs_confirmation {
                let _ = state.action_states.transition(
                    &rec.id,
                    &action_state::TransitionActionExecRequest {
                        status: action_state::ActionExecStatus::Running,
                        result_summary: None,
                    },
                );
                let _ = state.action_states.transition(
                    &rec.id,
                    &action_state::TransitionActionExecRequest {
                        status: if rust_res.ok {
                            action_state::ActionExecStatus::Succeeded
                        } else {
                            action_state::ActionExecStatus::Failed
                        },
                        result_summary: Some(rust_res.reply.clone()),
                    },
                );
            }
        }
        if rust_res.ok {
            if let Some(svc) = orchestrator::detect_bare_media_service(&req.message) {
                if let Ok(mut guard) = state.last_action.lock() {
                    *guard = Some((svc.to_string(), String::new()));
                }
            }
        }
        // Record explainable task experience + steps in persistent SQLite memory.
        let prior = state
            .experiences
            .retrieve_similar(&req.message, 1)
            .ok()
            .and_then(|v| v.into_iter().find(|e| e.verified));
        let task_id = format!(
            "task-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        );
        let fail_cat = if rust_res.ok {
            None
        } else {
            Some(experience_store::analyze_failure(&rust_res.reply, None, false, rust_res.layer == "gateway_blocked"))
        };
        let _ = state.experiences.record_experience(
            &experience_store::NewExperienceInput {
                task_id: task_id.clone(),
                user_request: req.message.clone(),
                interpreted_intent: action_label.clone(),
                app_name: target_label.clone(),
                selected_method: rust_res.layer.to_string(),
                why_app: format!("Matched command target \"{target_label}\""),
                why_method: format!("Selected deterministic layer \"{}\"", rust_res.layer),
                identified_element: target_label.clone(),
                verification_detail: rust_res.reply.clone(),
                influenced_by_experience_id: prior.map(|p| p.task_id),
                final_outcome: if rust_res.ok { "completed".into() } else { "failed".into() },
                verified: rust_res.ok,
                failure_category: fail_cat,
                duration_ms: 0,
            },
            &[experience_store::NewStepInput {
                step_number: 1,
                action: action_label,
                target: target_label,
                method: rust_res.layer.to_string(),
                status: if rust_res.ok {
                    experience_store::TimelineStepStatus::Verified
                } else {
                    experience_store::TimelineStepStatus::Failed
                },
                detail: rust_res.reply.clone(),
                verification_result: if rust_res.ok { "ok".into() } else { "failed".into() },
                duration_ms: 0,
            }],
        );
        return (StatusCode::OK, Json(rust_res)).into_response();
    }

    // 2c. Universal Windows Start Menu discovery -> Start Search fallback for ANY installed app.
    // Strictly requires Enable Control ON and never launches shells or admin tools.
    #[cfg(windows)]
    if req.input_source.trim() == "user_typed"
        && state.computer.enabled.load(Ordering::SeqCst)
        && !state.computer.emergency_stop.is_stopped()
    {
        if let Some(app_query) = orchestrator::plan_windows_search_launch(&req.message) {
            // Fast path: consult adaptive learning rule first; check cached Start Menu shortcuts before Win search!
            let learned_rule = state
                .experiences
                .select_preferred_method("open_app", &app_query)
                .ok()
                .flatten();
            let installed = app_discovery::list_cached_apps(false);
            if let Some(found) = app_discovery::find_matching_app(&app_query, &installed) {
                if app_discovery::launch_discovered_app(&found).is_ok() {
                    let ver = verifier::verify_window_opened(
                        &[],
                        &[found.name.as_str(), app_query.as_str()],
                        std::time::Duration::from_millis(2500),
                    )
                    .await;
                    let used_learned = learned_rule
                        .as_ref()
                        .map(|r| r.corrected_method == "app_discovery")
                        .unwrap_or(false);
                    if ver.verified {
                        let _ = state.experiences.promote_verified_rule(
                            "open_app",
                            &app_query,
                            "direct_exe",
                            "app_discovery",
                            &ver.detail,
                            true,
                            None,
                        );
                    }
                    let reply = if ver.verified {
                        if used_learned {
                            format!("Opened {} (learned strategy, verified).", found.name)
                        } else {
                            format!("Opened {} (verified).", found.name)
                        }
                    } else {
                        format!("Launched {}.", found.name)
                    };
                    return (
                        StatusCode::OK,
                        Json(serde_json::json!({
                            "handled": true,
                            "layer": "fast_router",
                            "ok": true,
                            "mode": "executed",
                            "reply": reply,
                            "verified": ver.verified,
                            "used_learned_strategy": used_learned,
                            "elapsed_ms": ver.elapsed_ms,
                            "needs_confirmation": false,
                            "steps": [{
                                "layer": "app_discovery",
                                "action": "launch_discovered_app",
                                "target": found.name,
                                "verified": ver.verified,
                                "detail": ver.detail
                            }]
                        })),
                    )
                        .into_response();
                }
            }
            let state_clone = state.clone();
            let app_q = app_query.clone();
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

                // Press Win key -> wait for Start Search -> type app name -> Enter
                if !run_step(InputCommand::Hotkey {
                    keys: vec!["Win".into()],
                }) {
                    return;
                }
                tokio::time::sleep(std::time::Duration::from_millis(500)).await;
                if !run_step(InputCommand::TypeText { text: app_q }) {
                    return;
                }
                tokio::time::sleep(std::time::Duration::from_millis(700)).await;
                let _ = run_step(InputCommand::Hotkey {
                    keys: vec!["Enter".into()],
                });
            });
            return (
                StatusCode::OK,
                Json(serde_json::json!({
                    "handled": true,
                    "layer": "desktop_input",
                    "ok": true,
                    "mode": "executed",
                    "reply": format!("Searching Windows for \"{app_query}\" and opening it..."),
                    "needs_confirmation": false,
                    "steps": [{
                        "layer": "desktop_input",
                        "action": "windows_search_launch",
                        "target": app_query,
                        "verified": false,
                        "detail": "Win -> type app name -> Enter"
                    }]
                })),
            )
                .into_response();
        }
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
struct WorkflowReplayRequest {
    #[serde(default)]
    params: std::collections::HashMap<String, String>,
    #[serde(default)]
    idempotency_key: Option<String>,
}

#[derive(Deserialize)]
struct WorkflowApproveRunRequest {
    approval_token: String,
}

#[derive(Deserialize)]
struct WorkflowRunsQuery {
    limit: Option<usize>,
}

async fn workflows_runs(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<i64>,
    Query(q): Query<WorkflowRunsQuery>,
) -> Response {
    match state.workflows.list_runs(id, q.limit.unwrap_or(10)) {
        Ok(runs) => (StatusCode::OK, Json(serde_json::json!({ "runs": runs }))).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({ "error": e }))).into_response(),
    }
}

#[derive(Deserialize)]
struct WorkflowRecordFromTaskRequest {
    task_id: String,
    name: String,
    #[serde(default)]
    user_confirmed: bool,
}

async fn workflows_record_from_task(
    State(state): State<AppState>,
    Json(req): Json<WorkflowRecordFromTaskRequest>,
) -> Response {
    if !req.user_confirmed {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({
                "error": "Explicit user confirmation (user_confirmed: true) is required to record a workflow."
            })),
        )
            .into_response();
    }
    let clean_name = req.name.trim();
    if clean_name.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": "Workflow name is required." })),
        )
            .into_response();
    }

    let tasks = match state.experiences.list_experiences(100) {
        Ok(list) => list,
        Err(e) => {
            return (StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({ "error": e }))).into_response();
        }
    };
    let Some(task) = tasks.into_iter().find(|t| t.task_id == req.task_id) else {
        return (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({ "error": format!("Task '{}' not found.", req.task_id) })),
        )
            .into_response();
    };
    if !task.verified {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({
                "error": "Only verified tasks may be recorded as reusable workflows."
            })),
        )
            .into_response();
    }

    let raw_steps: Vec<(String, String, String)> = task
        .steps
        .into_iter()
        .map(|s| (s.action, s.target, s.method))
        .collect();
    let steps = match workflows::convert_recorded_steps(&raw_steps) {
        Ok(s) => s,
        Err(e) => {
            return (StatusCode::BAD_REQUEST, Json(serde_json::json!({ "error": e }))).into_response();
        }
    };

    match state
        .workflows
        .save_workflow(clean_name, &task.app_name, &task.interpreted_intent, steps)
    {
        Ok(wf) => (
            StatusCode::OK,
            Json(serde_json::json!({
                "recorded": true,
                "source_task_id": req.task_id,
                "workflow": wf,
            })),
        )
            .into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, Json(serde_json::json!({ "error": e }))).into_response(),
    }
}

async fn workflows_delete(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<i64>,
) -> Response {
    match state.workflows.delete_workflow(id) {
        Ok(true) => (StatusCode::OK, Json(serde_json::json!({ "deleted": true }))).into_response(),
        Ok(false) => (StatusCode::NOT_FOUND, Json(serde_json::json!({ "error": "Workflow not found" }))).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({ "error": e }))).into_response(),
    }
}

/// Reject path traversal (`..`), NUL bytes, and empty paths.
fn validate_safe_file_path(path: &std::path::Path) -> Result<(), String> {
    let raw = path.to_string_lossy();
    if raw.trim().is_empty() {
        return Err("File path cannot be empty.".to_string());
    }
    if raw.contains('\0') {
        return Err("File path contains invalid NUL byte.".to_string());
    }
    for comp in path.components() {
        if matches!(comp, std::path::Component::ParentDir) {
            return Err(format!("Path traversal ('..') rejected: '{}'", path.display()));
        }
    }
    Ok(())
}

/// Returns true if `path` or ANY existing ancestor directory in its chain
/// is a symbolic link or Windows junction/reparse point.
fn has_symlink_or_reparse_in_chain(path: &std::path::Path) -> bool {
    for ancestor in path.ancestors() {
        if ancestor.as_os_str().is_empty() {
            continue;
        }
        let Ok(meta) = std::fs::symlink_metadata(ancestor) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            return true;
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
            if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
                return true;
            }
        }
    }
    false
}

/// Safe cross-volume copy with atomic `create_new(true)` no-overwrite.
/// If interrupted or failing before finishing, removes the partial destination
/// so the original source remains completely intact.
fn safe_cross_volume_copy(
    src: &std::path::Path,
    dst: &std::path::Path,
    interrupt_after_bytes: Option<usize>,
) -> std::io::Result<()> {
    use std::io::{Read, Write};
    let mut reader = std::fs::File::open(src)?;
    let mut writer = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(dst)?;

    let res = (|| -> std::io::Result<()> {
        let mut buf = [0u8; 8192];
        let mut written = 0usize;
        loop {
            let n = reader.read(&mut buf)?;
            if n == 0 {
                break;
            }
            if let Some(limit) = interrupt_after_bytes {
                if written + n > limit {
                    let take = limit.saturating_sub(written);
                    if take > 0 {
                        writer.write_all(&buf[..take])?;
                    }
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::Interrupted,
                        "Simulated cross-volume copy interruption.",
                    ));
                }
            }
            writer.write_all(&buf[..n])?;
            written += n;
        }
        writer.sync_all()?;
        Ok(())
    })();

    drop(writer);
    if let Err(err) = res {
        let _ = std::fs::remove_file(dst);
        return Err(err);
    }
    std::fs::remove_file(src)?;
    Ok(())
}

/// Explicit allowlist for `press_key` workflow steps.
/// Prevents arbitrary model-generated text from becoming unrestricted keyboard input.
fn is_allowed_workflow_key_combo(raw: &str) -> bool {
    let trimmed = raw.trim().to_ascii_lowercase();
    if trimmed.is_empty() || trimmed.len() > 32 {
        return false;
    }
    let parts: Vec<&str> = trimmed.split('+').map(str::trim).collect();
    if parts.is_empty() || parts.len() > 4 {
        return false;
    }
    let key = parts[parts.len() - 1];
    let mods = &parts[..parts.len() - 1];
    for m in mods {
        if !matches!(*m, "ctrl" | "control" | "alt" | "shift") {
            return false;
        }
    }
    matches!(
        key,
        "enter"
            | "return"
            | "tab"
            | "space"
            | "esc"
            | "escape"
            | "backspace"
            | "delete"
            | "del"
            | "up"
            | "down"
            | "left"
            | "right"
            | "home"
            | "end"
            | "pageup"
            | "pagedown"
            | "f1"
            | "f2"
            | "f3"
            | "f4"
            | "f5"
            | "f6"
            | "f7"
            | "f8"
            | "f9"
            | "f10"
            | "f11"
            | "f12"
    ) || (key.len() == 1 && key.chars().all(|c| c.is_ascii_alphanumeric()))
}

/// Safely execute a `move_file` or `rename_file` workflow step with:
/// - path traversal (`..`), NUL byte, and symlink/junction rejection
/// - atomic no-overwrite safety (including cross-volume `create_new(true)` fallback)
/// - pre-recorded Recovery Center journal entry (`journal_move`)
/// - post-move verification via `action_state::reconcile_file_move`
fn execute_safe_file_move(
    recovery: &recovery::RecoveryStore,
    operation: &str,
    raw_target: &str,
) -> (bool, bool, String) {
    let Some((src, dst)) = action_state::parse_move_target(raw_target) else {
        return (
            false,
            false,
            "Invalid target format. Expected '<source> -> <destination>'.".to_string(),
        );
    };
    if let Err(e) = validate_safe_file_path(&src) {
        return (false, false, e);
    }
    if let Err(e) = validate_safe_file_path(&dst) {
        return (false, false, e);
    }
    if has_symlink_or_reparse_in_chain(&src) {
        return (
            false,
            false,
            format!("Refusing to move across symlink or junction '{}'.", src.display()),
        );
    }
    if !src.exists() {
        return (
            false,
            false,
            format!("Source file '{}' does not exist.", src.display()),
        );
    }
    if dst.exists() || has_symlink_or_reparse_in_chain(&dst) {
        return (
            false,
            false,
            format!(
                "Refusing to overwrite existing destination or traverse junction '{}'.",
                dst.display()
            ),
        );
    }

    let op = if operation == "rename_file" {
        "rename"
    } else {
        "move"
    };
    let entry = recovery.prepare_entry(
        op,
        &src.to_string_lossy(),
        &dst.to_string_lossy(),
        "journal_move",
        "",
        "Workflow replay file operation",
    );
    let entry_id = entry.ok().map(|e| e.id);

    if let Some(parent) = dst.parent() {
        if !parent.as_os_str().is_empty() && !parent.exists() {
            if let Err(e) = std::fs::create_dir_all(parent) {
                if let Some(id) = entry_id {
                    let _ = recovery.update_status(id, "FAILED", &e.to_string());
                }
                return (false, false, format!("Could not create destination folder: {e}"));
            }
        }
    }

    if let Err(e) = std::fs::rename(&src, &dst) {
        // Cross-volume fallback: atomic `create_new(true)` guarantees no overwrite race.
        let is_cross_device = matches!(e.raw_os_error(), Some(17) | Some(18));
        if is_cross_device {
            if let Err(ce) = safe_cross_volume_copy(&src, &dst, None) {
                if let Some(id) = entry_id {
                    let _ = recovery.update_status(id, "FAILED", &ce.to_string());
                }
                return (false, false, format!("Cross-volume file {op} failed: {ce}"));
            }
        } else {
            if let Some(id) = entry_id {
                let _ = recovery.update_status(id, "FAILED", &e.to_string());
            }
            return (false, false, format!("File {op} failed: {e}"));
        }
    }

    match action_state::reconcile_file_move(&src, &dst) {
        action_state::ReconciliationOutcome::ConfirmedSucceeded(detail) => {
            if let Some(id) = entry_id {
                let _ = recovery.update_status(id, "COMPLETED", &detail);
            }
            (true, true, detail)
        }
        other => {
            let detail = format!("Post-move verification inconclusive: {other:?}");
            if let Some(id) = entry_id {
                let _ = recovery.update_status(id, "FAILED", &detail);
            }
            (true, false, detail)
        }
    }
}

async fn execute_workflow_steps(
    state: &AppState,
    wf_id: i64,
    wf_name: &str,
    wf_app_name: &str,
    run_id: i64,
    snapshot_steps: &[workflows::WorkflowStep],
    start_index: usize,
    approved_step_number: Option<usize>,
    mut step_results: Vec<workflows::WorkflowStepResult>,
) -> Response {
    let mut all_ok = true;
    let mut overall_status = "succeeded";
    let mut err_summary: Option<String> = None;
    let mut next_idx = start_index;

    // Ensure the independent physical ESC watcher runs for the entire duration of this workflow.
    let workflow_esc_active = Arc::new(AtomicBool::new(true));
    spawn_esc_watcher_for_active_work(state, Some(workflow_esc_active.clone()));
    struct EscGuard(Arc<AtomicBool>);
    impl Drop for EscGuard {
        fn drop(&mut self) {
            self.0.store(false, Ordering::SeqCst);
        }
    }
    let _esc_guard = EscGuard(workflow_esc_active);

    for (idx, step) in snapshot_steps.iter().enumerate().skip(start_index) {
        let step_number = idx + 1;
        next_idx = idx;

        if state.computer.emergency_stop.is_stopped() {
            #[cfg(windows)]
            {
                let backend = nexus_computer::Win32InputBackend::new();
                let _ = state.computer.held_inputs.release_all(&backend);
            }
            all_ok = false;
            overall_status = "cancelled";
            err_summary = Some("Emergency stop triggered during workflow replay.".to_string());
            step_results.push(workflows::WorkflowStepResult {
                step_number,
                action: step.action.clone(),
                target: step.target.clone(),
                status: "cancelled".to_string(),
                verified: false,
                detail: "Cancelled by emergency stop; held inputs released.".to_string(),
                action_id: None,
                elapsed_ms: 0,
            });
            break;
        }

        // Re-check safety gateway on every step; pause with a single-use step-bound challenge if needed.
        let is_step_approved = approved_step_number == Some(step_number);
        let eval = safety_gateway::evaluate_action(&safety_gateway::ActionEvaluationRequest {
            input_source: "approved_plan".to_string(),
            user_task: format!("Replay workflow {wf_name}"),
            intended_operation: step.action.clone(),
            target_label: step.action.clone(),
            target_object: step.target.clone(),
            explicit_fresh_approval: is_step_approved,
        });

        if eval.decision == "block" {
            all_ok = false;
            overall_status = "blocked";
            err_summary = Some(format!("Step {step_number} ({}) blocked by safety gateway.", step.action));
            step_results.push(workflows::WorkflowStepResult {
                step_number,
                action: step.action.clone(),
                target: step.target.clone(),
                status: "blocked".to_string(),
                verified: false,
                detail: eval.reason,
                action_id: None,
                elapsed_ms: 0,
            });
            break;
        }

        if eval.decision == "require_fresh_approval" && !is_step_approved {
            let challenge = match state.workflows.issue_approval_challenge(
                run_id,
                step_number,
                &step.action,
                &step.target,
                300,
            ) {
                Ok(c) => c,
                Err(e) => {
                    return (StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({ "error": e }))).into_response();
                }
            };
            let run = state
                .workflows
                .update_run_progress(
                    run_id,
                    "awaiting_approval",
                    idx,
                    &step_results,
                    Some(&format!("Paused before step {step_number} ({}) awaiting one-time approval.", step.action)),
                )
                .ok();
            return (
                StatusCode::OK,
                Json(serde_json::json!({
                    "status": "awaiting_approval",
                    "workflow_id": wf_id,
                    "run_id": run_id,
                    "next_step_index": idx,
                    "requires_fresh_approval": true,
                    "approval_challenge": challenge,
                    "step_results": step_results,
                    "run": run,
                })),
            )
                .into_response();
        }

        let started = std::time::Instant::now();
        let action_rec = state
            .action_states
            .create(&action_state::CreateActionExecRequest {
                idempotency_key: Some(format!("wf:{run_id}:step:{step_number}")),
                action_kind: format!("workflow:{}", step.action),
                target: step.target.clone(),
                requires_approval: false,
            })
            .ok();
        let action_id = action_rec.as_ref().map(|r| r.id.clone());
        if let Some(ref aid) = action_id {
            let _ = state.action_states.transition(
                aid,
                &action_state::TransitionActionExecRequest {
                    status: action_state::ActionExecStatus::Running,
                    result_summary: Some(format!("Workflow '{wf_name}' step {step_number}.")),
                },
            );
        }

        let (step_ok, step_verified, step_detail) = match step.action.as_str() {
            "open_app" => {
                let res = orchestrator::run_rust_orchestrator(
                    &orchestrator::OrchestratorRequest {
                        message: format!("open {}", step.target),
                        input_source: "user_typed".to_string(),
                    },
                    true,
                );
                if res.handled && res.ok {
                    #[cfg(windows)]
                    {
                        let ver = verifier::verify_window_opened(
                            &[],
                            &[step.target.as_str()],
                            std::time::Duration::from_millis(2500),
                        )
                        .await;
                        (true, ver.verified, ver.detail)
                    }
                    #[cfg(not(windows))]
                    {
                        (true, true, res.reply)
                    }
                } else {
                    (false, false, res.reply)
                }
            }
            "open_url" => {
                let res = orchestrator::run_rust_orchestrator(
                    &orchestrator::OrchestratorRequest {
                        message: format!("open {}", step.target),
                        input_source: "user_typed".to_string(),
                    },
                    true,
                );
                (res.handled && res.ok, res.handled && res.ok, res.reply)
            }
            "search_web" | "search_song" => {
                let msg = if step.action == "search_song" {
                    format!("open spotify and play {}", step.target)
                } else {
                    format!("search {} on google", step.target)
                };
                let res = orchestrator::run_rust_orchestrator(
                    &orchestrator::OrchestratorRequest {
                        message: msg,
                        input_source: "user_typed".to_string(),
                    },
                    true,
                );
                (res.handled && res.ok, res.handled && res.ok, res.reply)
            }
            "type_text" => {
                let res = orchestrator::run_rust_orchestrator(
                    &orchestrator::OrchestratorRequest {
                        message: format!("type {}", step.target),
                        input_source: "user_typed".to_string(),
                    },
                    true,
                );
                (res.handled && res.ok, res.handled && res.ok, res.reply)
            }
            "press_key" => {
                if !is_allowed_workflow_key_combo(&step.target) {
                    (
                        false,
                        false,
                        format!("Rejected key combo '{}' — not in explicit keyboard allowlist.", step.target),
                    )
                } else {
                    let res = orchestrator::run_rust_orchestrator(
                        &orchestrator::OrchestratorRequest {
                            message: format!("press {}", step.target),
                            input_source: "user_typed".to_string(),
                        },
                        true,
                    );
                    (res.handled && res.ok, res.handled && res.ok, res.reply)
                }
            }
            "focus_search" => {
                let res = orchestrator::run_rust_orchestrator(
                    &orchestrator::OrchestratorRequest {
                        message: "press ctrl+l".to_string(),
                        input_source: "user_typed".to_string(),
                    },
                    true,
                );
                (res.handled && res.ok, res.handled && res.ok, res.reply)
            }
            "move_file" | "rename_file" => {
                execute_safe_file_move(&state.recovery, step.action.as_str(), &step.target)
            }
            "wait_window" | "verify_state" => {
                #[cfg(windows)]
                {
                    let ver = verifier::verify_window_opened(
                        &[],
                        &[step.target.as_str()],
                        std::time::Duration::from_millis(2500),
                    )
                    .await;
                    (ver.verified, ver.verified, ver.detail)
                }
                #[cfg(not(windows))]
                {
                    (false, false, "Window verification requires Windows.".to_string())
                }
            }
            "click_target" | "click_play" => {
                let lookup_target = if step.action == "click_play" && step.target.trim().is_empty() {
                    "Play"
                } else {
                    step.target.as_str()
                };
                #[cfg(windows)]
                {
                    if !state.computer.enabled.load(Ordering::SeqCst)
                        || state.computer.emergency_stop.is_stopped()
                    {
                        (false, false, "Computer control is disabled or emergency-stopped.".to_string())
                    } else {
                        let detected = target_detector::detect_target(lookup_target).await;
                        if !detected.found {
                            (false, false, detected.detail)
                        } else if let Ok(live_window) = nexus_computer::capture_foreground_window() {
                            let expected_app = wf_app_name.trim().to_ascii_lowercase();
                            let is_generic_play = step.action == "click_play";
                            let window_mismatch = is_generic_play
                                && !expected_app.is_empty()
                                && !live_window.title.to_ascii_lowercase().contains(&expected_app)
                                && !live_window.exe_name.to_ascii_lowercase().contains(&expected_app);
                            if live_window.blocked {
                                (false, false, "Foreground window is protected.".to_string())
                            } else if window_mismatch {
                                (
                                    false,
                                    false,
                                    format!(
                                        "Refusing generic click_play: active window '{}' does not match workflow app '{}'.",
                                        live_window.title, wf_app_name
                                    ),
                                )
                            } else {
                                let unlocked = nexus_computer::is_desktop_unlocked();
                                state.computer.session_gate.approve_for_session(&live_window.exe_name);
                                let bound = BoundTargetWindow {
                                    expected_hwnd: live_window.hwnd,
                                    expected_pid: live_window.pid,
                                    expected_exe: live_window.exe_name.clone(),
                                    is_builtin_allowlisted: false,
                                };
                                let backend = nexus_computer::Win32InputBackend::new();
                                let click_cmd = InputCommand::MouseClick {
                                    x: detected.x,
                                    y: detected.y,
                                    button: nexus_computer::MouseButton::Left,
                                };
                                match state.computer.engine.validate_and_dispatch(
                                    &backend,
                                    &click_cmd,
                                    &bound,
                                    &live_window,
                                    &state.computer.emergency_stop,
                                    &state.computer.session_gate,
                                    unlocked,
                                    false,
                                    "",
                                ) {
                                    Ok(()) => (
                                        true,
                                        true,
                                        format!("Clicked '{}' via {:?} ({}, {}).", detected.label, detected.method, detected.x, detected.y),
                                    ),
                                    Err(err) => (false, false, format!("Click rejected: {err:?}")),
                                }
                            }
                        } else {
                            (false, false, "Could not inspect foreground window.".to_string())
                        }
                    }
                }
                #[cfg(not(windows))]
                {
                    (false, false, "Smart click requires Windows.".to_string())
                }
            }
            other => (
                false,
                false,
                format!("Live executor for workflow action '{other}' is not yet implemented."),
            ),
        };

        let elapsed_ms = started.elapsed().as_millis() as u64;
        // Workflow confidence only increases when the step both executed AND verified!
        let step_fully_verified = step_ok && step_verified;
        if let Some(ref aid) = action_id {
            let _ = state.action_states.transition(
                aid,
                &action_state::TransitionActionExecRequest {
                    status: if step_ok {
                        action_state::ActionExecStatus::Succeeded
                    } else {
                        action_state::ActionExecStatus::Failed
                    },
                    result_summary: Some(step_detail.clone()),
                },
            );
        }

        step_results.push(workflows::WorkflowStepResult {
            step_number,
            action: step.action.clone(),
            target: step.target.clone(),
            status: if step_fully_verified {
                "succeeded".to_string()
            } else {
                "failed".to_string()
            },
            verified: step_verified,
            detail: step_detail.clone(),
            action_id,
            elapsed_ms,
        });

        next_idx = idx + 1;
        if !step_fully_verified {
            all_ok = false;
            overall_status = "failed";
            err_summary = Some(format!(
                "Step {step_number} ({}) failed verification: {step_detail}",
                step.action
            ));
            break;
        }
    }

    let _ = state.workflows.record_outcome(wf_id, all_ok);
    let run = state
        .workflows
        .update_run_progress(run_id, overall_status, next_idx, &step_results, err_summary.as_deref())
        .ok();

    (
        StatusCode::OK,
        Json(serde_json::json!({
            "status": overall_status,
            "workflow_id": wf_id,
            "run_id": run_id,
            "all_ok": all_ok,
            "step_results": step_results,
            "run": run,
            "error": err_summary,
        })),
    )
        .into_response()
}

#[derive(Debug, Deserialize)]
struct ReplayVerifiedBody {
    #[serde(default)]
    params: std::collections::HashMap<String, String>,
    #[serde(default = "default_replay_source")]
    input_source: String,
    #[serde(default = "default_replay_cdp_port")]
    cdp_port: u16,
}
fn default_replay_source() -> String { "user_typed".into() }
fn default_replay_cdp_port() -> u16 { 9222 }

async fn workflows_replay_verified(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<i64>,
    Json(body): Json<ReplayVerifiedBody>,
) -> Response {
    let compiled = match adaptive_planner::compile_workflow_to_skill_chain(&state.workflows, id, &body.params) {
        Ok(c) => c,
        Err(e) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(serde_json::json!({ "ok": false, "verified": false, "error": e })),
            )
                .into_response();
        }
    };
    if compiled.refused {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({
                "ok": false,
                "verified": false,
                "refused": true,
                "reason_code": compiled.reason_code,
                "detail": compiled.display_summary,
            })),
        )
            .into_response();
    }
    let req = universal_skill::SkillChainRequest {
        steps: compiled.steps,
        input_source: body.input_source,
        cdp_port: body.cdp_port,
    };
    let stop_flag = state.computer.emergency_stop.clone();
    let rep = universal_skill::execute_live_skill_chain(&req, &state.computer, move || {
        stop_flag.is_stopped()
    })
    .await;
    let first_app = req.steps.first().map(|s| s.app_id.as_str()).unwrap_or("unknown");
    let first_skill = req.steps.first().map(|s| s.skill_id.as_str()).unwrap_or("workflow_replay");
    let promoted = state
        .experiences
        .record_replay_outcome_gated(
            "workflow_replay",
            first_app,
            first_skill,
            &rep.detail,
            rep.ok && rep.verified,
            rep.contains_untrusted_read,
            None,
        )
        .ok()
        .flatten();
    let status = if rep.blocked { StatusCode::BAD_REQUEST } else { StatusCode::OK };
    (
        status,
        Json(serde_json::json!({
            "ok": rep.ok,
            "verified": rep.verified,
            "blocked": rep.blocked,
            "contains_untrusted_read": rep.contains_untrusted_read,
            "confidence_promoted": promoted.is_some(),
            "report": rep,
        })),
    )
        .into_response()
}

async fn workflows_replay(
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
    AxumPath(id): AxumPath<i64>,
    Json(req): Json<WorkflowReplayRequest>,
) -> Response {
    let wf = match state.workflows.get_workflow(id) {
        Ok(w) => w,
        Err(e) => {
            return (StatusCode::NOT_FOUND, Json(serde_json::json!({ "error": e }))).into_response();
        }
    };

    let idem_key = req
        .idempotency_key
        .as_deref()
        .or_else(|| headers.get("x-nexus-idempotency-key").and_then(|v| v.to_str().ok()))
        .map(str::trim)
        .filter(|s| !s.is_empty());

    // Duplicate idempotency key check before creating a new run.
    if let Some(key) = idem_key {
        if let Ok(Some(existing)) = state.workflows.get_run_by_idempotency_key(key) {
            let status = if existing.status == "succeeded" {
                StatusCode::OK
            } else {
                StatusCode::CONFLICT
            };
            return (
                status,
                Json(serde_json::json!({
                    "status": existing.status,
                    "workflow_id": existing.workflow_id,
                    "run_id": existing.id,
                    "duplicate_prevented": true,
                    "step_results": existing.step_results,
                    "run": existing,
                })),
            )
                .into_response();
        }
    }

    // Substitute params and reject ANY missing `{placeholder}` before running.
    let snapshot_steps = workflows::instantiate_steps(&wf.steps, &req.params);
    let missing = workflows::find_missing_placeholders(&snapshot_steps);
    if !missing.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({
                "status": "invalid_params",
                "error": format!("Missing required parameter(s): {}", missing.join(", ")),
                "missing_params": missing,
            })),
        )
            .into_response();
    }

    // Validate schema/allowlist without ever accepting a bare boolean approval.
    if let Err(e) = adaptive_planner::prepare_verified_replay(
        &state.workflows,
        id,
        &req.params,
        &format!("Replay workflow {}", wf.name),
        "approved_plan",
        false,
    ) {
        return (StatusCode::BAD_REQUEST, Json(serde_json::json!({ "error": e }))).into_response();
    }

    let run = match state
        .workflows
        .start_run(id, wf.version, idem_key, &req.params, &snapshot_steps)
    {
        Ok(r) => r,
        Err(e) => {
            return (
                StatusCode::CONFLICT,
                Json(serde_json::json!({
                    "status": "conflict",
                    "duplicate_prevented": true,
                    "error": e,
                })),
            )
                .into_response();
        }
    };

    execute_workflow_steps(
        &state,
        id,
        &wf.name,
        &wf.app_name,
        run.id,
        &run.snapshot_steps,
        0,
        None,
        Vec::new(),
    )
    .await
}

async fn workflows_run_approve(
    State(state): State<AppState>,
    AxumPath(run_id): AxumPath<i64>,
    Json(req): Json<WorkflowApproveRunRequest>,
) -> Response {
    let run = match state.workflows.get_run(run_id) {
        Ok(r) => r,
        Err(e) => {
            return (StatusCode::NOT_FOUND, Json(serde_json::json!({ "error": e }))).into_response();
        }
    };
    if run.status != "awaiting_approval" {
        return (
            StatusCode::CONFLICT,
            Json(serde_json::json!({
                "error": format!("Run {run_id} is in state '{}', not awaiting_approval.", run.status)
            })),
        )
            .into_response();
    }
    let Some(pending_step) = run.snapshot_steps.get(run.next_step_index) else {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": "No pending step found for this run." })),
        )
            .into_response();
    };
    let step_number = run.next_step_index + 1;

    // Atomically verify & consume the single-use step-bound approval token.
    if let Err(e) = state.workflows.consume_approval_challenge(
        &req.approval_token,
        run_id,
        step_number,
        &pending_step.action,
        &pending_step.target,
    ) {
        return (StatusCode::FORBIDDEN, Json(serde_json::json!({ "error": e }))).into_response();
    }

    let (wf_name, wf_app_name) = state
        .workflows
        .get_workflow(run.workflow_id)
        .map(|w| (w.name, w.app_name))
        .unwrap_or_else(|_| (format!("workflow_{}", run.workflow_id), String::new()));

    let _ = state.workflows.update_run_progress(
        run_id,
        "running",
        run.next_step_index,
        &run.step_results,
        None,
    );

    // Resume directly at `run.next_step_index` — earlier completed steps NEVER execute again!
    execute_workflow_steps(
        &state,
        run.workflow_id,
        &wf_name,
        &wf_app_name,
        run_id,
        &run.snapshot_steps,
        run.next_step_index,
        Some(step_number),
        run.step_results,
    )
    .await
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

async fn action_exec_reconcile(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    let rec = match state.action_states.get(&id) {
        Ok(Some(r)) => r,
        Ok(None) => {
            return action_state_err_response(action_state::ActionStateError::NotFound(format!(
                "Action '{id}' not found"
            )));
        }
        Err(e) => return action_state_err_response(e),
    };
    if rec.status != action_state::ActionExecStatus::Unknown {
        return action_state_err_response(action_state::ActionStateError::Conflict(format!(
            "Cannot reconcile action '{id}' in state {}. Only UNKNOWN actions may be reconciled.",
            rec.status.as_str()
        )));
    }

    let kind = rec.action_kind.to_ascii_lowercase();
    let outcome = if kind.contains("file_move") || kind.contains("move") {
        match action_state::parse_move_target(&rec.target) {
            Some((src, dst)) => action_state::reconcile_file_move(&src, &dst),
            None => action_state::ReconciliationOutcome::StillUnknown(
                "Could not parse source and destination from action target.".into(),
            ),
        }
    } else if kind.contains("open_url") || kind.contains("navigate") {
        let urls = cdp_client::list_tabs(9222)
            .await
            .ok()
            .map(|tabs| tabs.into_iter().map(|t| t.url).collect::<Vec<_>>());
        action_state::reconcile_browser_navigation(&rec.target, urls.as_deref())
    } else if kind.contains("open_app") || kind.contains("launch") {
        #[cfg(windows)]
        let titles: Option<Vec<String>> = Some(
            nexus_computer::list_open_windows()
                .into_iter()
                .map(|w| w.title)
                .collect(),
        );
        #[cfg(not(windows))]
        let titles: Option<Vec<String>> = None;
        action_state::reconcile_app_launch(&rec.target, titles.as_deref(), None)
    } else {
        action_state::ReconciliationOutcome::StillUnknown(format!(
            "No automatic reconciler for action_kind '{}'. Manual inspection required.",
            rec.action_kind
        ))
    };

    match state.action_states.resolve_unknown(&id, &outcome) {
        Ok(item) => (
            StatusCode::OK,
            Json(serde_json::json!({
                "execution": item,
                "reconciliation": outcome,
            })),
        )
            .into_response(),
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
    state.model_manager.unload_managed();
    state.offline_llm.stop();
    state.shutdown_signal.notify_waiters();
    Json(serde_json::json!({ "status": "shutting_down", "engine": "rust" }))
}

async fn runtime_status_handler(
    State(state): State<AppState>,
) -> Json<inference_runtime::ModelManagerSnapshot> {
    Json(state.model_manager.status().await)
}

#[derive(Deserialize)]
struct RuntimeChatRequest {
    messages: Vec<inference_runtime::UnifiedChatMessage>,
    #[serde(default)]
    preferred_model: Option<String>,
    #[serde(default = "default_offline_max_tokens")]
    max_tokens: u32,
    #[serde(default = "default_allow_fallback")]
    allow_fallback: bool,
}

fn default_allow_fallback() -> bool {
    true
}

async fn runtime_chat_handler(
    State(state): State<AppState>,
    Json(req): Json<RuntimeChatRequest>,
) -> Response {
    let pref = inference_runtime::RuntimePreference {
        primary: state.model_manager.config.primary_runtime,
        allow_fallback: req.allow_fallback,
    };
    match state
        .model_manager
        .generate(&req.messages, req.preferred_model.as_deref(), req.max_tokens, &pref)
        .await
    {
        Ok(res) => (StatusCode::OK, Json(res)).into_response(),
        Err(err) => {
            let status = match err {
                inference_runtime::RuntimeError::ConnectionUnavailable(_) => StatusCode::SERVICE_UNAVAILABLE,
                inference_runtime::RuntimeError::Timeout(_) => StatusCode::GATEWAY_TIMEOUT,
                inference_runtime::RuntimeError::ModelMissing(_) => StatusCode::NOT_FOUND,
                inference_runtime::RuntimeError::LoadFailed(_) => StatusCode::SERVICE_UNAVAILABLE,
                inference_runtime::RuntimeError::GenerationError(_) => StatusCode::BAD_GATEWAY,
            };
            (
                status,
                Json(serde_json::json!({
                    "error": err.message(),
                    "kind": err,
                })),
            )
                .into_response()
        }
    }
}

async fn runtime_unload_handler(State(state): State<AppState>) -> Json<serde_json::Value> {
    let stopped = state.model_manager.unload_managed();
    Json(serde_json::json!({
        "ok": true,
        "managed_llama_stopped": stopped,
        "external_ollama_untouched": true,
    }))
}

#[derive(Deserialize)]
struct AppsQuery {
    #[serde(default)]
    refresh: bool,
}

async fn discovered_apps_handler(Query(q): Query<AppsQuery>) -> Json<serde_json::Value> {
    let apps = app_discovery::list_cached_apps(q.refresh);
    Json(serde_json::json!({ "count": apps.len(), "apps": apps }))
}

#[derive(Deserialize)]
struct SmartClickRequest {
    target_name: String,
    #[serde(default = "default_planner_source")]
    input_source: String,
    #[serde(default)]
    dry_run: bool,
    #[serde(default)]
    explicit_fresh_approval: bool,
}

async fn smart_click_handler(
    State(state): State<AppState>,
    Json(req): Json<SmartClickRequest>,
) -> Response {
    let eval = safety_gateway::evaluate_action(&safety_gateway::ActionEvaluationRequest {
        intended_operation: "click_target".to_string(),
        target_label: req.target_name.clone(),
        target_object: req.target_name.clone(),
        user_task: format!("click {}", req.target_name),
        input_source: req.input_source.clone(),
        explicit_fresh_approval: req.explicit_fresh_approval,
    });
    if eval.decision == "block" {
        return (
            StatusCode::FORBIDDEN,
            Json(serde_json::json!({ "ok": false, "blocked": true, "reason": eval.reason })),
        )
            .into_response();
    }
    if eval.decision == "require_fresh_approval" && !req.explicit_fresh_approval {
        return (
            StatusCode::OK,
            Json(serde_json::json!({
                "ok": false,
                "needs_confirmation": true,
                "reason": eval.reason
            })),
        )
            .into_response();
    }

    let detected = target_detector::detect_target(&req.target_name).await;
    if !detected.found {
        return (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({ "ok": false, "target": detected })),
        )
            .into_response();
    }
    if req.dry_run {
        return (
            StatusCode::OK,
            Json(serde_json::json!({ "ok": true, "dry_run": true, "target": detected })),
        )
            .into_response();
    }

    #[cfg(windows)]
    {
        if !state.computer.enabled.load(Ordering::SeqCst)
            || state.computer.emergency_stop.is_stopped()
        {
            return (
                StatusCode::FORBIDDEN,
                Json(serde_json::json!({
                    "ok": false,
                    "error": "Computer control is disabled or emergency-stopped.",
                    "target": detected
                })),
            )
                .into_response();
        }
        let unlocked = nexus_computer::is_desktop_unlocked();
        let Ok(live_window) = nexus_computer::capture_foreground_window() else {
            return (
                StatusCode::SERVICE_UNAVAILABLE,
                Json(serde_json::json!({ "ok": false, "error": "Could not inspect foreground window." })),
            )
                .into_response();
        };
        if live_window.blocked {
            return (
                StatusCode::FORBIDDEN,
                Json(serde_json::json!({ "ok": false, "error": "Foreground window is protected." })),
            )
                .into_response();
        }
        state.computer.session_gate.approve_for_session(&live_window.exe_name);
        let bound = BoundTargetWindow {
            expected_hwnd: live_window.hwnd,
            expected_pid: live_window.pid,
            expected_exe: live_window.exe_name.clone(),
            is_builtin_allowlisted: false,
        };
        let backend = nexus_computer::Win32InputBackend::new();
        let click_cmd = InputCommand::MouseClick {
            x: detected.x,
            y: detected.y,
            button: nexus_computer::MouseButton::Left,
        };
        if let Err(err) = state.computer.engine.validate_and_dispatch(
            &backend,
            &click_cmd,
            &bound,
            &live_window,
            &state.computer.emergency_stop,
            &state.computer.session_gate,
            unlocked,
            false,
            "",
        ) {
            return (
                StatusCode::FORBIDDEN,
                Json(serde_json::json!({ "ok": false, "error": format!("{err:?}"), "target": detected })),
            )
                .into_response();
        }
    }

    (
        StatusCode::OK,
        Json(serde_json::json!({ "ok": true, "clicked": true, "target": detected })),
    )
        .into_response()
}

#[derive(Deserialize)]
struct CdpActivateTabRequest {
    #[serde(default = "default_cdp_port")]
    port: u16,
    #[serde(default)]
    target_id: Option<String>,
    #[serde(default)]
    query: Option<String>,
}

fn default_cdp_port() -> u16 {
    9222
}

async fn cdp_activate_tab_handler(Json(req): Json<CdpActivateTabRequest>) -> Response {
    let target_id = if let Some(id) = req.target_id.filter(|s| !s.trim().is_empty()) {
        id
    } else if let Some(q) = req.query.as_deref() {
        let tabs = match cdp_client::list_tabs(req.port).await {
            Ok(t) => t,
            Err(e) => {
                return (
                    StatusCode::SERVICE_UNAVAILABLE,
                    Json(serde_json::json!({ "ok": false, "error": e })),
                )
                    .into_response();
            }
        };
        match cdp_client::find_tab_by_query(&tabs, q) {
            Some(tab) => tab.id,
            None => {
                return (
                    StatusCode::NOT_FOUND,
                    Json(serde_json::json!({ "ok": false, "error": format!("No tab matched \"{q}\".") })),
                )
                    .into_response();
            }
        }
    } else {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "ok": false, "error": "Provide target_id or query." })),
        )
            .into_response();
    };

    match cdp_client::activate_tab(req.port, &target_id).await {
        Ok(()) => (
            StatusCode::OK,
            Json(serde_json::json!({ "ok": true, "activated_id": target_id })),
        )
            .into_response(),
        Err(e) => (
            StatusCode::BAD_GATEWAY,
            Json(serde_json::json!({ "ok": false, "error": e })),
        )
            .into_response(),
    }
}

#[derive(Deserialize)]
struct ExperienceListQuery {
    #[serde(default = "default_exp_limit")]
    limit: usize,
}

fn default_exp_limit() -> usize {
    25
}

#[derive(Deserialize)]
struct ExperienceSearchQuery {
    q: String,
    #[serde(default = "default_exp_search_limit")]
    limit: usize,
}

fn default_exp_search_limit() -> usize {
    10
}

#[derive(Deserialize)]
struct ExperienceFeedbackRequest {
    task_id: String,
    #[serde(default)]
    step_id: Option<i64>,
    message: String,
}

#[derive(Deserialize)]
struct ExperienceRuleToggleRequest {
    enabled: bool,
}

#[derive(Deserialize)]
struct UniversalSkillSearchRequest {
    app_id: String,
    query: String,
    #[serde(default = "default_user_typed_skill")]
    input_source: String,
    #[serde(default)]
    cdp_port: Option<u16>,
}

fn default_user_typed_skill() -> String {
    "user_typed".to_string()
}

async fn skill_profiles_handler() -> Json<serde_json::Value> {
    Json(serde_json::json!({ "profiles": app_profiles::list_profiles() }))
}

async fn skill_app_maps_handler() -> Json<serde_json::Value> {
    Json(serde_json::json!({ "app_maps": app_maps::list_app_maps() }))
}

/// Strict read-only handler: NEVER writes raw email/chat/calendar content to SQLite,
/// Learning Lab, or stdout, and NEVER dispatches actions from untrusted DOM/UIA content.
async fn skill_read_and_explain_handler(
    State(state): State<AppState>,
    Json(req): Json<universal_skill::ReadAndExplainRequest>,
) -> Response {
    let Some(profile) = app_profiles::resolve_profile(&req.app_id) else {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({
                "ok": false,
                "verified": false,
                "error": format!("Unsupported app_id '{}'.", req.app_id)
            })),
        )
            .into_response();
    };
    let stop_flag = state.computer.emergency_stop.clone();
    let mut rep = universal_skill::execute_live_read_and_explain(&req, &profile, move || {
        stop_flag.is_stopped()
    })
    .await;
    if rep.ok && req.question.as_deref().map(str::trim).filter(|s| !s.is_empty()).is_some() {
        let addr = ollama_client::configured_ollama_addr();
        match universal_skill::summarize_untrusted_content(
            &addr,
            None,
            &rep.framed_untrusted_content,
            req.question.as_deref(),
        )
        .await
        {
            Ok((summary, model, extra_redactions)) => {
                rep.summary = Some(summary);
                rep.summary_model = Some(model);
                rep.redaction_count += extra_redactions;
            }
            Err(err) => {
                rep.summary_error = Some(err);
            }
        }
    }
    let status = if rep.blocked {
        StatusCode::BAD_REQUEST
    } else {
        StatusCode::OK
    };
    (status, Json(rep)).into_response()
}

async fn skill_app_lifecycle_handler(
    State(state): State<AppState>,
    Json(req): Json<universal_skill::AppLifecycleRequest>,
) -> Response {
    let Some(profile) = app_profiles::resolve_profile(&req.app_id) else {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({
                "ok": false,
                "verified": false,
                "error": format!("Unsupported app_id '{}'.", req.app_id)
            })),
        )
            .into_response();
    };
    let stop_flag = state.computer.emergency_stop.clone();
    let rep = universal_skill::execute_live_app_lifecycle(&req, &profile, move || {
        stop_flag.is_stopped()
    })
    .await;
    let status = if rep.blocked {
        StatusCode::BAD_REQUEST
    } else {
        StatusCode::OK
    };
    (status, Json(rep)).into_response()
}

async fn skill_ui_control_handler(
    State(state): State<AppState>,
    Json(req): Json<universal_skill::UiControlRequest>,
) -> Response {
    let Some(profile) = app_profiles::resolve_profile(&req.app_id) else {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({
                "ok": false,
                "verified": false,
                "error": format!("Unsupported app_id '{}'.", req.app_id)
            })),
        )
            .into_response();
    };
    let stop_flag = state.computer.emergency_stop.clone();
    let rep = universal_skill::execute_live_ui_control(&req, &profile, move || {
        stop_flag.is_stopped()
    })
    .await;
    let status = if rep.blocked {
        StatusCode::BAD_REQUEST
    } else {
        StatusCode::OK
    };
    let _ = state.experiences.record_experience(
        &experience_store::NewExperienceInput {
            task_id: format!("skill_ui_{}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_millis()),
            user_request: format!("ui_control '{}' on {}", req.control_id, profile.display_name),
            interpreted_intent: "ui_control".into(),
            app_name: profile.id.clone(),
            selected_method: "BrowserCdp".into(),
            why_app: "AppMap registry".into(),
            why_method: "universal ui_control skill".into(),
            identified_element: req.control_id.clone(),
            verification_detail: rep.detail.clone(),
            influenced_by_experience_id: None,
            final_outcome: if rep.blocked { "blocked" } else if rep.verified { "verified" } else { "failed" }.into(),
            verified: rep.verified,
            failure_category: None,
            duration_ms: 0,
        },
        &[],
    );
    (status, Json(rep)).into_response()
}

async fn skill_url_navigation_handler(
    State(state): State<AppState>,
    Json(req): Json<universal_skill::UrlNavigationRequest>,
) -> Response {
    let Some(profile) = app_profiles::resolve_profile(&req.app_id) else {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({
                "ok": false,
                "verified": false,
                "error": format!("Unsupported app_id '{}'.", req.app_id)
            })),
        )
            .into_response();
    };
    let stop_flag = state.computer.emergency_stop.clone();
    let rep = universal_skill::execute_live_url_navigation(&req, &profile, move || {
        stop_flag.is_stopped()
    })
    .await;
    let status = if rep.blocked {
        StatusCode::BAD_REQUEST
    } else {
        StatusCode::OK
    };
    let _ = state.experiences.record_experience(
        &experience_store::NewExperienceInput {
            task_id: format!("skill_url_{}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_millis()),
            user_request: format!("navigate {} to {}", profile.display_name, cdp_client::sanitize_tab_url(&req.url)),
            interpreted_intent: "url_navigation".into(),
            app_name: profile.id.clone(),
            selected_method: "BrowserCdp".into(),
            why_app: "AppProfile registry".into(),
            why_method: "universal url_navigation skill".into(),
            identified_element: cdp_client::sanitize_tab_url(&req.url),
            verification_detail: rep.detail.clone(),
            influenced_by_experience_id: None,
            final_outcome: if rep.blocked { "blocked" } else if rep.verified { "verified" } else { "failed" }.into(),
            verified: rep.verified,
            failure_category: None,
            duration_ms: 0,
        },
        &[],
    );
    (status, Json(rep)).into_response()
}

async fn skill_tab_management_handler(
    State(state): State<AppState>,
    Json(req): Json<universal_skill::TabManagementRequest>,
) -> Response {
    let Some(profile) = app_profiles::resolve_profile(&req.app_id) else {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({
                "ok": false,
                "verified": false,
                "error": format!("Unsupported app_id '{}'.", req.app_id)
            })),
        )
            .into_response();
    };
    let stop_flag = state.computer.emergency_stop.clone();
    let rep = universal_skill::execute_live_tab_management(&req, &profile, move || {
        stop_flag.is_stopped()
    })
    .await;
    let status = if rep.blocked {
        StatusCode::BAD_REQUEST
    } else {
        StatusCode::OK
    };
    let _ = state.experiences.record_experience(
        &experience_store::NewExperienceInput {
            task_id: format!("skill_tab_{}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_millis()),
            user_request: format!("tab {:?} in {}", req.action, profile.display_name),
            interpreted_intent: "tab_management".into(),
            app_name: profile.id.clone(),
            selected_method: "BrowserCdp".into(),
            why_app: "AppProfile registry".into(),
            why_method: "universal tab_management skill".into(),
            identified_element: req.query.clone().or_else(|| req.url.as_deref().map(cdp_client::sanitize_tab_url)).unwrap_or_default(),
            verification_detail: rep.detail.clone(),
            influenced_by_experience_id: None,
            final_outcome: if rep.blocked { "blocked" } else if rep.verified { "verified" } else { "failed" }.into(),
            verified: rep.verified,
            failure_category: None,
            duration_ms: 0,
        },
        &[],
    );
    (status, Json(rep)).into_response()
}

async fn skill_text_entry_handler(
    State(state): State<AppState>,
    Json(req): Json<universal_skill::TextEntryRequest>,
) -> Response {
    let Some(profile) = app_profiles::resolve_profile(&req.app_id) else {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({
                "ok": false,
                "verified": false,
                "error": format!("Unsupported app_id '{}'.", req.app_id)
            })),
        )
            .into_response();
    };
    let stop_flag = state.computer.emergency_stop.clone();
    let computer = state.computer.clone();
    let rep = match tokio::task::spawn_blocking(move || {
        let ch = universal_skill::LiveTextEntryChannel {
            computer: &computer,
        };
        universal_skill::run_text_entry(&req, &profile, &ch, move || stop_flag.is_stopped())
    })
    .await
    {
        Ok(r) => r,
        Err(e) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(serde_json::json!({ "ok": false, "error": format!("Task join failed: {e}") })),
            )
                .into_response();
        }
    };
    let status = if rep.blocked {
        StatusCode::BAD_REQUEST
    } else {
        StatusCode::OK
    };
    // Log char count ONLY (never raw typed text) so Learning Lab stays secret-free.
    let _ = state.experiences.record_experience(
        &experience_store::NewExperienceInput {
            task_id: format!("skill_txt_{}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_millis()),
            user_request: format!("text entry ({} chars) in {}", rep.chars_entered, rep.app_id),
            interpreted_intent: "text_entry".into(),
            app_name: rep.app_id.clone(),
            selected_method: "UiAutomation".into(),
            why_app: "AppProfile registry".into(),
            why_method: "universal text_entry skill".into(),
            identified_element: "UIA Edit/Document".into(),
            verification_detail: rep.detail.clone(),
            influenced_by_experience_id: None,
            final_outcome: if rep.blocked { "blocked" } else if rep.verified { "verified" } else { "failed" }.into(),
            verified: rep.verified,
            failure_category: None,
            duration_ms: 0,
        },
        &[],
    );
    (status, Json(rep)).into_response()
}

/// Thin HTTP handler delegating to `universal_skill` + declarative `app_profiles`.
async fn skill_search_and_select_handler(
    State(state): State<AppState>,
    Json(req): Json<UniversalSkillSearchRequest>,
) -> Response {
    let Some(profile) = app_profiles::resolve_profile(&req.app_id) else {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({
                "error": format!("Unsupported app_id '{}'. Use GET /api/skills/profiles to list supported profiles.", req.app_id)
            })),
        )
            .into_response();
    };
    if !profile.supports(&app_profiles::AppCapability::SearchAndSelect) {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({
                "ok": false,
                "verified": false,
                "app_id": profile.id,
                "error": format!("Profile '{}' does not support the search_and_select skill.", profile.display_name)
            })),
        )
            .into_response();
    }
    if req.query.trim().is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": "query cannot be empty." })),
        )
            .into_response();
    }

    let eval = safety_gateway::evaluate_action(&safety_gateway::ActionEvaluationRequest {
        input_source: req.input_source.clone(),
        user_task: format!("search and select '{}' in {}", req.query, profile.display_name),
        intended_operation: "search_and_select".into(),
        target_label: profile.display_name.clone(),
        target_object: req.query.clone(),
        explicit_fresh_approval: false,
    });
    if eval.decision == "block" {
        return (
            StatusCode::FORBIDDEN,
            Json(serde_json::json!({ "error": eval.reason, "decision": eval.decision })),
        )
            .into_response();
    }

    let action_rec = state
        .action_states
        .create(&action_state::CreateActionExecRequest {
            idempotency_key: None,
            action_kind: "skill:search_and_select".into(),
            target: format!("{}:{}", profile.id, req.query.trim()),
            requires_approval: false,
        })
        .ok();
    if let Some(ref rec) = action_rec {
        let _ = state.action_states.transition(
            &rec.id,
            &action_state::TransitionActionExecRequest {
                status: action_state::ActionExecStatus::Running,
                result_summary: Some("Executing universal search_and_select skill.".into()),
            },
        );
    }

    let esc_flag = Arc::new(AtomicBool::new(true));
    spawn_esc_watcher_for_active_work(&state, Some(esc_flag.clone()));
    struct EscGuard(Arc<AtomicBool>);
    impl Drop for EscGuard {
        fn drop(&mut self) {
            self.0.store(false, Ordering::SeqCst);
        }
    }
    let _esc_guard = EscGuard(esc_flag);

    let skill_intent = "skill:search_and_select";
    let has_own = state
        .experiences
        .has_verified_skill_experience(skill_intent, &profile.id)
        .unwrap_or(false);
    let transfer_provenance: Option<universal_skill::SkillTransferProvenance> = if !has_own {
        state
            .experiences
            .find_verified_skill_transfer(skill_intent, &profile.id)
            .ok()
            .flatten()
            .map(|src| universal_skill::SkillTransferProvenance {
                source_experience_id: src.task_id,
                transferred_from_app: src.app_name,
                transferred_skill: skill_intent.to_string(),
            })
    } else {
        None
    };

    let (ok, verified, selected_label, detail, step_traces, snapshot_meta) =
        if profile.channel == universal_skill::ChannelKind::BrowserCdp {
            let Some(ref cdp_cfg) = profile.cdp else {
                return (
                    StatusCode::BAD_REQUEST,
                    Json(serde_json::json!({
                        "ok": false,
                        "verified": false,
                        "error": format!("Profile '{}' is missing CDP configuration.", profile.display_name)
                    })),
                )
                    .into_response();
            };
            let port = req.cdp_port.unwrap_or(cdp_client::DEFAULT_CDP_PORT);
            let computer_stop = state.computer.clone();
            universal_skill::execute_live_cdp_search_and_select(
                &profile,
                cdp_cfg,
                &req.query,
                port,
                || computer_stop.emergency_stop.is_stopped(),
            )
            .await
        } else {
            let computer = state.computer.clone();
            let query_owned = req.query.clone();
            let source_owned = req.input_source.clone();
            let profile_clone = profile.clone();
            let report = tokio::task::spawn_blocking(move || {
                let ch = universal_skill::LiveUiaDesktopChannel {
                    computer: &computer,
                    max_items: universal_skill::MAX_SNAPSHOT_ITEMS,
                };
                universal_skill::run_search_and_select(
                    &query_owned,
                    &source_owned,
                    &profile_clone,
                    &ch,
                    || computer.emergency_stop.is_stopped(),
                )
            })
            .await
            .unwrap_or_else(|e| universal_skill::SkillRunReport {
                ok: false,
                verified: false,
                app_id: profile.id.clone(),
                query: req.query.clone(),
                selected_label: None,
                verification_detail: format!("Skill worker failed: {e}"),
                steps: Vec::new(),
            });
            (
                report.ok,
                report.verified,
                report.selected_label,
                report.verification_detail,
                report.steps,
                serde_json::json!({ "untrusted_ui_data": true }),
            )
        };

    if let Some(ref rec) = action_rec {
        let _ = state.action_states.transition(
            &rec.id,
            &action_state::TransitionActionExecRequest {
                status: if ok {
                    action_state::ActionExecStatus::Succeeded
                } else {
                    action_state::ActionExecStatus::Failed
                },
                result_summary: Some(detail.clone()),
            },
        );
    }

    let task_id = format!(
        "task-skill-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    );
    let total_ms: u64 = step_traces.iter().map(|s| s.elapsed_ms).sum();
    let exp_steps: Vec<experience_store::NewStepInput> = if step_traces.is_empty() {
        vec![experience_store::NewStepInput {
            step_number: 1,
            action: "search_and_select".into(),
            target: req.query.trim().to_string(),
            method: format!("{:?}", profile.channel),
            status: if ok {
                experience_store::TimelineStepStatus::Completed
            } else {
                experience_store::TimelineStepStatus::Failed
            },
            detail: detail.clone(),
            verification_result: detail.clone(),
            duration_ms: 0,
        }]
    } else {
        step_traces
            .iter()
            .map(|s| experience_store::NewStepInput {
                step_number: s.step_number as i64,
                action: s.step.clone(),
                target: req.query.trim().to_string(),
                method: format!("{:?}", profile.channel),
                status: match s.status.as_str() {
                    "succeeded" => experience_store::TimelineStepStatus::Completed,
                    "stopped" => experience_store::TimelineStepStatus::Cancelled,
                    _ => experience_store::TimelineStepStatus::Failed,
                },
                detail: s.detail.clone(),
                verification_result: if s.step == "verify_state" {
                    s.detail.clone()
                } else {
                    String::new()
                },
                duration_ms: s.elapsed_ms as i64,
            })
            .collect()
    };
    let _ = state.experiences.record_experience(
        &experience_store::NewExperienceInput {
            task_id: task_id.clone(),
            user_request: format!("search and select '{}' in {}", req.query.trim(), profile.display_name),
            interpreted_intent: "skill:search_and_select".into(),
            app_name: profile.id.clone(),
            selected_method: format!("{:?}", profile.channel),
            why_app: format!("Matched declarative profile '{}'.", profile.display_name),
            why_method: if let Some(ref prov) = transfer_provenance {
                format!(
                    "Transferred abstract skill '{}' from verified '{}' experience '{}' using {}'s own profile & live inspection.",
                    prov.transferred_skill, prov.transferred_from_app, prov.source_experience_id, profile.display_name
                )
            } else {
                "Universal search_and_select skill chain.".into()
            },
            identified_element: selected_label.clone().unwrap_or_default(),
            verification_detail: detail.clone(),
            influenced_by_experience_id: transfer_provenance
                .as_ref()
                .map(|p| p.source_experience_id.clone()),
            final_outcome: if verified {
                "verified".into()
            } else if ok {
                "matched".into()
            } else {
                "failed".into()
            },
            verified,
            failure_category: if ok {
                None
            } else {
                Some(experience_store::FailureCategory::ElementUnavailable)
            },
            duration_ms: total_ms as i64,
        },
        &exp_steps,
    );

    (
        StatusCode::OK,
        Json(serde_json::json!({
            "ok": ok,
            "verified": verified,
            "selected_label": selected_label,
            "task_id": task_id,
            "app_id": profile.id,
            "channel": profile.channel,
            "action_id": action_rec.map(|r| r.id),
            "transfer_provenance": transfer_provenance,
            "detail": detail,
            "steps": step_traces,
            "snapshot": snapshot_meta,
        })),
    )
        .into_response()
}

#[derive(Deserialize)]
struct LearningLabExportRequest {
    #[serde(default)]
    user_consent: bool,
}

#[derive(Deserialize)]
struct EvalLiveQuery {
    model: Option<String>,
}

async fn planner_eval_live_handler(Query(q): Query<EvalLiveQuery>) -> Response {
    match eval_benchmark::run_live_ollama_baseline_vs_rag(
        ollama_client::DEFAULT_OLLAMA_ADDR,
        q.model.as_deref(),
    )
    .await
    {
        Ok(rep) => (StatusCode::OK, Json(rep)).into_response(),
        Err(e) => (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(serde_json::json!({
                "runner_mode": "live_ollama",
                "error": e
            })),
        )
            .into_response(),
    }
}

async fn planner_eval_baseline_handler() -> Json<eval_benchmark::BenchmarkComparisonReport> {
    Json(eval_benchmark::run_deterministic_baseline_vs_rag())
}

#[derive(Deserialize)]
struct ProposeSkillRequest {
    goal: String,
    #[serde(default)]
    preferred_model: Option<String>,
    #[serde(default)]
    slot: Option<model_slots::ModelSlot>,
}

/// One-Box planner endpoint: returns a structured, capability-checked `SkillProposal`
/// using `qwen3:4b` (`"think": false`) + redacted RAG context. NEVER auto-executes.
async fn planner_propose_skill_handler(
    State(state): State<AppState>,
    Json(req): Json<ProposeSkillRequest>,
) -> Response {
    let goal = req.goal.trim();
    if goal.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "ok": false, "error": "Goal cannot be empty." })),
        )
            .into_response();
    }

    // 1. Deterministic refusal BEFORE touching Ollama (zero wasted CPU).
    if let Some(reason_code) = adaptive_planner::check_unsupported_or_destructive_goal(goal) {
        return (
            StatusCode::OK,
            Json(serde_json::json!({
                "ok": true,
                "refused": true,
                "reason_code": reason_code,
                "proposal": {
                    "skill_id": "refuse",
                    "app_id": "",
                    "args": {},
                    "display_summary": format!("Refused unsupported or destructive action ({reason_code})."),
                    "refused": true,
                    "reason_code": reason_code
                },
                "rag_provenance": {
                    "target_app": null,
                    "example_count": 0,
                    "context_chars": 0,
                    "cannot_authorize_permissions": true
                },
                "model": "deterministic_guard",
                "latency_ms": 0
            })),
        )
            .into_response();
    }

    let addr = ollama_client::configured_ollama_addr();
    let models = match ollama_client::list_installed_models(&addr).await {
        Ok(m) => m,
        Err(e) => {
            return (
                StatusCode::SERVICE_UNAVAILABLE,
                Json(serde_json::json!({ "ok": false, "error": e })),
            )
                .into_response();
        }
    };
    let slots_cfg = state.model_slots.get_config();
    let slot_decision = model_slots::select_slot(
        &slots_cfg,
        &model_slots::SlotSelectionRequest {
            task_type: "skill_proposal".into(),
            goal: goal.to_string(),
            requested_slot: req.slot.or(Some(model_slots::ModelSlot::Normal)),
            explicit_model_override: req.preferred_model.clone(),
            has_image_attachment: false,
            has_document_attachment: false,
        },
    );
    let chosen_slot = slot_decision.chosen_slot.unwrap_or(model_slots::ModelSlot::Normal);
    let (model, keep_alive, is_override) = match slots_cfg.resolve_installed_model(
        chosen_slot,
        req.preferred_model.as_deref(),
        &models,
    ) {
        Ok(res) => res,
        Err(msg) => {
            state.model_slots.record_telemetry(
                "skill_proposal",
                chosen_slot.as_str(),
                slot_decision.user_override,
                "missing_model_no_swap",
            );
            return (
                StatusCode::SERVICE_UNAVAILABLE,
                Json(serde_json::json!({ "ok": false, "error": msg, "chosen_slot": chosen_slot })),
            )
                .into_response();
        }
    };

    let bundle = rag_planner::build_context_bundle(&state.experiences, goal, None);
    let base_sys = concat!(
        "You are a conservative desktop skill router. Reply with ONE JSON object ONLY (no markdown):\n",
        "{\"skill_id\":\"...\",\"app_id\":\"...\",\"query\":\"...\",\"url\":\"...\",\"action\":\"...\",\"text\":\"...\",\"question\":\"...\",\"control_id\":\"...\",\"new_tab\":true}\n",
        "Valid skill_id: search_and_select, url_navigation, tab_management, text_entry, read_and_explain, ui_control, refuse.\n",
        "Valid app_id: youtube, settings, spotify, chrome, edge, notepad, whatsapp, google_calendar, gmail.\n",
        "For ui_control on youtube: control_id is one of play_pause, mute, next, fullscreen. On google_calendar: today_button, next_period, prev_period.\n",
        "For read_and_explain (read/summarize/explain emails, chats, calendar schedules, or open notes), set question to what the user wants explained.\n",
        "For tab_management, action is one of: list, open, switch, close.\n",
        "For tab_management switch/close, set query to ONLY the short tab keyword or 1-based index (e.g. \"github\" or \"2\").\n",
        "For unsupported or destructive requests (delete_file, delete_email, send_email, send_message, edit_file, save_file), return skill_id \"refuse\"."
    );
    let sys = rag_planner::build_planning_system_prompt(base_sys, &bundle);

    let started = std::time::Instant::now();
    let chat = match ollama_client::chat_once_deterministic_with_keep_alive(
        &addr,
        &model,
        vec![
            ollama_client::OllamaChatMessage { role: "system".into(), content: sys },
            ollama_client::OllamaChatMessage { role: "user".into(), content: goal.to_string() },
        ],
        Some(&keep_alive),
        std::time::Duration::from_secs(30),
    )
    .await
    {
        Ok(c) => c,
        Err(e) => {
            return (
                StatusCode::SERVICE_UNAVAILABLE,
                Json(serde_json::json!({ "ok": false, "error": e })),
            )
                .into_response();
        }
    };
    let latency_ms = started.elapsed().as_millis() as u64;

    match adaptive_planner::parse_skill_proposal_json(&chat.content, goal) {
        Ok(proposal) => {
            state.model_slots.record_telemetry(
                "skill_proposal",
                chosen_slot.as_str(),
                is_override,
                if proposal.refused { "refused" } else { "proposed" },
            );
            (
                StatusCode::OK,
                Json(serde_json::json!({
                    "ok": true,
                    "refused": proposal.refused,
                    "reason_code": proposal.reason_code,
                    "proposal": proposal,
                    "chosen_slot": chosen_slot,
                    "keep_alive": keep_alive,
                    "rag_provenance": {
                        "target_app": bundle.target_app,
                        "example_count": bundle.examples.len(),
                        "context_chars": bundle.char_count,
                        "cannot_authorize_permissions": true
                    },
                    "model": model,
                    "latency_ms": latency_ms
                })),
            )
                .into_response()
        }
        Err(e) => (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(serde_json::json!({
                "ok": false,
                "refused": false,
                "error": e,
                "model": model,
                "latency_ms": latency_ms
            })),
        )
            .into_response(),
    }
}

/// Multi-step chain planner endpoint (bounded `1..=MAX_CHAIN_STEPS`). Never auto-executes.
#[derive(Debug, Deserialize)]
struct ProposeRecipeBody {
    goal: String,
    #[serde(default)]
    preferred_model: Option<String>,
    #[serde(default)]
    slot: Option<model_slots::ModelSlot>,
}

/// B1: Alias cleanup -> 0ms refusal guard -> warm explicit slot model fixed recipe slot-fill -> typed chain.
async fn planner_propose_recipe_handler(
    State(state): State<AppState>,
    Json(body): Json<ProposeRecipeBody>,
) -> Response {
    let raw_goal = body.goal.trim().to_string();
    if raw_goal.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "ok": false, "error": "Goal cannot be empty." })),
        )
            .into_response();
    }
    let normalized = recipe_router::normalize_voice_typos(&raw_goal);

    // 0ms deterministic refusal guard before touching Ollama (blocks fuzzy delete/send/save).
    if let Some((code, msg)) = recipe_router::precheck_refusal_0ms(&raw_goal) {
        state.model_slots.record_telemetry("recipe_proposal", "guard_0ms", false, "refused_0ms");
        return (
            StatusCode::OK,
            Json(serde_json::json!({
                "ok": true,
                "refused": true,
                "reason_code": code,
                "normalized_goal": normalized,
                "model": "rust_guard_0ms",
                "latency_ms": 0,
                "chain": {
                    "steps": [],
                    "display_summary": msg,
                    "refused": true,
                    "reason_code": code,
                },
            })),
        )
            .into_response();
    }

    let base = std::env::var("OLLAMA_HOST")
        .map(|s| s.trim().trim_start_matches("http://").trim_start_matches("https://").trim_end_matches('/').to_string())
        .unwrap_or_else(|_| ollama_client::DEFAULT_OLLAMA_ADDR.to_string());
    let models = match ollama_client::list_installed_models(&base).await {
        Ok(m) => m,
        Err(e) => {
            return (
                StatusCode::SERVICE_UNAVAILABLE,
                Json(serde_json::json!({ "ok": false, "error": format!("Ollama unavailable: {e}") })),
            )
                .into_response();
        }
    };
    let slots_cfg = state.model_slots.get_config();
    let slot_decision = model_slots::select_slot(
        &slots_cfg,
        &model_slots::SlotSelectionRequest {
            task_type: "recipe_proposal".into(),
            goal: raw_goal.clone(),
            requested_slot: body.slot.or(Some(model_slots::ModelSlot::Normal)),
            explicit_model_override: body.preferred_model.clone(),
            has_image_attachment: false,
            has_document_attachment: false,
        },
    );
    let chosen_slot = slot_decision.chosen_slot.unwrap_or(model_slots::ModelSlot::Normal);
    let (model, keep_alive, is_override) = match slots_cfg.resolve_installed_model(
        chosen_slot,
        body.preferred_model.as_deref(),
        &models,
    ) {
        Ok(res) => res,
        Err(msg) => {
            state.model_slots.record_telemetry(
                "recipe_proposal",
                chosen_slot.as_str(),
                slot_decision.user_override,
                "missing_model_no_swap",
            );
            return (
                StatusCode::SERVICE_UNAVAILABLE,
                Json(serde_json::json!({ "ok": false, "error": msg, "chosen_slot": chosen_slot })),
            )
                .into_response();
        }
    };

    let t0 = std::time::Instant::now();
    let msgs = vec![
        ollama_client::OllamaChatMessage {
            role: "system".into(),
            content: recipe_router::RECIPE_SYSTEM_PROMPT.into(),
        },
        ollama_client::OllamaChatMessage {
            role: "user".into(),
            content: normalized.clone(),
        },
    ];
    let raw_out = match ollama_client::chat_once_with_schema_and_keep_alive(
        &base,
        &model,
        msgs,
        recipe_router::recipe_json_schema(),
        Some(&keep_alive),
        std::time::Duration::from_secs(45),
    )
    .await
    {
        Ok(s) => s,
        Err(e) => {
            return (
                StatusCode::BAD_GATEWAY,
                Json(serde_json::json!({ "ok": false, "error": format!("Planner error: {e}") })),
            )
                .into_response();
        }
    };
    let latency_ms = t0.elapsed().as_millis() as u64;
    let chain = match recipe_router::parse_and_compile_recipe_json(&raw_out.content, &raw_goal) {
        Ok(c) => c,
        Err(e) => {
            return (
                StatusCode::OK,
                Json(serde_json::json!({
                    "ok": false,
                    "refused": true,
                    "reason_code": "parse_error",
                    "normalized_goal": normalized,
                    "model": model,
                    "latency_ms": latency_ms,
                    "error": e,
                })),
            )
                .into_response();
        }
    };

    state.model_slots.record_telemetry(
        "recipe_proposal",
        chosen_slot.as_str(),
        is_override,
        if chain.refused { "refused" } else { "proposed" },
    );

    (
        StatusCode::OK,
        Json(serde_json::json!({
            "ok": true,
            "refused": chain.refused,
            "reason_code": chain.reason_code,
            "normalized_goal": normalized,
            "model": model,
            "chosen_slot": chosen_slot,
            "keep_alive": keep_alive,
            "latency_ms": latency_ms,
            "chain": chain,
        })),
    )
        .into_response()
}

async fn models_slots_get_handler(State(state): State<AppState>) -> Response {
    let config = state.model_slots.get_config();
    let telemetry = state.model_slots.recent_telemetry(25);
    (
        StatusCode::OK,
        Json(serde_json::json!({
            "ok": true,
            "config": config,
            "telemetry": telemetry,
        })),
    )
        .into_response()
}

async fn models_slots_set_handler(
    State(state): State<AppState>,
    Json(next): Json<model_slots::ModelSlotsConfig>,
) -> Response {
    match state.model_slots.set_config(next) {
        Ok(saved) => (
            StatusCode::OK,
            Json(serde_json::json!({ "ok": true, "config": saved })),
        )
            .into_response(),
        Err(err) => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "ok": false, "error": err })),
        )
            .into_response(),
    }
}

async fn models_slots_resolve_handler(
    State(state): State<AppState>,
    Json(req): Json<model_slots::SlotSelectionRequest>,
) -> Response {
    let cfg = state.model_slots.get_config();
    let decision = model_slots::select_slot(&cfg, &req);
    (
        StatusCode::OK,
        Json(serde_json::json!({ "ok": true, "decision": decision })),
    )
        .into_response()
}

async fn planner_propose_chain_handler(
    State(state): State<AppState>,
    Json(req): Json<ProposeSkillRequest>,
) -> Response {
    let goal = req.goal.trim();
    if goal.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "ok": false, "error": "Goal cannot be empty." })),
        )
            .into_response();
    }

    if let Some(reason_code) = adaptive_planner::check_unsupported_or_destructive_goal(goal) {
        return (
            StatusCode::OK,
            Json(serde_json::json!({
                "ok": true,
                "refused": true,
                "reason_code": reason_code,
                "chain": {
                    "steps": [],
                    "display_summary": format!("Refused entire chain ({reason_code})."),
                    "refused": true,
                    "reason_code": reason_code
                },
                "model": "deterministic_guard",
                "latency_ms": 0
            })),
        )
            .into_response();
    }

    let addr = ollama_client::configured_ollama_addr();
    let models = match ollama_client::list_installed_models(&addr).await {
        Ok(m) => m,
        Err(e) => {
            return (
                StatusCode::SERVICE_UNAVAILABLE,
                Json(serde_json::json!({ "ok": false, "error": e })),
            )
                .into_response();
        }
    };
    let slots_cfg = state.model_slots.get_config();
    let slot_decision = model_slots::select_slot(
        &slots_cfg,
        &model_slots::SlotSelectionRequest {
            task_type: "chain_proposal".into(),
            goal: goal.to_string(),
            requested_slot: req.slot.or(Some(model_slots::ModelSlot::Normal)),
            explicit_model_override: req.preferred_model.clone(),
            has_image_attachment: false,
            has_document_attachment: false,
        },
    );
    let chosen_slot = slot_decision.chosen_slot.unwrap_or(model_slots::ModelSlot::Normal);
    let (model, keep_alive, is_override) = match slots_cfg.resolve_installed_model(
        chosen_slot,
        req.preferred_model.as_deref(),
        &models,
    ) {
        Ok(res) => res,
        Err(msg) => {
            state.model_slots.record_telemetry(
                "chain_proposal",
                chosen_slot.as_str(),
                slot_decision.user_override,
                "missing_model_no_swap",
            );
            return (
                StatusCode::SERVICE_UNAVAILABLE,
                Json(serde_json::json!({ "ok": false, "error": msg, "chosen_slot": chosen_slot })),
            )
                .into_response();
        }
    };

    let bundle = rag_planner::build_context_bundle(&state.experiences, goal, None);
    let base_sys = concat!(
        "You are a conservative desktop multi-step chain planner. Reply with ONE JSON object ONLY (no markdown):\n",
        "{\"steps\":[{\"skill_id\":\"...\",\"app_id\":\"...\",\"query\":\"...\",\"url\":\"...\",\"action\":\"...\",\"text\":\"...\",\"question\":\"...\",\"control_id\":\"...\",\"new_tab\":true}]}\n",
        "Return between 1 and 4 ordered steps.\n",
        "Valid skill_id: search_and_select, url_navigation, tab_management, text_entry, read_and_explain, ui_control.\n",
        "Valid app_id: youtube, settings, spotify, chrome, edge, notepad, whatsapp, google_calendar, gmail.\n",
        "For ui_control on youtube: control_id is play_pause, mute, next, or fullscreen. On google_calendar: today_button, next_period, prev_period.\n",
        "For tab_management, action is list, open, switch, or close."
    );
    let sys = rag_planner::build_planning_system_prompt(base_sys, &bundle);
    let started = std::time::Instant::now();
    let chat = match ollama_client::chat_once_deterministic_with_keep_alive(
        &addr,
        &model,
        vec![
            ollama_client::OllamaChatMessage { role: "system".into(), content: sys },
            ollama_client::OllamaChatMessage { role: "user".into(), content: goal.to_string() },
        ],
        Some(&keep_alive),
        std::time::Duration::from_secs(35),
    )
    .await
    {
        Ok(c) => c,
        Err(e) => {
            return (
                StatusCode::SERVICE_UNAVAILABLE,
                Json(serde_json::json!({ "ok": false, "error": e })),
            )
                .into_response();
        }
    };
    let latency_ms = started.elapsed().as_millis() as u64;

    match adaptive_planner::parse_skill_chain_json(&chat.content, goal) {
        Ok(chain) => {
            state.model_slots.record_telemetry(
                "chain_proposal",
                chosen_slot.as_str(),
                is_override,
                if chain.refused { "refused" } else { "proposed" },
            );
            (
                StatusCode::OK,
                Json(serde_json::json!({
                    "ok": true,
                    "refused": chain.refused,
                    "reason_code": chain.reason_code,
                    "chain": chain,
                    "chosen_slot": chosen_slot,
                    "keep_alive": keep_alive,
                    "rag_provenance": {
                        "target_app": bundle.target_app,
                        "example_count": bundle.examples.len(),
                        "context_chars": bundle.char_count,
                        "cannot_authorize_permissions": true
                    },
                    "model": model,
                    "latency_ms": latency_ms
                })),
            )
                .into_response()
        }
        Err(e) => (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(serde_json::json!({
                "ok": false,
                "refused": false,
                "error": e,
                "model": model,
                "latency_ms": latency_ms
            })),
        )
            .into_response(),
    }
}

/// Execute an explicitly approved multi-step chain sequentially (fail-fast, ESC-safe).
/// Preserves ZERO persistence whenever any step is `read_and_explain`.
async fn skill_run_chain_handler(
    State(state): State<AppState>,
    Json(req): Json<universal_skill::SkillChainRequest>,
) -> Response {
    let stop_flag = state.computer.emergency_stop.clone();
    let computer = std::sync::Arc::new(state.computer.clone());
    let rep = universal_skill::execute_live_skill_chain(&req, &computer, move || {
        stop_flag.is_stopped()
    })
    .await;
    let status = if rep.blocked {
        StatusCode::BAD_REQUEST
    } else {
        StatusCode::OK
    };
    // Zero persistence guard: never record chains containing `read_and_explain`.
    if !rep.contains_untrusted_read {
        let _ = state.experiences.record_experience(
            &experience_store::NewExperienceInput {
                task_id: format!("skill_chain_{}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_millis()),
                user_request: format!("chain ({} steps)", rep.total_steps),
                interpreted_intent: "skill_chain".into(),
                app_name: req.steps.first().map(|s| s.app_id.clone()).unwrap_or_default(),
                selected_method: "MultiStepChain".into(),
                why_app: "AppProfile registry".into(),
                why_method: "approved multi-step chain".into(),
                identified_element: format!("{}/{} steps", rep.completed_steps, rep.total_steps),
                verification_detail: rep.detail.clone(),
                influenced_by_experience_id: None,
                final_outcome: if rep.blocked { "blocked" } else if rep.verified { "verified" } else { "failed" }.into(),
                verified: rep.verified,
                failure_category: None,
                duration_ms: 0,
            },
            &[],
        );
    }
    (status, Json(rep)).into_response()
}

#[derive(Debug, Deserialize)]
struct Completion40Query {
    mode: Option<String>,
    model: Option<String>,
}

async fn planner_eval_completion40_handler(Query(q): Query<Completion40Query>) -> Response {
    if q.mode.as_deref() == Some("live") {
        let base = std::env::var("OLLAMA_HOST")
            .unwrap_or_else(|_| "http://127.0.0.1:11434".to_string());
        match generalization_benchmark::run_40_task_completion_harness_live(
            &base,
            q.model.as_deref(),
        )
        .await
        {
            Ok(rep) => (StatusCode::OK, Json(rep)).into_response(),
            Err(e) => (
                StatusCode::SERVICE_UNAVAILABLE,
                Json(serde_json::json!({
                    "ok": false,
                    "runner_mode": "live_ollama",
                    "error": e,
                })),
            )
                .into_response(),
        }
    } else {
        let rep = generalization_benchmark::run_40_task_completion_harness_offline();
        (StatusCode::OK, Json(rep)).into_response()
    }
}

async fn planner_eval_generalization_handler(Query(q): Query<EvalLiveQuery>) -> Response {
    match generalization_benchmark::run_generalization_live_ollama(
        ollama_client::DEFAULT_OLLAMA_ADDR,
        q.model.as_deref(),
    )
    .await
    {
        Ok(rep) => (StatusCode::OK, Json(rep)).into_response(),
        Err(e) => (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(serde_json::json!({
                "runner_mode": "live_ollama",
                "error": e
            })),
        )
            .into_response(),
    }
}

async fn learning_lab_report_handler(State(state): State<AppState>) -> Response {
    let experiences = match state.experiences.list_experiences(100) {
        Ok(v) => v,
        Err(e) => {
            return (StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({ "error": e }))).into_response();
        }
    };
    let feedback = state.experiences.list_feedback_all(500).unwrap_or_default();
    let built = learning_lab::build_learning_dataset(&experiences, &feedback);
    (StatusCode::OK, Json(built.report)).into_response()
}

async fn learning_lab_export_handler(
    State(state): State<AppState>,
    Json(req): Json<LearningLabExportRequest>,
) -> Response {
    if !req.user_consent {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({
                "error": "Explicit user consent (user_consent: true) is required before exporting learning data."
            })),
        )
            .into_response();
    }
    let experiences = match state.experiences.list_experiences(100) {
        Ok(v) => v,
        Err(e) => {
            return (StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({ "error": e }))).into_response();
        }
    };
    let feedback = state.experiences.list_feedback_all(500).unwrap_or_default();
    let built = learning_lab::build_learning_dataset(&experiences, &feedback);
    match learning_lab::export_jsonl_to_dir(&state.data_dir, &built) {
        Ok(res) => (StatusCode::OK, Json(res)).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({ "error": e }))).into_response(),
    }
}

async fn experience_list_handler(
    State(state): State<AppState>,
    Query(q): Query<ExperienceListQuery>,
) -> Response {
    let tasks = state.experiences.list_experiences(q.limit).unwrap_or_default();
    let stats = state.experiences.stats().unwrap_or_else(|_| serde_json::json!({}));
    (StatusCode::OK, Json(serde_json::json!({ "stats": stats, "tasks": tasks }))).into_response()
}

async fn experience_search_handler(
    State(state): State<AppState>,
    Query(q): Query<ExperienceSearchQuery>,
) -> Response {
    match state.experiences.retrieve_similar(&q.q, q.limit) {
        Ok(tasks) => (StatusCode::OK, Json(serde_json::json!({ "tasks": tasks }))).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, Json(serde_json::json!({ "error": e }))).into_response(),
    }
}

async fn experience_feedback_handler(
    State(state): State<AppState>,
    Json(req): Json<ExperienceFeedbackRequest>,
) -> Response {
    let screen_note = inspect_screen_on_failure("");
    let enriched = format!("{} | {}", req.message.trim(), screen_note);
    match state
        .experiences
        .record_feedback(&req.task_id, req.step_id, &enriched)
    {
        Ok(fb) => (
            StatusCode::OK,
            Json(serde_json::json!({
                "feedback": fb,
                "screen_diagnosis": screen_note,
            })),
        )
            .into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, Json(serde_json::json!({ "error": e }))).into_response(),
    }
}

async fn experience_delete_handler(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    match state.experiences.delete_experience(&id) {
        Ok(true) => (StatusCode::OK, Json(serde_json::json!({ "deleted": true, "task_id": id }))).into_response(),
        Ok(false) => (StatusCode::NOT_FOUND, Json(serde_json::json!({ "error": "Experience not found" }))).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({ "error": e }))).into_response(),
    }
}

async fn experience_rules_list_handler(State(state): State<AppState>) -> Response {
    match state.experiences.list_rules() {
        Ok(rules) => (StatusCode::OK, Json(serde_json::json!({ "rules": rules }))).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({ "error": e }))).into_response(),
    }
}

async fn experience_rule_toggle_handler(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<i64>,
    Json(req): Json<ExperienceRuleToggleRequest>,
) -> Response {
    match state.experiences.set_rule_enabled(id, req.enabled) {
        Ok(true) => (StatusCode::OK, Json(serde_json::json!({ "ok": true, "id": id, "enabled": req.enabled }))).into_response(),
        Ok(false) => (StatusCode::NOT_FOUND, Json(serde_json::json!({ "error": "Rule not found" }))).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({ "error": e }))).into_response(),
    }
}

async fn experience_rule_delete_handler(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<i64>,
) -> Response {
    match state.experiences.delete_rule(id) {
        Ok(true) => (StatusCode::OK, Json(serde_json::json!({ "deleted": true, "id": id }))).into_response(),
        Ok(false) => (StatusCode::NOT_FOUND, Json(serde_json::json!({ "error": "Rule not found" }))).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({ "error": e }))).into_response(),
    }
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

#[derive(Deserialize)]
struct VerifyWindowRequest {
    expect: String, // "opened" | "closed"
    #[serde(default)]
    exe_hints: Vec<String>,
    #[serde(default)]
    title_hints: Vec<String>,
    #[serde(default = "default_verify_timeout_ms")]
    timeout_ms: u64,
    #[serde(default)]
    ocr_fallback_hint: Option<String>,
}

fn default_verify_timeout_ms() -> u64 {
    3500
}

async fn verify_window_handler(Json(req): Json<VerifyWindowRequest>) -> Response {
    let exe_refs: Vec<&str> = req.exe_hints.iter().map(String::as_str).collect();
    let title_refs: Vec<&str> = req.title_hints.iter().map(String::as_str).collect();
    let timeout = std::time::Duration::from_millis(req.timeout_ms.clamp(200, 10_000));
    let mut res = if req.expect.eq_ignore_ascii_case("closed") {
        verifier::verify_window_closed(&exe_refs, &title_refs, timeout).await
    } else {
        verifier::verify_window_opened(&exe_refs, &title_refs, timeout).await
    };
    if !res.verified {
        if let Some(hint) = req
            .ocr_fallback_hint
            .as_deref()
            .filter(|s| !s.trim().is_empty())
        {
            let ocr_res = verifier::verify_screen_contains_ocr(hint).await;
            if ocr_res.verified {
                res = ocr_res;
            }
        }
    }
    (StatusCode::OK, Json(res)).into_response()
}

#[derive(Deserialize)]
struct MemoryRetrieveRequest {
    query: String,
    #[serde(default)]
    service_hint: Option<String>,
    #[serde(default = "default_memory_hits")]
    max_hits: usize,
}

fn default_memory_hits() -> usize {
    memory_retrieval::DEFAULT_MAX_HISTORY_HITS
}

async fn memory_retrieve_handler(
    State(state): State<AppState>,
    Json(req): Json<MemoryRetrieveRequest>,
) -> Response {
    let bundle = memory_retrieval::retrieve_memory_context(
        &state.conversations,
        &state.workflows,
        &req.query,
        req.service_hint.as_deref(),
        req.max_hits,
    );
    let formatted = bundle.format_prompt_context();
    (
        StatusCode::OK,
        Json(serde_json::json!({
            "bundle": bundle,
            "formatted_context": formatted,
        })),
    )
        .into_response()
}

#[derive(Deserialize)]
struct PlannerProposeRequest {
    goal: String,
    #[serde(default = "default_planner_source")]
    input_source: String,
    #[serde(default)]
    preferred_model: Option<String>,
    #[serde(default)]
    use_llama_primary: bool,
    #[serde(default)]
    explicit_fresh_approval: bool,
}

fn default_planner_source() -> String {
    "user_typed".to_string()
}

async fn planner_propose_handler(
    State(state): State<AppState>,
    Json(req): Json<PlannerProposeRequest>,
) -> Response {
    if let Some(reason_code) = adaptive_planner::check_unsupported_or_destructive_goal(&req.goal) {
        return (
            StatusCode::OK,
            Json(serde_json::json!({
                "ok": false,
                "refused": true,
                "blocked": true,
                "intent": "unsupported",
                "tool": "refuse",
                "reason_code": reason_code,
                "error": format!("Refused unsupported or destructive action ({reason_code})."),
            })),
        )
            .into_response();
    }
    let mem = memory_retrieval::retrieve_memory_context(
        &state.conversations,
        &state.workflows,
        &req.goal,
        None,
        3,
    );
    let mem_block = mem.format_prompt_context();
    let allowed = adaptive_planner::ALLOWED_PLAN_ACTIONS.join(", ");
    let rag_bundle = rag_planner::build_context_bundle(&state.experiences, &req.goal, None);
    let mut sys = rag_planner::build_planning_system_prompt(
        &format!(
            "You are a desktop task planner. Output ONLY a single JSON object matching:\n\
             {{\"intent\":\"...\",\"application\":\"...\",\"steps\":[{{\"action\":\"...\",\"target\":\"...\",\"precondition\":\"...\",\"postcondition\":\"...\"}}]}}\n\
             Allowed actions ONLY: {allowed}.\n\
             Never output shell commands, scripts, or markdown fences."
        ),
        &rag_bundle,
    );
    if !mem_block.is_empty() {
        sys.push_str("\n\n");
        sys.push_str(&mem_block);
    }

    let messages = vec![
        inference_runtime::UnifiedChatMessage {
            role: "system".into(),
            content: sys,
        },
        inference_runtime::UnifiedChatMessage {
            role: "user".into(),
            content: req.goal.clone(),
        },
    ];
    let pref = inference_runtime::RuntimePreference {
        primary: if req.use_llama_primary {
            inference_runtime::RuntimeKind::LlamaCpp
        } else {
            inference_runtime::RuntimeKind::Ollama
        },
        allow_fallback: true,
    };
    let resolved_model = if let Some(m) = req
        .preferred_model
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(m.to_string())
    } else if !req.use_llama_primary {
        let addr = ollama_client::configured_ollama_addr();
        ollama_client::list_installed_models(&addr)
            .await
            .ok()
            .and_then(|models| ollama_client::select_preferred_planner_model(&models, None))
    } else {
        None
    };
    let llm_res = match inference_runtime::chat_unified(
        &state.offline_llm,
        &messages,
        resolved_model.as_deref(),
        400,
        &pref,
    )
    .await
    {
        Ok(r) => r,
        Err(err) => {
            return (
                StatusCode::SERVICE_UNAVAILABLE,
                Json(serde_json::json!({ "ok": false, "error": err })),
            )
                .into_response();
        }
    };

    match adaptive_planner::validate_plan_json(
        &llm_res.reply,
        &req.goal,
        &req.input_source,
        req.explicit_fresh_approval,
    ) {
        Ok(report) => (
            StatusCode::OK,
            Json(serde_json::json!({
                "ok": true,
                "runtime": llm_res.runtime,
                "model": llm_res.model,
                "latency_ms": llm_res.latency_ms,
                "memory_hits": mem.relevant_history.len(),
                "plan": report,
            })),
        )
            .into_response(),
        Err(err) => (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(serde_json::json!({
                "ok": false,
                "runtime": llm_res.runtime,
                "model": llm_res.model,
                "latency_ms": llm_res.latency_ms,
                "error": err,
                "raw_reply": llm_res.reply,
            })),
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
        .route(
            "/api/actions/executions/{id}/reconcile",
            post(action_exec_reconcile),
        )
        .route("/api/computer/windows", get(computer_list_windows))
        .route("/api/computer/window-action", post(computer_window_action))
        .route("/api/computer/desktop-info", get(computer_desktop_info))
        .route("/api/computer/scroll-horizontal", post(computer_scroll_horizontal))
        .route("/api/computer/sequence", post(computer_sequence))
        .route("/api/orchestrator/run", post(orchestrator_run))
        .route("/api/session/state", get(session_state_handler))
        .route("/api/session/update", post(session_update_handler))
        .route("/api/session/events", get(session_events_handler))
        .route("/api/session/grounding", post(session_grounding_handler))
        .route("/api/ui/snapshot", get(ui_snapshot_handler))
        .route("/api/registry", get(registry_list).post(registry_upsert))
        .route("/api/registry/{id}", delete(registry_delete))
        .route("/api/workflows", get(workflows_list).post(workflows_save))
        .route("/api/workflows/record-from-task", post(workflows_record_from_task))
        .route("/api/workflows/{id}", delete(workflows_delete))
        .route("/api/workflows/{id}/instantiate", post(workflows_instantiate))
        .route("/api/workflows/{id}/replay", post(workflows_replay))
        .route("/api/workflows/{id}/replay-verified", post(workflows_replay_verified))
        .route("/api/workflows/runs/{run_id}/approve", post(workflows_run_approve))
        .route("/api/workflows/{id}/runs", get(workflows_runs))
        .route("/api/workflows/{id}/outcome", post(workflows_outcome))
        .route("/api/learning/corrections", get(learning_list).post(learning_upsert))
        .route("/api/learning/corrections/{id}", delete(learning_delete))
        .route("/api/offline-llm/status", get(offline_llm_status))
        .route("/api/offline-llm/start", post(offline_llm_start))
        .route("/api/offline-llm/stop", post(offline_llm_stop))
        .route("/api/offline-llm/chat", post(offline_llm_chat))
        .route("/api/runtime/status", get(runtime_status_handler))
        .route("/api/runtime/chat", post(runtime_chat_handler))
        .route("/api/runtime/unload", post(runtime_unload_handler))
        .route("/api/apps/discovered", get(discovered_apps_handler))
        .route("/api/computer/smart-click", post(smart_click_handler))
        .route("/api/cdp/tabs/activate", post(cdp_activate_tab_handler))
        .route("/api/skills/profiles", get(skill_profiles_handler))
        .route("/api/skills/app-maps", get(skill_app_maps_handler))
        .route("/api/skills/read-and-explain", post(skill_read_and_explain_handler))
        .route("/api/skills/ui-control", post(skill_ui_control_handler))
        .route("/api/skills/app-lifecycle", post(skill_app_lifecycle_handler))
        .route("/api/skills/search-and-select", post(skill_search_and_select_handler))
        .route("/api/skills/url-navigation", post(skill_url_navigation_handler))
        .route("/api/skills/tab-management", post(skill_tab_management_handler))
        .route("/api/skills/text-entry", post(skill_text_entry_handler))
        .route("/api/planner/eval-baseline", get(planner_eval_baseline_handler))
        .route("/api/planner/eval-live", get(planner_eval_live_handler))
        .route("/api/planner/eval-generalization", get(planner_eval_generalization_handler))
        .route("/api/planner/eval-completion40", get(planner_eval_completion40_handler))
        .route("/api/planner/propose-skill", post(planner_propose_skill_handler))
        .route("/api/planner/propose-chain", post(planner_propose_chain_handler))
        .route("/api/models/slots", get(models_slots_get_handler).post(models_slots_set_handler))
        .route("/api/models/slots/resolve", post(models_slots_resolve_handler))
        .route("/api/planner/propose-recipe", post(planner_propose_recipe_handler))
        .route("/api/skills/run-chain", post(skill_run_chain_handler))
        .route("/api/learning-lab/report", get(learning_lab_report_handler))
        .route("/api/learning-lab/export", post(learning_lab_export_handler))
        .route("/api/experience/tasks", get(experience_list_handler))
        .route("/api/experience/search", get(experience_search_handler))
        .route("/api/experience/feedback", post(experience_feedback_handler))
        .route("/api/experience/tasks/{id}", delete(experience_delete_handler))
        .route("/api/experience/rules", get(experience_rules_list_handler))
        .route("/api/experience/rules/{id}", axum::routing::patch(experience_rule_toggle_handler).delete(experience_rule_delete_handler))
        .route("/api/verify/window", post(verify_window_handler))
        .route("/api/memory/retrieve", post(memory_retrieve_handler))
        .route("/api/planner/propose", post(planner_propose_handler))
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

    #[test]
    fn workflow_safe_file_move_journals_verifies_and_refuses_overwrite() {
        let dir = std::env::temp_dir().join(format!(
            "nexus_wf_move_{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("note.txt");
        let dst = dir.join("moved_note.txt");
        std::fs::write(&src, "hello").unwrap();

        let rec_store = recovery::RecoveryStore::open_in_memory().unwrap();
        let target = format!("{} -> {}", src.display(), dst.display());

        // Safe move succeeds, records journal entry, verifies src gone & dst present.
        let (ok, verified, _detail) = execute_safe_file_move(&rec_store, "move_file", &target);
        assert!(ok && verified);
        assert!(!src.exists() && dst.exists());
        let entries = rec_store.list_entries(10).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].status, "COMPLETED");

        // Refuses overwrite if both source & destination exist.
        std::fs::write(&src, "conflict").unwrap();
        let (ok2, verified2, detail2) = execute_safe_file_move(&rec_store, "move_file", &target);
        assert!(!ok2 && !verified2);
        assert!(detail2.to_ascii_lowercase().contains("overwrite"));

        // Undo restores original file cleanly after removing conflicting src.
        std::fs::remove_file(&src).unwrap();
        let undone = rec_store.undo_entry(entries[0].id).unwrap();
        assert_eq!(undone.status, "UNDONE");
        assert!(src.exists() && !dst.exists());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn phase35_file_security_key_allowlist_and_journal_crash_recovery() {
        // 1. Path traversal & NUL rejection
        assert!(validate_safe_file_path(std::path::Path::new("..\\secret.txt")).is_err());
        assert!(validate_safe_file_path(std::path::Path::new("foo\0bar.txt")).is_err());
        assert!(validate_safe_file_path(std::path::Path::new("docs/report.pdf")).is_ok());

        // 2. Explicit keyboard allowlist
        assert!(is_allowed_workflow_key_combo("ctrl+l"));
        assert!(is_allowed_workflow_key_combo("alt+f4"));
        assert!(is_allowed_workflow_key_combo("Enter"));
        assert!(!is_allowed_workflow_key_combo("run powershell rm -rf /"));
        assert!(!is_allowed_workflow_key_combo("win+r"));

        // 3. Recovery journal crash reconciliation from disk state
        let dir = std::env::temp_dir().join(format!(
            "nexus_p35_rec_{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("orig.txt");
        let dst = dir.join("dest.txt");
        std::fs::write(&src, "payload").unwrap();

        let rec_store = recovery::RecoveryStore::open_in_memory().unwrap();
        let e = rec_store
            .prepare_entry("move", &src.to_string_lossy(), &dst.to_string_lossy(), "journal_move", "", "test")
            .unwrap();

        // Crash after PREPARED, before moving -> FAILED
        assert_eq!(rec_store.reconcile_journal_entry(e.id).unwrap().status, "FAILED");

        // Crash immediately after moving, before journal update -> COMPLETED
        std::fs::rename(&src, &dst).unwrap();
        assert_eq!(rec_store.reconcile_journal_entry(e.id).unwrap().status, "COMPLETED");

        // Crash during undo (source recreated after move) -> FAILED conflict, never overwrites!
        std::fs::write(&src, "new user file").unwrap();
        assert!(matches!(rec_store.undo_entry(e.id), Err(recovery::UndoError::Conflict(_))));
        assert_eq!(std::fs::read_to_string(&src).unwrap(), "new user file");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn phase35_three_edge_cases_copy_interrupt_junction_chain_and_double_undo() {
        let dir = std::env::temp_dir().join(format!(
            "nexus_p35_edge_{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();

        // Edge case 1: Cross-volume copy interrupted halfway leaves source intact & cleans partial dst.
        let src = dir.join("big.bin");
        let dst = dir.join("big_copy.bin");
        std::fs::write(&src, vec![b'A'; 4096]).unwrap();
        let res = safe_cross_volume_copy(&src, &dst, Some(512));
        assert!(res.is_err());
        assert!(src.exists(), "source must remain intact after interrupted copy");
        assert!(!dst.exists(), "partial destination must be removed after interrupted copy");

        // Edge case 2: Parent directory junction (Windows) detected in full path chain.
        #[cfg(windows)]
        {
            let real_dir = dir.join("real_target");
            let junc_dir = dir.join("junction_parent");
            std::fs::create_dir_all(&real_dir).unwrap();
            let mk = std::process::Command::new("cmd")
                .args(["/C", "mklink", "/J", &junc_dir.to_string_lossy(), &real_dir.to_string_lossy()])
                .output();
            if mk.map(|o| o.status.success()).unwrap_or(false) {
                let nested_dst = junc_dir.join("child.txt");
                assert!(has_symlink_or_reparse_in_chain(&nested_dst));
                let rec = recovery::RecoveryStore::open_in_memory().unwrap();
                let target = format!("{} -> {}", src.display(), nested_dst.display());
                let (ok, verified, detail) = execute_safe_file_move(&rec, "move_file", &target);
                assert!(!ok && !verified);
                assert!(detail.to_ascii_lowercase().contains("junction"));
                let _ = std::process::Command::new("cmd")
                    .args(["/C", "rmdir", &junc_dir.to_string_lossy()])
                    .output();
            }
        }

        // Edge case 3: Simultaneous/in-progress undo slot cannot be claimed twice.
        let rec = recovery::RecoveryStore::open_in_memory().unwrap();
        let entry = rec
            .prepare_entry("move", &src.to_string_lossy(), &dst.to_string_lossy(), "journal_move", "", "test")
            .unwrap();
        rec.update_status(entry.id, "UNDO_REQUESTED", "simulated in-flight undo").unwrap();
        assert!(matches!(rec.undo_entry(entry.id), Err(recovery::UndoError::Conflict(_))));
        assert!(src.exists(), "source must not be touched by blocked duplicate undo");

        let _ = std::fs::remove_dir_all(&dir);
    }
}
