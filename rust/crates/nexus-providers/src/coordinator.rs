//! Single-slot atomic generation coordinator & quarantine guard (Stage R4).
//!
//! Mirrors `backend/app/services/ai/coordinator.py`:
//! - Short-lived internal `tokio::sync::Mutex` protects only state transitions.
//! - Long-lived reservation ownership is represented by explicit state fields.
//! - Unresolved upstream / startup recovery quarantine fails closed until cleared
//!   by authoritative termination confirmation.

use std::sync::{Arc, Mutex};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CoordinatorError {
    RecoveryIncomplete,
    Quarantined(String),
    Busy {
        active_provider: String,
        active_model: String,
        active_operation: String,
    },
}

#[derive(Debug)]
struct CoordinatorState {
    is_active: bool,
    active_provider: Option<String>,
    active_model: Option<String>,
    active_operation: Option<String>,
    unresolved_hold: bool,
    unresolved_reason: Option<String>,
    recovery_completed: bool,
}

/// Process-wide single-slot coordinator shared across all local AI providers.
#[derive(Clone)]
pub struct GenerationCoordinator {
    state: Arc<Mutex<CoordinatorState>>,
}

impl GenerationCoordinator {
    pub fn new(recovery_completed: bool) -> Self {
        Self {
            state: Arc::new(Mutex::new(CoordinatorState {
                is_active: false,
                active_provider: None,
                active_model: None,
                active_operation: None,
                unresolved_hold: false,
                unresolved_reason: None,
                recovery_completed,
            })),
        }
    }

    pub fn is_locked(&self) -> bool {
        let s = self.state.lock().expect("coordinator mutex poisoned");
        s.is_active || s.unresolved_hold || !s.recovery_completed
    }

    pub fn is_quarantined(&self) -> bool {
        let s = self.state.lock().expect("coordinator mutex poisoned");
        s.unresolved_hold || !s.recovery_completed
    }

    pub fn mark_recovery_complete(&self) {
        let mut s = self.state.lock().expect("coordinator mutex poisoned");
        s.recovery_completed = true;
    }

    pub fn set_quarantine(&self, reason: impl Into<String>) {
        let mut s = self.state.lock().expect("coordinator mutex poisoned");
        s.unresolved_hold = true;
        s.unresolved_reason = Some(reason.into());
    }

    pub fn clear_quarantine_verified(&self) {
        let mut s = self.state.lock().expect("coordinator mutex poisoned");
        s.unresolved_hold = false;
        s.unresolved_reason = None;
    }

    /// Atomically claim the single generation slot.
    pub fn try_acquire(
        &self,
        provider_id: &str,
        model_id: &str,
        operation: &str,
    ) -> Result<GenerationLease, CoordinatorError> {
        let mut s = self.state.lock().expect("coordinator mutex poisoned");
        if !s.recovery_completed {
            return Err(CoordinatorError::RecoveryIncomplete);
        }
        if s.unresolved_hold {
            return Err(CoordinatorError::Quarantined(
                s.unresolved_reason
                    .clone()
                    .unwrap_or_else(|| "Unresolved upstream operation.".to_string()),
            ));
        }
        if s.is_active {
            return Err(CoordinatorError::Busy {
                active_provider: s.active_provider.clone().unwrap_or_default(),
                active_model: s.active_model.clone().unwrap_or_default(),
                active_operation: s.active_operation.clone().unwrap_or_default(),
            });
        }
        s.is_active = true;
        s.active_provider = Some(provider_id.to_string());
        s.active_model = Some(model_id.to_string());
        s.active_operation = Some(operation.to_string());
        Ok(GenerationLease {
            coord: self.clone(),
            released: false,
            keep_quarantine: false,
        })
    }
}

/// RAII lease guarding the active generation slot.
/// Dropping without calling [`Self::mark_unresolved`] releases the slot cleanly.
pub struct GenerationLease {
    coord: GenerationCoordinator,
    released: bool,
    keep_quarantine: bool,
}

impl GenerationLease {
    /// Convert this active lease into a fail-closed quarantine hold when upstream
    /// completion/cancellation cannot be authoritatively confirmed.
    pub fn mark_unresolved(mut self, reason: impl Into<String>) {
        self.keep_quarantine = true;
        let mut s = self.coord.state.lock().expect("coordinator mutex poisoned");
        s.is_active = false;
        s.active_provider = None;
        s.active_model = None;
        s.active_operation = None;
        s.unresolved_hold = true;
        s.unresolved_reason = Some(reason.into());
        self.released = true;
    }
}

impl Drop for GenerationLease {
    fn drop(&mut self) {
        if self.released || self.keep_quarantine {
            return;
        }
        let mut s = self.coord.state.lock().expect("coordinator mutex poisoned");
        s.is_active = false;
        s.active_provider = None;
        s.active_model = None;
        s.active_operation = None;
        self.released = true;
    }
}
