//! Shared in-memory session & action bus + Wait-for-Ready guard + ephemeral UI grounding.
//!
//! Strictly RAM-only (zero SQLite schema changes, zero screenshot bytes persisted).
//! Coordinates Chat, Voice Studio, and Mini Blob so every surface sees the same
//! `active_app`, `window_title`, `last_search_query`, `active_chain_id`, recent turns,
//! and live status transitions.

use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::sync::broadcast;

pub const MAX_RECENT_TURNS: usize = 12;
pub const MAX_TURN_TEXT_CHARS: usize = 300;
pub const MAX_UI_SUMMARY_CHARS: usize = 400;
pub const DEFAULT_READY_TIMEOUT_MS: u64 = 12_000;
pub const DEFAULT_READY_POLL_MS: u64 = 250;
pub const STILL_LOADING_MESSAGE: &str = "Still loading — retry when ready";

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn clamp_chars(raw: &str, max_chars: usize) -> String {
    let trimmed = raw.trim();
    if trimmed.chars().count() <= max_chars {
        return trimmed.to_string();
    }
    let mut out: String = trimmed.chars().take(max_chars).collect();
    out.push('…');
    out
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SessionTurn {
    pub surface: String,
    pub role: String,
    pub text: String,
    pub timestamp_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct EphemeralUiGrounding {
    pub active_app: Option<String>,
    pub window_title: Option<String>,
    pub ui_summary: String,
    pub has_ephemeral_capture: bool,
    pub timestamp_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SessionSnapshot {
    pub seq: u64,
    pub recent_turns: Vec<SessionTurn>,
    pub active_app: Option<String>,
    pub window_title: Option<String>,
    pub last_search_query: Option<String>,
    pub active_chain_id: Option<String>,
    pub status: String,
    pub status_detail: Option<String>,
    pub grounding_active: bool,
    pub updated_at_ms: u64,
}

impl Default for SessionSnapshot {
    fn default() -> Self {
        Self {
            seq: 0,
            recent_turns: Vec::new(),
            active_app: None,
            window_title: None,
            last_search_query: None,
            active_chain_id: None,
            status: "idle".to_string(),
            status_detail: None,
            grounding_active: false,
            updated_at_ms: now_ms(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionUpdateInput {
    #[serde(default)]
    pub surface: Option<String>,
    #[serde(default)]
    pub role: Option<String>,
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub active_app: Option<String>,
    #[serde(default)]
    pub window_title: Option<String>,
    #[serde(default)]
    pub last_search_query: Option<String>,
    #[serde(default)]
    pub active_chain_id: Option<Option<String>>,
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub status_detail: Option<Option<String>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionEvent {
    pub seq: u64,
    pub event_type: String,
    pub snapshot: SessionSnapshot,
}

#[derive(Default)]
struct SessionInner {
    seq: u64,
    recent_turns: VecDeque<SessionTurn>,
    active_app: Option<String>,
    window_title: Option<String>,
    last_search_query: Option<String>,
    active_chain_id: Option<String>,
    status: String,
    status_detail: Option<String>,
    ephemeral_grounding: Option<EphemeralUiGrounding>,
    updated_at_ms: u64,
}

impl SessionInner {
    fn new() -> Self {
        Self {
            status: "idle".to_string(),
            updated_at_ms: now_ms(),
            ..Self::default()
        }
    }

    fn snapshot(&self) -> SessionSnapshot {
        SessionSnapshot {
            seq: self.seq,
            recent_turns: self.recent_turns.iter().cloned().collect(),
            active_app: self.active_app.clone(),
            window_title: self.window_title.clone(),
            last_search_query: self.last_search_query.clone(),
            active_chain_id: self.active_chain_id.clone(),
            status: self.status.clone(),
            status_detail: self.status_detail.clone(),
            grounding_active: self.ephemeral_grounding.is_some(),
            updated_at_ms: self.updated_at_ms,
        }
    }
}

pub struct SharedSessionBus {
    inner: Mutex<SessionInner>,
    tx: broadcast::Sender<SessionEvent>,
}

impl Default for SharedSessionBus {
    fn default() -> Self {
        Self::new()
    }
}

impl SharedSessionBus {
    pub fn new() -> Self {
        let (tx, _) = broadcast::channel(64);
        Self {
            inner: Mutex::new(SessionInner::new()),
            tx,
        }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<SessionEvent> {
        self.tx.subscribe()
    }

    pub fn snapshot(&self) -> SessionSnapshot {
        self.inner
            .lock()
            .map(|g| g.snapshot())
            .unwrap_or_default()
    }

    pub fn apply_update(&self, event_type: &str, input: SessionUpdateInput) -> SessionSnapshot {
        let event = {
            let Ok(mut g) = self.inner.lock() else {
                return SessionSnapshot::default();
            };
            g.seq += 1;
            g.updated_at_ms = now_ms();

            if let Some(text) = input.text.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                let turn = SessionTurn {
                    surface: input
                        .surface
                        .clone()
                        .unwrap_or_else(|| "orchestrator".to_string()),
                    role: input.role.clone().unwrap_or_else(|| "user".to_string()),
                    text: clamp_chars(text, MAX_TURN_TEXT_CHARS),
                    timestamp_ms: g.updated_at_ms,
                };
                if g.recent_turns.len() >= MAX_RECENT_TURNS {
                    g.recent_turns.pop_front();
                }
                g.recent_turns.push_back(turn);
            }
            if let Some(app) = input.active_app.filter(|s| !s.trim().is_empty()) {
                g.active_app = Some(clamp_chars(&app, 80));
            }
            if let Some(title) = input.window_title.filter(|s| !s.trim().is_empty()) {
                g.window_title = Some(clamp_chars(&title, 180));
            }
            if let Some(q) = input.last_search_query.filter(|s| !s.trim().is_empty()) {
                g.last_search_query = Some(clamp_chars(&q, 160));
            }
            if let Some(chain_id) = input.active_chain_id {
                g.active_chain_id = chain_id.map(|c| clamp_chars(&c, 80));
            }
            if let Some(status) = input.status.filter(|s| !s.trim().is_empty()) {
                g.status = clamp_chars(&status, 40);
            }
            if let Some(detail) = input.status_detail {
                g.status_detail = detail.map(|d| clamp_chars(&d, 220));
            }

            SessionEvent {
                seq: g.seq,
                event_type: event_type.to_string(),
                snapshot: g.snapshot(),
            }
        };
        let snap = event.snapshot.clone();
        let _ = self.tx.send(event);
        snap
    }

    pub fn set_status(&self, status: &str, detail: Option<&str>, active_app: Option<&str>) {
        self.apply_update(
            "status",
            SessionUpdateInput {
                status: Some(status.to_string()),
                status_detail: Some(detail.map(|d| d.to_string())),
                active_app: active_app.map(|a| a.to_string()),
                ..SessionUpdateInput::default()
            },
        );
    }

    /// Store an ephemeral, RAM-only UI grounding summary (never raw image bytes).
    pub fn set_ephemeral_ui_context(
        &self,
        active_app: Option<String>,
        window_title: Option<String>,
        ui_summary: &str,
        has_ephemeral_capture: bool,
    ) -> EphemeralUiGrounding {
        let grounding = EphemeralUiGrounding {
            active_app: active_app.map(|s| clamp_chars(&s, 80)),
            window_title: window_title.map(|s| clamp_chars(&s, 180)),
            ui_summary: clamp_chars(ui_summary, MAX_UI_SUMMARY_CHARS),
            has_ephemeral_capture,
            timestamp_ms: now_ms(),
        };
        let event = {
            let Ok(mut g) = self.inner.lock() else {
                return grounding;
            };
            g.seq += 1;
            g.updated_at_ms = grounding.timestamp_ms;
            if g.active_app.is_none() {
                g.active_app = grounding.active_app.clone();
            }
            if let Some(t) = grounding.window_title.clone() {
                g.window_title = Some(t);
            }
            g.ephemeral_grounding = Some(grounding.clone());
            SessionEvent {
                seq: g.seq,
                event_type: "grounding_set".to_string(),
                snapshot: g.snapshot(),
            }
        };
        let _ = self.tx.send(event);
        grounding
    }

    /// Read and immediately clear per-turn ephemeral UI grounding after dispatch.
    pub fn take_ephemeral_ui_context(&self) -> Option<EphemeralUiGrounding> {
        let (taken, event) = {
            let Ok(mut g) = self.inner.lock() else {
                return None;
            };
            let taken = g.ephemeral_grounding.take();
            if taken.is_some() {
                g.seq += 1;
                g.updated_at_ms = now_ms();
                let ev = SessionEvent {
                    seq: g.seq,
                    event_type: "grounding_cleared".to_string(),
                    snapshot: g.snapshot(),
                };
                (taken, Some(ev))
            } else {
                (None, None)
            }
        };
        if let Some(ev) = event {
            let _ = self.tx.send(ev);
        }
        taken
    }
}

impl Default for SessionUpdateInput {
    fn default() -> Self {
        Self {
            surface: None,
            role: None,
            text: None,
            active_app: None,
            window_title: None,
            last_search_query: None,
            active_chain_id: None,
            status: None,
            status_detail: None,
        }
    }
}

// ============================================================================
// Wait-for-Ready Guard
// ============================================================================

#[derive(Debug, Clone)]
pub struct WaitForReadyConfig {
    pub timeout_ms: u64,
    pub poll_ms: u64,
    pub required_stable_checks: usize,
}

impl Default for WaitForReadyConfig {
    fn default() -> Self {
        Self {
            timeout_ms: DEFAULT_READY_TIMEOUT_MS,
            poll_ms: DEFAULT_READY_POLL_MS,
            required_stable_checks: 2,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowProbe {
    pub exists: bool,
    pub is_foreground: bool,
    pub responsive: bool,
    pub title: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReadyCheckOutcome {
    Ready {
        title: String,
        polls: usize,
        elapsed_ms: u64,
    },
    StillLoading {
        message: &'static str,
        last_title: String,
        polls: usize,
        elapsed_ms: u64,
    },
    Cancelled,
}

/// Returns true when a window/tab title looks blank, transitional, or unresponsive.
pub fn is_title_still_loading(title: &str) -> bool {
    let t = title.trim().to_ascii_lowercase();
    if t.is_empty() {
        return true;
    }
    if t.contains("not responding")
        || t.contains("loading")
        || t.contains("please wait")
        || t.contains("connecting")
        || t == "new tab"
        || t == "untitled"
        || t == "about:blank"
        || t.starts_with("untitled -")
    {
        return true;
    }
    false
}

/// Poll until target window exists, is foreground, is responsive, is not showing a
/// loading title, and stabilizes across `required_stable_checks` consecutive polls.
pub fn wait_for_target_ready_with_probe<F, S>(
    cfg: &WaitForReadyConfig,
    is_stopped: S,
    mut probe: F,
) -> ReadyCheckOutcome
where
    F: FnMut() -> WindowProbe,
    S: Fn() -> bool,
{
    let start = Instant::now();
    let timeout = Duration::from_millis(cfg.timeout_ms.max(1));
    let poll = Duration::from_millis(cfg.poll_ms);
    let required = cfg.required_stable_checks.max(1);

    let mut last_title = String::new();
    let mut stable_count: usize = 0;
    let mut polls: usize = 0;

    loop {
        if is_stopped() {
            return ReadyCheckOutcome::Cancelled;
        }
        polls += 1;
        let state = probe();
        let trimmed = state.title.trim().to_string();

        if state.exists
            && state.is_foreground
            && state.responsive
            && !is_title_still_loading(&trimmed)
        {
            if trimmed == last_title {
                stable_count += 1;
            } else {
                last_title = trimmed.clone();
                stable_count = 1;
            }
            if stable_count >= required {
                return ReadyCheckOutcome::Ready {
                    title: last_title,
                    polls,
                    elapsed_ms: start.elapsed().as_millis() as u64,
                };
            }
        } else {
            last_title = trimmed;
            stable_count = 0;
        }

        if start.elapsed() >= timeout {
            return ReadyCheckOutcome::StillLoading {
                message: STILL_LOADING_MESSAGE,
                last_title,
                polls,
                elapsed_ms: start.elapsed().as_millis() as u64,
            };
        }
        if cfg.poll_ms > 0 {
            std::thread::sleep(poll);
        }
    }
}

/// Async wrapper for Tokio tasks so waiting never blocks worker threads.
pub async fn wait_for_target_ready_async<F, S>(
    cfg: &WaitForReadyConfig,
    is_stopped: S,
    mut probe: F,
) -> ReadyCheckOutcome
where
    F: FnMut() -> WindowProbe + Send,
    S: Fn() -> bool + Send,
{
    let start = Instant::now();
    let timeout = Duration::from_millis(cfg.timeout_ms.max(1));
    let poll = Duration::from_millis(cfg.poll_ms.max(10));
    let required = cfg.required_stable_checks.max(1);

    let mut last_title = String::new();
    let mut stable_count: usize = 0;
    let mut polls: usize = 0;

    loop {
        if is_stopped() {
            return ReadyCheckOutcome::Cancelled;
        }
        polls += 1;
        let state = probe();
        let trimmed = state.title.trim().to_string();

        if state.exists
            && state.is_foreground
            && state.responsive
            && !is_title_still_loading(&trimmed)
        {
            if trimmed == last_title {
                stable_count += 1;
            } else {
                last_title = trimmed.clone();
                stable_count = 1;
            }
            if stable_count >= required {
                return ReadyCheckOutcome::Ready {
                    title: last_title,
                    polls,
                    elapsed_ms: start.elapsed().as_millis() as u64,
                };
            }
        } else {
            last_title = trimmed;
            stable_count = 0;
        }

        if start.elapsed() >= timeout {
            return ReadyCheckOutcome::StillLoading {
                message: STILL_LOADING_MESSAGE,
                last_title,
                polls,
                elapsed_ms: start.elapsed().as_millis() as u64,
            };
        }
        tokio::time::sleep(poll).await;
    }
}

/// Pure predicate: true when a target window is minimized or narrower than ~70% of the
/// primary monitor width (and not already maximized).
pub fn should_maximize_window(
    win_width: i32,
    screen_width: i32,
    is_minimized: bool,
    is_maximized: bool,
) -> bool {
    if is_minimized {
        return true;
    }
    if is_maximized || screen_width <= 0 {
        return false;
    }
    win_width <= 0 || (win_width as i64) * 10 < (screen_width as i64) * 7
}

/// Restore and maximize a window if it is minimized, snapped, or narrower than ~70% of the
/// primary monitor width. Returns `true` when a resize/maximize action was issued so callers
/// can briefly wait for layout settle before clicking or sending shortcuts.
pub fn ensure_full_window(hwnd: isize, screen_width: i32) -> bool {
    let Some(win) = nexus_computer::list_open_windows()
        .into_iter()
        .find(|w| w.hwnd == hwnd && !w.is_blocked)
    else {
        return false;
    };
    if !should_maximize_window(win.width, screen_width, win.is_minimized, win.is_maximized) {
        let _ = nexus_computer::perform_window_action(hwnd, &nexus_computer::WindowAction::Activate);
        return false;
    }
    if win.is_minimized {
        let _ = nexus_computer::perform_window_action(hwnd, &nexus_computer::WindowAction::Restore);
    }
    let _ = nexus_computer::perform_window_action(hwnd, &nexus_computer::WindowAction::Maximize);
    let _ = nexus_computer::perform_window_action(hwnd, &nexus_computer::WindowAction::Activate);
    true
}

/// Live Windows probe checking whether `target_hwnd` exists, is foreground, and is responsive.
pub fn probe_live_window(target_hwnd: isize) -> WindowProbe {
    let fg = nexus_computer::capture_foreground_window().ok();
    let windows = nexus_computer::list_open_windows();
    let Some(win) = windows.into_iter().find(|w| w.hwnd == target_hwnd && !w.is_blocked) else {
        return WindowProbe {
            exists: false,
            is_foreground: false,
            responsive: false,
            title: String::new(),
        };
    };
    let is_fg = fg
        .as_ref()
        .map(|f| f.hwnd == target_hwnd as u64)
        .unwrap_or(false);
    let responsive = !win.title.to_ascii_lowercase().contains("not responding");
    WindowProbe {
        exists: true,
        is_foreground: is_fg,
        responsive,
        title: win.title,
    }
}

/// Build an ephemeral summary of the current foreground window for context-dependent chains
/// without persisting any raw screenshot bytes.
pub fn capture_ephemeral_window_grounding() -> EphemeralUiGrounding {
    match nexus_computer::capture_foreground_window() {
        Ok(win) if !win.blocked => EphemeralUiGrounding {
            active_app: Some(win.exe_name.clone()),
            window_title: Some(win.title.clone()),
            ui_summary: clamp_chars(
                &format!("Active window: {} ({})", win.title, win.exe_name),
                MAX_UI_SUMMARY_CHARS,
            ),
            has_ephemeral_capture: false,
            timestamp_ms: now_ms(),
        },
        _ => EphemeralUiGrounding {
            active_app: None,
            window_title: None,
            ui_summary: "Active window unavailable".to_string(),
            has_ephemeral_capture: false,
            timestamp_ms: now_ms(),
        },
    }
}

pub type SharedSessionBusArc = Arc<SharedSessionBus>;

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn shared_session_bus_tracks_turns_state_and_ephemeral_grounding() {
        let bus = SharedSessionBus::new();
        let mut rx = bus.subscribe();

        let snap = bus.apply_update(
            "turn",
            SessionUpdateInput {
                surface: Some("voice".into()),
                role: Some("user".into()),
                text: Some("search espresso song on spotify".into()),
                active_app: Some("spotify".into()),
                window_title: Some("Spotify Premium".into()),
                last_search_query: Some("espresso".into()),
                active_chain_id: Some(Some("chain-1".into())),
                status: Some("waiting_ready".into()),
                status_detail: Some(Some("Waiting for Spotify window".into())),
            },
        );
        assert_eq!(snap.seq, 1);
        assert_eq!(snap.active_app.as_deref(), Some("spotify"));
        assert_eq!(snap.last_search_query.as_deref(), Some("espresso"));
        assert_eq!(snap.active_chain_id.as_deref(), Some("chain-1"));
        assert_eq!(snap.recent_turns.len(), 1);
        assert_eq!(snap.recent_turns[0].surface, "voice");

        let ev = rx.try_recv().expect("subscriber must receive live event");
        assert_eq!(ev.event_type, "turn");
        assert_eq!(ev.seq, 1);

        // Ephemeral UI grounding is read once and cleared immediately.
        bus.set_ephemeral_ui_context(
            Some("spotify".into()),
            Some("Spotify".into()),
            "Search results visible",
            true,
        );
        assert!(bus.snapshot().grounding_active);
        let taken = bus.take_ephemeral_ui_context().expect("grounding must exist");
        assert_eq!(taken.ui_summary, "Search results visible");
        assert!(!bus.snapshot().grounding_active);
        assert!(bus.take_ephemeral_ui_context().is_none());
    }

    #[test]
    fn wait_for_ready_waits_past_loading_and_requires_two_stable_checks() {
        let step = AtomicUsize::new(0);
        let cfg = WaitForReadyConfig {
            timeout_ms: 500,
            poll_ms: 0,
            required_stable_checks: 2,
        };
        let out = wait_for_target_ready_with_probe(&cfg, || false, || {
            let n = step.fetch_add(1, Ordering::SeqCst);
            match n {
                0 => WindowProbe {
                    exists: true,
                    is_foreground: true,
                    responsive: true,
                    title: "Loading... - Google Chrome".into(),
                },
                1 => WindowProbe {
                    exists: true,
                    is_foreground: true,
                    responsive: true,
                    title: "Spotify (Not Responding)".into(),
                },
                2 => WindowProbe {
                    exists: true,
                    is_foreground: true,
                    responsive: true,
                    title: "Spotify – Web Player".into(),
                },
                _ => WindowProbe {
                    exists: true,
                    is_foreground: true,
                    responsive: true,
                    title: "Spotify – Web Player".into(),
                },
            }
        });
        match out {
            ReadyCheckOutcome::Ready { title, polls, .. } => {
                assert_eq!(title, "Spotify – Web Player");
                assert_eq!(polls, 4);
            }
            other => panic!("expected Ready, got {other:?}"),
        }
    }

    #[test]
    fn wait_for_ready_returns_still_loading_on_timeout_and_respects_cancel() {
        let cfg = WaitForReadyConfig {
            timeout_ms: 20,
            poll_ms: 5,
            required_stable_checks: 2,
        };
        let timed_out = wait_for_target_ready_with_probe(&cfg, || false, || WindowProbe {
            exists: true,
            is_foreground: true,
            responsive: true,
            title: "Loading...".into(),
        });
        match timed_out {
            ReadyCheckOutcome::StillLoading { message, .. } => {
                assert_eq!(message, STILL_LOADING_MESSAGE);
            }
            other => panic!("expected StillLoading, got {other:?}"),
        }

        let cancelled = wait_for_target_ready_with_probe(&cfg, || true, || WindowProbe {
            exists: true,
            is_foreground: true,
            responsive: true,
            title: "Spotify".into(),
        });
        assert_eq!(cancelled, ReadyCheckOutcome::Cancelled);
    }

    #[test]
    fn title_loading_detector_catches_blank_and_unresponsive_states() {
        assert!(is_title_still_loading(""));
        assert!(is_title_still_loading("   "));
        assert!(is_title_still_loading("New Tab"));
        assert!(is_title_still_loading("Loading..."));
        assert!(is_title_still_loading("Spotify (Not Responding)"));
        assert!(!is_title_still_loading("Spotify – Search"));
        assert!(!is_title_still_loading("Inbox (3) - Gmail"));
    }

    #[test]
    fn ensure_full_window_detects_minimized_and_half_screen_windows() {
        // Minimized window always needs restore+maximize.
        assert!(should_maximize_window(1920, 1920, true, false));
        // Half-screen snapped Chrome (960px on 1920px = 50% < 70%).
        assert!(should_maximize_window(960, 1920, false, false));
        // Already maximized or >= 70% wide does not need resizing.
        assert!(!should_maximize_window(960, 1920, false, true));
        assert!(!should_maximize_window(1400, 1920, false, false));
        assert!(!should_maximize_window(1920, 1920, false, false));
    }
}
