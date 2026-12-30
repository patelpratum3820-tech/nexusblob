//! Dedicated fast-action handlers extracted from `lib.rs`:
//! - Hard `close_app` safety denylist (top-of-dispatcher, zero close/terminate APIs)
//! - Native media playback keys (`play_pause`, `next`, `previous`, `mute`)
//! - Spotify window matching (Desktop preferred, browser Spotify tab fallback)
//! - Wait-for-Ready + `ensure_full_window` + popup-checked Spotify in-app search (`Ctrl+K`)

use crate::{action_session, element_snapshot, recipe_router, AppState};
use axum::{http::StatusCode, response::IntoResponse, response::Response, Json};
use nexus_computer::{BoundTargetWindow, InputCommand, WindowInfo};
use std::sync::atomic::Ordering;

/// Hard safety denylist executed BEFORE routing, alias lookup, chain planning, or LLM fallback.
/// Returns a user-visible blocked response and emits `status = "blocked"` on `session_bus`.
pub fn check_close_app_denylist(state: &AppState, raw_message: &str) -> Option<Response> {
    let Some(("close_app_disabled", msg)) = recipe_router::precheck_refusal_0ms(raw_message) else {
        return None;
    };
    eprintln!("[safety_denylist] Blocked close_app attempt (policy=disabled).");
    state.session_bus.apply_update(
        "blocked",
        action_session::SessionUpdateInput {
            surface: Some("orchestrator".into()),
            role: Some("assistant".into()),
            text: Some(msg.clone()),
            status: Some("blocked".into()),
            status_detail: Some(Some(msg.clone())),
            ..action_session::SessionUpdateInput::default()
        },
    );
    Some(
        (
            StatusCode::OK,
            Json(serde_json::json!({
                "handled": true,
                "layer": "safety_denylist",
                "ok": false,
                "mode": "blocked",
                "reply": msg,
                "needs_confirmation": false,
                "steps": [{
                    "layer": "safety_denylist",
                    "action": "close_app_blocked",
                    "target": "policy",
                    "verified": true,
                    "detail": "Blocked before routing, alias lookup, chain planning, or LLM fallback."
                }]
            })),
        )
            .into_response(),
    )
}

/// Match concise playback phrases to explicit `VK_MEDIA_*` control IDs.
pub fn match_media_control(raw_message: &str) -> Option<(&'static str, &'static str)> {
    let norm_media = raw_message
        .trim()
        .to_ascii_lowercase()
        .trim_matches(|c: char| matches!(c, '"' | '\'' | '.' | ',' | '?' | '!'))
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    match norm_media.as_str() {
        "start the song"
        | "start the sond"
        | "start song"
        | "start sond"
        | "start music"
        | "start playing"
        | "play the song"
        | "play the sond"
        | "play song"
        | "play it"
        | "play music"
        | "resume"
        | "resume music"
        | "resume song"
        | "resume playing"
        | "pause"
        | "pause music"
        | "pause song"
        | "pause the song"
        | "stop music"
        | "stop the song"
        | "stop playing"
        | "toggle play"
        | "play pause" => Some(("play_pause", "Toggled media play/pause.")),
        "next song" | "next track" | "skip song" | "skip track" | "next" => {
            Some(("next", "Skipped to next track."))
        }
        "previous song" | "prev song" | "previous track" | "prev track" | "last song" => {
            Some(("previous", "Went to previous track."))
        }
        "mute" | "unmute" | "mute audio" | "unmute audio" => {
            Some(("mute", "Toggled audio mute."))
        }
        _ => None,
    }
}

/// Handle a media playback command if it matches, guarded by `EmergencyStop`.
#[cfg(windows)]
pub fn try_handle_media_key(state: &AppState, raw_message: &str) -> Option<Response> {
    let (ctrl_id, reply_text) = match_media_control(raw_message)?;
    if state.computer.emergency_stop.is_stopped() {
        return Some(
            (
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
                .into_response(),
        );
    }
    let es = state.computer.emergency_stop.clone();
    let res = nexus_computer::send_media_key(ctrl_id, move || es.is_stopped());
    let (ok, reply) = match res {
        Ok(_) => (true, reply_text.to_string()),
        Err(err) => (false, format!("Media key failed: {err}")),
    };
    state.session_bus.apply_update(
        "action",
        action_session::SessionUpdateInput {
            surface: Some("orchestrator".into()),
            role: Some("assistant".into()),
            text: Some(reply.clone()),
            status: Some(if ok { "done" } else { "error" }.into()),
            status_detail: Some(Some(reply.clone())),
            ..action_session::SessionUpdateInput::default()
        },
    );
    Some(
        (
            StatusCode::OK,
            Json(serde_json::json!({
                "handled": true,
                "layer": "desktop_media_key",
                "ok": ok,
                "mode": "media_control",
                "reply": reply,
                "needs_confirmation": false,
                "steps": [{
                    "layer": "desktop_media_key",
                    "action": ctrl_id,
                    "target": "system_media",
                    "verified": ok,
                    "detail": reply_text
                }]
            })),
        )
            .into_response(),
    )
}

/// Prefer standalone Spotify Desktop window; fall back to an open Chrome/Edge tab showing Spotify.
pub fn find_spotify_window(windows: &[WindowInfo]) -> Option<(&WindowInfo, bool)> {
    let desktop = windows.iter().find(|w| {
        let low_title = w.title.to_ascii_lowercase();
        let low_exe = w.exe_name.to_ascii_lowercase();
        !w.is_blocked
            && (low_exe.contains("spotify")
                || (low_title.contains("spotify")
                    && !low_exe.contains("chrome")
                    && !low_exe.contains("edge")
                    && !low_title.contains("chrome")
                    && !low_title.contains("edge")))
    });
    if let Some(win) = desktop {
        return Some((win, true));
    }
    let browser = windows.iter().find(|w| {
        let low_title = w.title.to_ascii_lowercase();
        let low_exe = w.exe_name.to_ascii_lowercase();
        !w.is_blocked
            && low_title.contains("spotify")
            && (low_exe.contains("chrome") || low_exe.contains("edge"))
    });
    browser.map(|win| (win, false))
}

/// Execute Spotify in-app search:
/// `ensure_full_window` -> `Wait-for-Ready` -> blocking popup check -> `Ctrl+K` -> `Ctrl+A`
/// -> type exact query -> `Enter` -> settle + post-action self-check (never blind-play).
#[cfg(windows)]
pub fn try_dispatch_spotify_in_app_search(
    state: &AppState,
    windows: &[WindowInfo],
    raw_message: &str,
    query: &str,
) -> Option<Response> {
    let (win, is_desktop) = find_spotify_window(windows)?;
    let where_label = if is_desktop {
        "Spotify desktop"
    } else {
        "Spotify tab"
    };
    let hwnd = win.hwnd;
    let win_title = win.title.clone();
    let query_owned = query.to_string();
    let state_clone = state.clone();
    let start_gen = state.computer.emergency_stop.generation();
    let sw_spotify = state.computer.screen_width;

    // Mid-flow ephemeral UI grounding (RAM-only, cleared right after dispatch).
    let _grounding = action_session::capture_ephemeral_window_grounding();
    state.session_bus.set_ephemeral_ui_context(
        Some("spotify".into()),
        Some(win_title.clone()),
        &format!("Focused {where_label} for in-app search '{query_owned}'."),
        false,
    );
    state.session_bus.apply_update(
        "action",
        action_session::SessionUpdateInput {
            surface: Some("orchestrator".into()),
            role: Some("user".into()),
            text: Some(raw_message.to_string()),
            active_app: Some("spotify".into()),
            window_title: Some(win_title.clone()),
            last_search_query: Some(query_owned.clone()),
            status: Some("waiting_ready".into()),
            status_detail: Some(Some(format!("Waiting for {where_label} to be ready…"))),
            active_chain_id: None,
        },
    );

    tokio::spawn(async move {
        if action_session::ensure_full_window(hwnd, sw_spotify) {
            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        }
        let ready_cfg = action_session::WaitForReadyConfig::default();
        let es_ready = state_clone.computer.emergency_stop.clone();
        let ready = action_session::wait_for_target_ready_async(
            &ready_cfg,
            move || es_ready.is_cancelled_since(start_gen),
            || action_session::probe_live_window(hwnd),
        )
        .await;
        let before_title = match ready {
            action_session::ReadyCheckOutcome::StillLoading { message, .. } => {
                let _ = state_clone.session_bus.take_ephemeral_ui_context();
                state_clone
                    .session_bus
                    .set_status("still_loading", Some(message), Some("spotify"));
                return;
            }
            action_session::ReadyCheckOutcome::Cancelled => {
                let _ = state_clone.session_bus.take_ephemeral_ui_context();
                state_clone.session_bus.set_status(
                    "blocked",
                    Some("Cancelled by Emergency Stop."),
                    Some("spotify"),
                );
                return;
            }
            action_session::ReadyCheckOutcome::Ready { title, .. } => {
                // Check for common blocking popups before dispatching shortcuts.
                if let Some(popup) = element_snapshot::detect_blocking_popup(&title, &[]) {
                    let _ = state_clone.session_bus.take_ephemeral_ui_context();
                    state_clone.session_bus.set_status(
                        "popup_blocked",
                        Some(&popup.recovery_prompt),
                        Some("spotify"),
                    );
                    return;
                }
                state_clone.session_bus.apply_update(
                    "status",
                    action_session::SessionUpdateInput {
                        active_app: Some("spotify".into()),
                        window_title: Some(title.clone()),
                        status: Some("running".into()),
                        status_detail: Some(Some(format!(
                            "Searching \"{query_owned}\" in {where_label}…"
                        ))),
                        ..action_session::SessionUpdateInput::default()
                    },
                );
                title
            }
        };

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

        if !run_step(InputCommand::Hotkey {
            keys: vec!["Ctrl".into(), "K".into()],
        }) {
            let _ = state_clone.session_bus.take_ephemeral_ui_context();
            state_clone.session_bus.set_status(
                "error",
                Some("Failed to focus Spotify search bar."),
                Some("spotify"),
            );
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(220)).await;
        if !run_step(InputCommand::Hotkey {
            keys: vec!["Ctrl".into(), "A".into()],
        }) {
            let _ = state_clone.session_bus.take_ephemeral_ui_context();
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(80)).await;
        if !run_step(InputCommand::TypeText {
            text: query_owned.clone(),
        }) {
            let _ = state_clone.session_bus.take_ephemeral_ui_context();
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(120)).await;
        let _ = run_step(InputCommand::Hotkey {
            keys: vec!["Enter".into()],
        });

        let settle_cfg = action_session::WaitForReadyConfig {
            timeout_ms: 8_000,
            poll_ms: 250,
            required_stable_checks: 2,
        };
        let es_settle = state_clone.computer.emergency_stop.clone();
        let settled = action_session::wait_for_target_ready_async(
            &settle_cfg,
            move || es_settle.is_cancelled_since(start_gen),
            || action_session::probe_live_window(hwnd),
        )
        .await;
        let _ = state_clone.session_bus.take_ephemeral_ui_context();
        match settled {
            action_session::ReadyCheckOutcome::Ready { title, .. } => {
                let post = element_snapshot::check_post_action_change(
                    &before_title,
                    &title,
                    "",
                    "",
                    "",
                    "",
                );
                let detail = if post.changed {
                    "Results updated — confirm exact track before playing."
                } else {
                    "Results settled — confirm exact track before playing (no wrong track auto-played)."
                };
                state_clone.session_bus.apply_update(
                    "done",
                    action_session::SessionUpdateInput {
                        surface: Some("orchestrator".into()),
                        role: Some("assistant".into()),
                        text: Some(format!(
                            "Spotify results ready for \"{query_owned}\" — confirm track before playing."
                        )),
                        active_app: Some("spotify".into()),
                        window_title: Some(title),
                        last_search_query: Some(query_owned),
                        status: Some("done".into()),
                        status_detail: Some(Some(detail.into())),
                        active_chain_id: None,
                    },
                );
            }
            action_session::ReadyCheckOutcome::StillLoading { message, .. } => {
                state_clone
                    .session_bus
                    .set_status("still_loading", Some(message), Some("spotify"));
            }
            action_session::ReadyCheckOutcome::Cancelled => {
                state_clone.session_bus.set_status(
                    "blocked",
                    Some("Cancelled by Emergency Stop."),
                    Some("spotify"),
                );
            }
        }
    });

    Some(
        (
            StatusCode::OK,
            Json(serde_json::json!({
                "handled": true,
                "layer": "desktop_input",
                "ok": true,
                "mode": "spotify_in_app_search",
                "reply": format!("Waiting for {where_label} to be ready, then searching \"{query}\" in the search bar (results left open — confirm exact match before playing)."),
                "needs_confirmation": false,
                "steps": [{
                    "layer": "desktop_input",
                    "action": "spotify_ctrl_k_search",
                    "target": query,
                    "verified": false,
                    "detail": format!("Maximize -> Wait-for-Ready -> Popup check -> Ctrl+K -> Ctrl+A -> Type -> Enter -> settle in {where_label}.")
                }]
            })),
        )
            .into_response(),
    )
}
