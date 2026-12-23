//! Phase 3 Controlled Mouse & Keyboard Engine.
//!
//! Safety invariants enforced deterministically BEFORE any platform `SendInput` call:
//! 1. `EmergencyStop` checked immediately before dispatch.
//! 2. Interactive session must be unlocked (no locked/UAC screens).
//! 3. Double-verified target window binding (`hwnd` + `pid` + `exe_name`) prevents stale clicks.
//! 4. Protected system/shell/credential executables (`BLOCKED_SYSTEM_EXES`) are always rejected.
//! 5. Non-allowlisted desktop apps require per-session opt-in via [`UnfamiliarAppSessionGate`].
//! 6. Dangerous OS hotkeys (`Ctrl+Alt+Delete`, `Win+R`, `Win+X`, `Alt+F4`) require explicit
//!    Level 4 confirmation.
//! 7. Idempotency keys prevent duplicate clicks/types on retries.

use crate::observe::{is_blocked_system_exe, WindowSnapshot};
use crate::session::{EmergencyStop, UnfamiliarAppSessionGate};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::sync::Mutex;

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum MouseButton {
    Left,
    Right,
    Middle,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum InputCommand {
    MouseMove { x: i32, y: i32 },
    MouseClick { x: i32, y: i32, button: MouseButton },
    MouseDoubleClick { x: i32, y: i32 },
    MouseDrag { from_x: i32, from_y: i32, to_x: i32, to_y: i32 },
    MouseDown { x: i32, y: i32, button: MouseButton },
    MouseUp { button: MouseButton },
    MouseScroll { delta_y: i32 },
    TypeText { text: String },
    KeyDown { key: String },
    KeyUp { key: String },
    Hotkey { keys: Vec<String> },
}

/// Tracks currently held mouse buttons & keys so Emergency Stop or timeout
/// always releases every held input cleanly.
#[derive(Default)]
pub struct HeldInputTracker {
    buttons: Mutex<HashSet<MouseButton>>,
    keys: Mutex<HashSet<String>>,
}

impl HeldInputTracker {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn record_dispatch(&self, command: &InputCommand) {
        match command {
            InputCommand::MouseDown { button, .. } => {
                self.buttons
                    .lock()
                    .expect("held buttons poisoned")
                    .insert(button.clone());
            }
            InputCommand::MouseUp { button } => {
                self.buttons
                    .lock()
                    .expect("held buttons poisoned")
                    .remove(button);
            }
            InputCommand::KeyDown { key } => {
                let norm = key.trim().to_ascii_lowercase();
                if !norm.is_empty() {
                    self.keys.lock().expect("held keys poisoned").insert(norm);
                }
            }
            InputCommand::KeyUp { key } => {
                let norm = key.trim().to_ascii_lowercase();
                self.keys.lock().expect("held keys poisoned").remove(&norm);
            }
            _ => {}
        }
    }

    pub fn held_count(&self) -> usize {
        self.buttons.lock().expect("held buttons poisoned").len()
            + self.keys.lock().expect("held keys poisoned").len()
    }

    /// Release every tracked held mouse button and key immediately via `backend`.
    pub fn release_all(&self, backend: &dyn InputBackend) -> usize {
        let buttons: Vec<MouseButton> = self
            .buttons
            .lock()
            .expect("held buttons poisoned")
            .drain()
            .collect();
        let keys: Vec<String> = self
            .keys
            .lock()
            .expect("held keys poisoned")
            .drain()
            .collect();
        let mut released = 0usize;
        for btn in buttons {
            if backend.dispatch(&InputCommand::MouseUp { button: btn }).is_ok() {
                released += 1;
            }
        }
        for k in keys {
            if backend.dispatch(&InputCommand::KeyUp { key: k }).is_ok() {
                released += 1;
            }
        }
        released
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoundTargetWindow {
    pub expected_hwnd: u64,
    pub expected_pid: u32,
    pub expected_exe: String,
    pub is_builtin_allowlisted: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InputRejected {
    EmergencyStopped,
    SessionLocked,
    WindowReboundOrClosed,
    SystemProcessBlocked(String),
    UnfamiliarAppNotOptedIn(String),
    DangerousHotkeyRequiresConfirm(String),
    OutOfBounds { x: i32, y: i32 },
    DuplicateIdempotencyKey(String),
    BackendError(String),
}

/// Returns `true` if a normalized key chord is dangerous without explicit Level 4 confirmation.
pub fn is_dangerous_hotkey(keys: &[String]) -> bool {
    let norm: Vec<String> = keys
        .iter()
        .map(|k| k.trim().to_ascii_lowercase())
        .filter(|k| !k.is_empty())
        .collect();
    let has = |name: &str| norm.iter().any(|k| k == name);
    (has("ctrl") && has("alt") && (has("delete") || has("del")))
        || ((has("win") || has("super") || has("meta")) && (has("r") || has("x") || has("l")))
        || (has("alt") && has("f4"))
}

/// Platform-specific low-level input backend (Win32 `SendInput` on Windows; mocked in unit tests).
pub trait InputBackend: Send + Sync {
    fn dispatch(&self, command: &InputCommand) -> Result<(), String>;
}

/// Guarded input controller enforcing all 7 safety invariants before invoking [`InputBackend`].
pub struct ControlledInputEngine {
    screen_width: i32,
    screen_height: i32,
    seen_keys: Mutex<HashSet<String>>,
}

impl ControlledInputEngine {
    pub fn new(screen_width: i32, screen_height: i32) -> Self {
        Self {
            screen_width: screen_width.max(1),
            screen_height: screen_height.max(1),
            seen_keys: Mutex::new(HashSet::new()),
        }
    }

    pub fn validate_and_dispatch(
        &self,
        backend: &dyn InputBackend,
        command: &InputCommand,
        bound: &BoundTargetWindow,
        live_window: &WindowSnapshot,
        stop: &EmergencyStop,
        session_gate: &UnfamiliarAppSessionGate,
        session_unlocked: bool,
        explicit_confirm: bool,
        idempotency_key: &str,
    ) -> Result<(), InputRejected> {
        // 1. Emergency stop
        if stop.is_stopped() {
            return Err(InputRejected::EmergencyStopped);
        }

        // 2. Unlocked session check
        if !session_unlocked {
            return Err(InputRejected::SessionLocked);
        }

        // 3. Double-verified window binding (HWND + PID + exe_name)
        if bound.expected_hwnd != live_window.hwnd
            || bound.expected_pid != live_window.pid
            || !bound
                .expected_exe
                .eq_ignore_ascii_case(&live_window.exe_name)
        {
            return Err(InputRejected::WindowReboundOrClosed);
        }

        // 4. Protected system process block
        if live_window.blocked || is_blocked_system_exe(&live_window.exe_name) {
            return Err(InputRejected::SystemProcessBlocked(
                live_window.exe_name.clone(),
            ));
        }

        // 5. Per-session opt-in for unfamiliar (non-allowlisted) apps
        if !session_gate.is_allowed_this_session(&live_window.exe_name, bound.is_builtin_allowlisted)
        {
            return Err(InputRejected::UnfamiliarAppNotOptedIn(
                live_window.exe_name.clone(),
            ));
        }

        // 6. Dangerous OS hotkeys & coordinate bounds checks
        match command {
            InputCommand::Hotkey { keys } if is_dangerous_hotkey(keys) && !explicit_confirm => {
                return Err(InputRejected::DangerousHotkeyRequiresConfirm(
                    keys.join("+"),
                ));
            }
            InputCommand::MouseMove { x, y }
            | InputCommand::MouseClick { x, y, .. }
            | InputCommand::MouseDoubleClick { x, y }
            | InputCommand::MouseDown { x, y, .. } => {
                if *x < 0 || *y < 0 || *x >= self.screen_width || *y >= self.screen_height {
                    return Err(InputRejected::OutOfBounds { x: *x, y: *y });
                }
            }
            InputCommand::MouseDrag {
                from_x,
                from_y,
                to_x,
                to_y,
            } => {
                if *from_x < 0
                    || *from_y < 0
                    || *from_x >= self.screen_width
                    || *from_y >= self.screen_height
                {
                    return Err(InputRejected::OutOfBounds {
                        x: *from_x,
                        y: *from_y,
                    });
                }
                if *to_x < 0 || *to_y < 0 || *to_x >= self.screen_width || *to_y >= self.screen_height
                {
                    return Err(InputRejected::OutOfBounds { x: *to_x, y: *to_y });
                }
            }
            _ => {}
        }

        // 7. Idempotency deduplication
        let key = idempotency_key.trim();
        if !key.is_empty() {
            let mut seen = self.seen_keys.lock().expect("seen_keys mutex poisoned");
            if !seen.insert(key.to_string()) {
                return Err(InputRejected::DuplicateIdempotencyKey(key.to_string()));
            }
        }

        backend
            .dispatch(command)
            .map_err(InputRejected::BackendError)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct CountingBackend(AtomicUsize);
    impl InputBackend for CountingBackend {
        fn dispatch(&self, _cmd: &InputCommand) -> Result<(), String> {
            self.0.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }
    }

    #[test]
    fn enforces_emergency_stop_lock_rebind_opt_in_hotkey_and_idempotency() {
        let engine = ControlledInputEngine::new(1920, 1080);
        let backend = CountingBackend(AtomicUsize::new(0));
        let stop = EmergencyStop::new();
        let gate = UnfamiliarAppSessionGate::new();

        let live = WindowSnapshot::new(100, 4242, "Spotify", "Spotify.exe");
        let bound = BoundTargetWindow {
            expected_hwnd: 100,
            expected_pid: 4242,
            expected_exe: "Spotify.exe".into(),
            is_builtin_allowlisted: true,
        };
        let click = InputCommand::MouseClick {
            x: 400,
            y: 300,
            button: MouseButton::Left,
        };

        // Locked session blocked
        assert_eq!(
            engine.validate_and_dispatch(&backend, &click, &bound, &live, &stop, &gate, false, false, "k1"),
            Err(InputRejected::SessionLocked)
        );

        // Emergency stop blocked
        stop.trigger();
        assert_eq!(
            engine.validate_and_dispatch(&backend, &click, &bound, &live, &stop, &gate, true, false, "k1"),
            Err(InputRejected::EmergencyStopped)
        );
        stop.reset();

        // Stale window PID rejected
        let rebound = WindowSnapshot::new(100, 9999, "Spotify", "Spotify.exe");
        assert_eq!(
            engine.validate_and_dispatch(&backend, &click, &bound, &rebound, &stop, &gate, true, false, "k1"),
            Err(InputRejected::WindowReboundOrClosed)
        );

        // Unfamiliar app rejected without per-session opt-in
        let unknown_live = WindowSnapshot::new(200, 5000, "Blender", "blender.exe");
        let unknown_bound = BoundTargetWindow {
            expected_hwnd: 200,
            expected_pid: 5000,
            expected_exe: "blender.exe".into(),
            is_builtin_allowlisted: false,
        };
        assert!(matches!(
            engine.validate_and_dispatch(&backend, &click, &unknown_bound, &unknown_live, &stop, &gate, true, false, "k1"),
            Err(InputRejected::UnfamiliarAppNotOptedIn(_))
        ));

        // Dangerous hotkey requires confirmation
        let win_r = InputCommand::Hotkey {
            keys: vec!["Win".into(), "R".into()],
        };
        assert!(matches!(
            engine.validate_and_dispatch(&backend, &win_r, &bound, &live, &stop, &gate, true, false, "k2"),
            Err(InputRejected::DangerousHotkeyRequiresConfirm(_))
        ));

        // Valid click succeeds once; duplicate idempotency key is rejected
        assert!(engine
            .validate_and_dispatch(&backend, &click, &bound, &live, &stop, &gate, true, false, "k-ok")
            .is_ok());
        assert!(matches!(
            engine.validate_and_dispatch(&backend, &click, &bound, &live, &stop, &gate, true, false, "k-ok"),
            Err(InputRejected::DuplicateIdempotencyKey(_))
        ));
        assert_eq!(backend.0.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn held_input_tracker_releases_all_and_stop_generation_blocks_stale_actions() {
        let stop = EmergencyStop::new();
        let start_gen = stop.generation();
        let tracker = HeldInputTracker::new();
        let backend = CountingBackend(AtomicUsize::new(0));

        tracker.record_dispatch(&InputCommand::MouseDown {
            x: 100,
            y: 100,
            button: MouseButton::Left,
        });
        tracker.record_dispatch(&InputCommand::KeyDown { key: "Shift".into() });
        assert_eq!(tracker.held_count(), 2);

        // Simulate ESC pressed during active sequence, followed by a quick reset
        stop.trigger();
        stop.reset();
        // Delayed action from the earlier generation MUST still be detected as cancelled!
        assert!(stop.is_cancelled_since(start_gen));

        let released = tracker.release_all(&backend);
        assert_eq!(released, 2);
        assert_eq!(tracker.held_count(), 0);
        assert_eq!(backend.0.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn mouse_drag_rejects_out_of_bounds_endpoints() {
        let engine = ControlledInputEngine::new(1000, 800);
        let backend = CountingBackend(AtomicUsize::new(0));
        let stop = EmergencyStop::new();
        let gate = UnfamiliarAppSessionGate::new();
        let live = WindowSnapshot::new(1, 2, "App", "app.exe");
        let bound = BoundTargetWindow {
            expected_hwnd: 1,
            expected_pid: 2,
            expected_exe: "app.exe".into(),
            is_builtin_allowlisted: true,
        };
        let bad_drag = InputCommand::MouseDrag {
            from_x: 100,
            from_y: 100,
            to_x: 1200,
            to_y: 200,
        };
        assert_eq!(
            engine.validate_and_dispatch(&backend, &bad_drag, &bound, &live, &stop, &gate, true, false, ""),
            Err(InputRejected::OutOfBounds { x: 1200, y: 200 })
        );
    }

    #[test]
    fn emergency_stop_blocks_every_supported_input_operation() {
        let engine = ControlledInputEngine::new(1920, 1080);
        let backend = CountingBackend(AtomicUsize::new(0));
        let stop = EmergencyStop::new();
        let gate = UnfamiliarAppSessionGate::new();
        let live = WindowSnapshot::new(10, 20, "Notepad", "notepad.exe");
        let bound = BoundTargetWindow {
            expected_hwnd: 10,
            expected_pid: 20,
            expected_exe: "notepad.exe".into(),
            is_builtin_allowlisted: true,
        };

        stop.trigger();

        let all_ops = vec![
            InputCommand::MouseMove { x: 100, y: 100 },
            InputCommand::MouseClick {
                x: 100,
                y: 100,
                button: MouseButton::Left,
            },
            InputCommand::MouseDrag {
                from_x: 100,
                from_y: 100,
                to_x: 200,
                to_y: 200,
            },
            InputCommand::MouseDown {
                x: 100,
                y: 100,
                button: MouseButton::Left,
            },
            InputCommand::MouseUp {
                button: MouseButton::Left,
            },
            InputCommand::MouseScroll { delta_y: -120 },
            InputCommand::TypeText {
                text: "hello".into(),
            },
            InputCommand::Hotkey {
                keys: vec!["Ctrl".into(), "C".into()],
            },
            InputCommand::KeyDown {
                key: "Shift".into(),
            },
            InputCommand::KeyUp {
                key: "Shift".into(),
            },
        ];

        for op in &all_ops {
            assert_eq!(
                engine.validate_and_dispatch(&backend, op, &bound, &live, &stop, &gate, true, false, ""),
                Err(InputRejected::EmergencyStopped),
                "Expected EmergencyStopped for {op:?}"
            );
        }
        assert_eq!(backend.0.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn held_input_tracker_releases_all_buttons_and_keys_on_emergency_stop() {
        let stop = EmergencyStop::new();
        let tracker = HeldInputTracker::new();
        let backend = CountingBackend(AtomicUsize::new(0));

        tracker.record_dispatch(&InputCommand::MouseDown {
            x: 10,
            y: 10,
            button: MouseButton::Left,
        });
        tracker.record_dispatch(&InputCommand::MouseDown {
            x: 10,
            y: 10,
            button: MouseButton::Right,
        });
        tracker.record_dispatch(&InputCommand::MouseDown {
            x: 10,
            y: 10,
            button: MouseButton::Middle,
        });
        tracker.record_dispatch(&InputCommand::KeyDown { key: "Ctrl".into() });
        tracker.record_dispatch(&InputCommand::KeyDown {
            key: "Shift".into(),
        });
        tracker.record_dispatch(&InputCommand::KeyDown { key: "Alt".into() });
        assert_eq!(tracker.held_count(), 6);

        stop.trigger();
        let released = tracker.release_all(&backend);
        assert_eq!(released, 6);
        assert_eq!(tracker.held_count(), 0);
        assert_eq!(backend.0.load(Ordering::SeqCst), 6);
    }
}
