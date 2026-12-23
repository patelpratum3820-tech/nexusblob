use nexus_api::{build_router, AppState};
use nexus_core::security::BackendLockGuard;
use nexus_core::{BACKEND_LOCK_FILENAME, DEFAULT_HOST, DEFAULT_PORT};
use std::net::SocketAddr;
use std::path::PathBuf;

#[tokio::main]
async fn main() {
    let port: u16 = std::env::var("NEXUS_PORT")
        .ok()
        .and_then(|v| v.parse().ok())
        .filter(|p| (1024..=65535).contains(p))
        .unwrap_or(DEFAULT_PORT);

    let data_dir = std::env::var("NEXUS_DATA_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("backend/data"));
    let lock_path = data_dir.join(BACKEND_LOCK_FILENAME);

    let _lock = match BackendLockGuard::acquire(&lock_path, "rust") {
        Ok(guard) => guard,
        Err(err) => {
            eprintln!("[nexus-api] Startup aborted: {err}");
            std::process::exit(1);
        }
    };

    let testing = std::env::var("NEXUS_TESTING").ok().as_deref() == Some("1");
    let token = std::env::var("NEXUS_SESSION_TOKEN").ok();
    let sidecar_addr = std::env::var("NEXUS_PYTHON_SIDECAR_ADDR").ok();
    let state = AppState::with_sidecar(port, token, testing, sidecar_addr.clone())
        .with_workflow_db(&data_dir.join("nexus_workflows.db"))
        .with_conversations_db(&data_dir.join("nexus.db"));
    let shutdown_notify = state.shutdown_signal.clone();

    let app = build_router(state);
    let addr: SocketAddr = format!("{DEFAULT_HOST}:{port}")
        .parse()
        .expect("Valid loopback socket address");

    match sidecar_addr.as_deref().filter(|s| !s.trim().is_empty()) {
        Some(sc) => println!(
            "[nexus-api] NexusBlob Rust backend listening on http://{addr} (strangler-fig sidecar: {sc})"
        ),
        None => println!("[nexus-api] NexusBlob Rust backend listening on http://{addr}"),
    }

    let listener = tokio::net::TcpListener::bind(addr)
        .await
        .expect("Failed to bind loopback address");

    axum::serve(listener, app)
        .with_graceful_shutdown(async move {
            tokio::select! {
                _ = shutdown_notify.notified() => {},
                _ = tokio::signal::ctrl_c() => {},
            }
        })
        .await
        .expect("Server exited with error");
}
