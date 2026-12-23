//! Phase 1 Universal Computer Use core interfaces, task state, and safety gates.
//!
//! - Provider- and OS-independent traits (`ComputerAdapter` covering all 19 primitives).
//! - Process-wide atomic [`EmergencyStop`] checked before every mutating primitive.
//! - Deterministic [`TaskState`] lifecycle with pause/resume/cancel guards.
//! - [`UnfamiliarAppSessionGate`] enforcing per-session opt-in before Level 2
//!   mouse/keyboard interaction on non-allowlisted desktop applications.
//! - Hardware-adaptive [`CapabilityProfile`] (`Basic` / `Balanced` / `Advanced`).

use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

/// Adaptive capability profile matching any user's hardware (not hardcoded to one laptop).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CapabilityProfile {
    /// 4–8 GB RAM, CPU/iGPU: DOM/UIA + Windows OCR + tiny local/cloud models (no mandatory local VLM).
    Basic,
    /// 8–16 GB RAM, iGPU/entry dGPU: adds on-demand local vision + multi-tab web flows.
    Balanced,
    /// 16–64+ GB RAM, dGPU/VRAM: higher-resolution visual grounding & complex multi-step recovery.
    Advanced,
}

impl CapabilityProfile {
    /// Select a conservative advisory profile from detected total RAM and dedicated GPU presence.
    pub fn recommend(total_ram_gb: Option<f64>, has_dedicated_gpu: bool) -> Self {
        let ram = total_ram_gb.unwrap_or(0.0);
        if ram >= 24.0 || (ram >= 16.0 && has_dedicated_gpu) {
            Self::Advanced
        } else if ram >= 8.0 {
            Self::Balanced
        } else {
            Self::Basic
        }
    }
}

/// Deterministic lifecycle for multi-step universal computer-use tasks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TaskState {
    Pending,
    Observing,
    Planning,
    AwaitingApproval,
    Executing,
    Verifying,
    Paused,
    Completed,
    Cancelled,
    Failed,
}

impl TaskState {
    pub fn is_terminal(self) -> bool {
        matches!(self, Self::Completed | Self::Cancelled | Self::Failed)
    }
}

/// Global atomic emergency stop with monotonic generation counter.
///
/// Every `trigger()` increments `generation`, preventing delayed actions from a
/// cancelled sequence from executing even if `reset()` is called afterwards.
#[derive(Clone, Default)]
pub struct EmergencyStop {
    stopped: Arc<AtomicBool>,
    generation: Arc<AtomicU64>,
}

impl EmergencyStop {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn trigger(&self) {
        self.generation.fetch_add(1, Ordering::SeqCst);
        self.stopped.store(true, Ordering::SeqCst);
    }

    pub fn reset(&self) {
        self.stopped.store(false, Ordering::SeqCst);
    }

    pub fn is_stopped(&self) -> bool {
        self.stopped.load(Ordering::SeqCst)
    }

    /// Snapshot the current cancellation generation before starting a sequence.
    pub fn generation(&self) -> u64 {
        self.generation.load(Ordering::SeqCst)
    }

    /// Returns `true` if `trigger()` has been called since `expected_generation` was captured.
    pub fn is_cancelled_since(&self, expected_generation: u64) -> bool {
        self.is_stopped() || self.generation.load(Ordering::SeqCst) != expected_generation
    }
}

/// Complete 19-primitive universal interaction surface.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ComputerPrimitive {
    CaptureScreen,
    ListWindows,
    OcrRegion { x: i32, y: i32, width: u32, height: u32 },
    InspectAccessibilityTree { window_id: u64 },
    InspectBrowserDom { tab_id: String },
    AnalyzeScreenshot { prompt: String },
    MouseMove { x: i32, y: i32 },
    MouseClick { x: i32, y: i32, button: String },
    MouseDoubleClick { x: i32, y: i32 },
    MouseDrag { from_x: i32, from_y: i32, to_x: i32, to_y: i32 },
    MouseScroll { delta_x: i32, delta_y: i32 },
    KeyboardType { text: String },
    KeyboardHotkey { keys: Vec<String> },
    FocusWindow { window_id: u64 },
    ManageWindow { window_id: u64, operation: String },
    NavigateBrowser { tab_id: String, url: String },
    HandleFileDialog { path: String },
    HandleAppDialog { action: String },
    VerifyState { expectation: String },
}

/// Outcome returned by any platform-specific computer-use adapter.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrimitiveOutcome {
    pub ok: bool,
    pub detail: String,
    pub verified: bool,
}

/// Provider- & OS-independent backend interface implemented by Windows first,
/// and macOS/Linux adapters later once tested on real hardware.
pub trait ComputerAdapter: Send + Sync {
    fn platform_name(&self) -> &'static str;
    fn supports_primitive(&self, primitive: &ComputerPrimitive) -> bool;
    fn execute_primitive(
        &self,
        primitive: &ComputerPrimitive,
        stop: &EmergencyStop,
        idempotency_key: &str,
    ) -> Result<PrimitiveOutcome, String>;
}

/// Enforces per-session opt-in before Level 2 mouse/keyboard input on non-allowlisted apps.
#[derive(Default)]
pub struct UnfamiliarAppSessionGate {
    opted_in_exes: Mutex<HashSet<String>>,
}

impl UnfamiliarAppSessionGate {
    pub fn new() -> Self {
        Self::default()
    }

    /// Explicitly opt an unfamiliar application executable in for the *current session only*.
    pub fn approve_for_session(&self, exe_name: &str) {
        let key = exe_name.trim().to_ascii_lowercase();
        if !key.is_empty() {
            self.opted_in_exes
                .lock()
                .expect("opted_in_exes mutex poisoned")
                .insert(key);
        }
    }

    pub fn revoke_for_session(&self, exe_name: &str) {
        let key = exe_name.trim().to_ascii_lowercase();
        self.opted_in_exes
            .lock()
            .expect("opted_in_exes mutex poisoned")
            .remove(&key);
    }

    pub fn clear_session(&self) {
        self.opted_in_exes
            .lock()
            .expect("opted_in_exes mutex poisoned")
            .clear();
    }

    pub fn is_allowed_this_session(&self, exe_name: &str, is_builtin_allowlisted: bool) -> bool {
        if is_builtin_allowlisted {
            return true;
        }
        let key = exe_name.trim().to_ascii_lowercase();
        self.opted_in_exes
            .lock()
            .expect("opted_in_exes mutex poisoned")
            .contains(&key)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capability_profile_adapts_across_hardware_tiers() {
        assert_eq!(CapabilityProfile::recommend(Some(4.0), false), CapabilityProfile::Basic);
        assert_eq!(CapabilityProfile::recommend(None, false), CapabilityProfile::Basic);
        assert_eq!(CapabilityProfile::recommend(Some(16.0), false), CapabilityProfile::Balanced);
        assert_eq!(CapabilityProfile::recommend(Some(16.0), true), CapabilityProfile::Advanced);
        assert_eq!(CapabilityProfile::recommend(Some(32.0), false), CapabilityProfile::Advanced);
    }

    #[test]
    fn emergency_stop_and_task_terminal_states_work() {
        let stop = EmergencyStop::new();
        assert!(!stop.is_stopped());
        stop.trigger();
        assert!(stop.is_stopped());
        stop.reset();
        assert!(!stop.is_stopped());

        assert!(!TaskState::Executing.is_terminal());
        assert!(!TaskState::Paused.is_terminal());
        assert!(TaskState::Completed.is_terminal());
        assert!(TaskState::Cancelled.is_terminal());
        assert!(TaskState::Failed.is_terminal());
    }

    #[test]
    fn unfamiliar_app_gate_requires_per_session_opt_in() {
        let gate = UnfamiliarAppSessionGate::new();
        assert!(gate.is_allowed_this_session("notepad.exe", true));
        assert!(!gate.is_allowed_this_session("blender.exe", false));

        gate.approve_for_session("Blender.exe");
        assert!(gate.is_allowed_this_session("blender.exe", false));

        gate.clear_session();
        assert!(!gate.is_allowed_this_session("blender.exe", false));
    }
}
