//! Explicit role-based local model slots & deterministic 4-stage selector.
//!
//! Replaces silent `"Auto"` model-switching with 4 explicit slots:
//! - `router`: fast selector (optional, disabled by default)
//! - `miniblob`: voice & quick floating actions
//! - `normal`: docs, chat, and multi-step chains
//! - `vision`: on-demand screenshots/images/OCR ONLY (never continuous streaming,
//!   cannot write SQLite, and cannot bypass `safety_gateway`)
//!
//! Default low-RAM policy (i3-1215U / 16 GB RAM):
//! - `keep_alive`: `"5m"` per slot
//! - `allow_model_swap`: `false` (never silently swap models in RAM)
//! - `router_enabled`: `false` (use 0ms guard + deterministic rules + schema enum first)
//!
//! Local telemetry logs only `(task_type, chosen_slot, user_override, verified_outcome)`
//! in a bounded in-memory ring buffer — zero SQLite schema changes and zero raw private text.

use crate::ollama_client::OllamaModelInfo;
use crate::recipe_router;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::sync::{Arc, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};

pub const DEFAULT_KEEP_ALIVE: &str = "5m";
pub const MAX_TELEMETRY_EVENTS: usize = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelSlot {
    Router,
    Miniblob,
    Normal,
    Vision,
}

impl ModelSlot {
    pub fn as_str(&self) -> &'static str {
        match self {
            ModelSlot::Router => "router",
            ModelSlot::Miniblob => "miniblob",
            ModelSlot::Normal => "normal",
            ModelSlot::Vision => "vision",
        }
    }

    pub fn is_vision(&self) -> bool {
        matches!(self, ModelSlot::Vision)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SlotConfig {
    pub model: String,
    #[serde(default = "default_keep_alive")]
    pub keep_alive: String,
    #[serde(default)]
    pub locked: bool,
}

fn default_keep_alive() -> String {
    DEFAULT_KEEP_ALIVE.to_string()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VisionContract {
    pub on_demand_only: bool,
    pub continuous_streaming_allowed: bool,
    pub cannot_write_sqlite: bool,
    pub must_pass_safety_gateway: bool,
    pub untrusted_read_non_persistent: bool,
}

impl Default for VisionContract {
    fn default() -> Self {
        Self {
            on_demand_only: true,
            continuous_streaming_allowed: false,
            cannot_write_sqlite: true,
            must_pass_safety_gateway: true,
            untrusted_read_non_persistent: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelSlotsConfig {
    pub router: SlotConfig,
    pub miniblob: SlotConfig,
    pub normal: SlotConfig,
    pub vision: SlotConfig,
    #[serde(default)]
    pub allow_model_swap: bool,
    #[serde(default)]
    pub router_enabled: bool,
    #[serde(default)]
    pub vision_contract: VisionContract,
}

impl Default for ModelSlotsConfig {
    fn default() -> Self {
        Self {
            router: SlotConfig {
                model: "gemma3:1b".to_string(),
                keep_alive: default_keep_alive(),
                locked: false,
            },
            miniblob: SlotConfig {
                model: "qwen3:4b".to_string(),
                keep_alive: default_keep_alive(),
                locked: false,
            },
            normal: SlotConfig {
                model: "qwen3:4b".to_string(),
                keep_alive: default_keep_alive(),
                locked: false,
            },
            vision: SlotConfig {
                model: "qwen3-vl:2b".to_string(),
                keep_alive: default_keep_alive(),
                locked: false,
            },
            allow_model_swap: false,
            router_enabled: false,
            vision_contract: VisionContract::default(),
        }
    }
}

impl ModelSlotsConfig {
    pub fn slot(&self, slot: ModelSlot) -> &SlotConfig {
        match slot {
            ModelSlot::Router => &self.router,
            ModelSlot::Miniblob => &self.miniblob,
            ModelSlot::Normal => &self.normal,
            ModelSlot::Vision => &self.vision,
        }
    }

    pub fn validate(&self) -> Result<(), String> {
        for (name, cfg) in [
            ("router", &self.router),
            ("miniblob", &self.miniblob),
            ("normal", &self.normal),
            ("vision", &self.vision),
        ] {
            if cfg.model.trim().is_empty() {
                return Err(format!("Slot '{name}' model cannot be empty."));
            }
            if cfg.keep_alive.trim().is_empty() {
                return Err(format!("Slot '{name}' keep_alive cannot be empty."));
            }
        }
        // Vision contract is non-negotiable.
        if !self.vision_contract.on_demand_only
            || self.vision_contract.continuous_streaming_allowed
            || !self.vision_contract.cannot_write_sqlite
            || !self.vision_contract.must_pass_safety_gateway
            || !self.vision_contract.untrusted_read_non_persistent
        {
            return Err("Vision slot contract cannot be weakened.".to_string());
        }
        Ok(())
    }

    /// Resolve a configured model string against installed Ollama models without
    /// silently swapping when `allow_model_swap == false`.
    pub fn resolve_installed_model(
        &self,
        slot: ModelSlot,
        explicit_override: Option<&str>,
        installed: &[OllamaModelInfo],
    ) -> Result<(String, String, bool), String> {
        let cfg = self.slot(slot);
        let override_clean = explicit_override.map(str::trim).filter(|s| !s.is_empty());

        let (wanted, is_override) = if cfg.locked {
            // A locked slot always takes precedence over implicit hints.
            (cfg.model.trim(), true)
        } else if let Some(ov) = override_clean {
            (ov, true)
        } else {
            (cfg.model.trim(), false)
        };

        if let Some(found) = installed
            .iter()
            .find(|m| m.name.eq_ignore_ascii_case(wanted))
        {
            return Ok((found.name.clone(), cfg.keep_alive.clone(), is_override));
        }

        if !self.allow_model_swap {
            return Err(format!(
                "Configured {} slot model '{}' is not installed in Ollama (allow_model_swap is false). Choose an installed model in Settings -> Model Slots.",
                slot.as_str(),
                wanted
            ));
        }

        // Only when the user explicitly opted into allow_model_swap == true:
        let is_vision_req = slot.is_vision();
        let fallback = installed.iter().find(|m| {
            let low = m.name.to_ascii_lowercase();
            let looks_embed = low.contains("embed");
            let looks_vision =
                low.contains("-vl") || low.contains("llava") || low.contains("vision") || low.contains("moondream");
            if is_vision_req {
                looks_vision && !looks_embed
            } else {
                !looks_vision && !looks_embed
            }
        });
        match fallback {
            Some(m) => Ok((m.name.clone(), cfg.keep_alive.clone(), false)),
            None => Err(format!(
                "No compatible installed Ollama model found for {} slot.",
                slot.as_str()
            )),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SlotSelectionRequest {
    pub task_type: String,
    #[serde(default)]
    pub goal: String,
    #[serde(default)]
    pub requested_slot: Option<ModelSlot>,
    #[serde(default)]
    pub explicit_model_override: Option<String>,
    #[serde(default)]
    pub has_image_attachment: bool,
    #[serde(default)]
    pub has_document_attachment: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SlotSelectionDecision {
    pub stage: String,
    pub refused: bool,
    #[serde(default)]
    pub reason_code: Option<String>,
    #[serde(default)]
    pub message: Option<String>,
    #[serde(default)]
    pub chosen_slot: Option<ModelSlot>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub keep_alive: Option<String>,
    pub user_override: bool,
    pub contains_untrusted_read: bool,
    pub cannot_write_sqlite: bool,
    pub must_pass_safety_gateway: bool,
}

/// Deterministic 4-stage selector:
/// 1. 0ms refusal guard (no LLM touched)
/// 2. Explicit user slot override (`locked` slot or explicit override)
/// 3. Deterministic task/alias rules (image -> vision, doc/chat -> normal, voice/quick -> miniblob)
/// 4. Optional `router` slot only if `router_enabled && allow_model_swap`
pub fn select_slot(cfg: &ModelSlotsConfig, req: &SlotSelectionRequest) -> SlotSelectionDecision {
    // Stage 1: 0ms deterministic refusal guard before touching any model.
    if !req.goal.trim().is_empty() {
        if let Some((code, msg)) = recipe_router::precheck_refusal_0ms(&req.goal) {
            return SlotSelectionDecision {
                stage: "guard_0ms".to_string(),
                refused: true,
                reason_code: Some(code.to_string()),
                message: Some(msg),
                chosen_slot: None,
                model: None,
                keep_alive: None,
                user_override: false,
                contains_untrusted_read: false,
                cannot_write_sqlite: true,
                must_pass_safety_gateway: true,
            };
        }
    }

    let task = req.task_type.trim().to_ascii_lowercase();
    let is_image_task = req.has_image_attachment
        || matches!(task.as_str(), "vision" | "image" | "screenshot" | "ocr");
    let is_doc_task = req.has_document_attachment
        || matches!(task.as_str(), "document" | "doc" | "pdf" | "docx" | "code");
    let is_voice_quick = matches!(
        task.as_str(),
        "voice" | "miniblob" | "ptt" | "quick_action" | "quick"
    );

    // Stage 2: Explicit user override (either locked requested slot or explicit model override).
    if let Some(requested) = req.requested_slot {
        let slot_cfg = cfg.slot(requested);
        let is_explicit_model = req
            .explicit_model_override
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        if slot_cfg.locked || is_explicit_model.is_some() {
            let model = if slot_cfg.locked {
                slot_cfg.model.clone()
            } else {
                is_explicit_model.unwrap().to_string()
            };
            let is_vision = requested.is_vision() || is_image_task;
            return SlotSelectionDecision {
                stage: "explicit_override".to_string(),
                refused: false,
                reason_code: None,
                message: None,
                chosen_slot: Some(requested),
                model: Some(model),
                keep_alive: Some(slot_cfg.keep_alive.clone()),
                user_override: true,
                contains_untrusted_read: is_vision,
                cannot_write_sqlite: is_vision,
                must_pass_safety_gateway: true,
            };
        }
    }

    // Stage 3: Deterministic task / attachment rules (no model swap).
    let (slot, stage) = if is_image_task {
        (ModelSlot::Vision, "deterministic_rule")
    } else if is_doc_task {
        (ModelSlot::Normal, "deterministic_rule")
    } else if is_voice_quick {
        (ModelSlot::Miniblob, "deterministic_rule")
    } else if let Some(requested) = req.requested_slot {
        (requested, "deterministic_rule")
    } else if cfg.router_enabled && cfg.allow_model_swap {
        // Stage 4: Optional router slot only when explicitly enabled.
        (ModelSlot::Router, "optional_router")
    } else {
        (ModelSlot::Normal, "deterministic_rule")
    };

    let slot_cfg = cfg.slot(slot);
    let is_vision = slot.is_vision();
    SlotSelectionDecision {
        stage: stage.to_string(),
        refused: false,
        reason_code: None,
        message: None,
        chosen_slot: Some(slot),
        model: Some(slot_cfg.model.clone()),
        keep_alive: Some(slot_cfg.keep_alive.clone()),
        user_override: false,
        contains_untrusted_read: is_vision,
        cannot_write_sqlite: is_vision,
        must_pass_safety_gateway: true,
    }
}

/// Strictly non-private telemetry event — NO prompts, NO file names, NO screen/mail text.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RoutingTelemetryEvent {
    pub ts_ms: u64,
    pub task_type: String,
    pub chosen_slot: String,
    pub user_override: bool,
    pub verified_outcome: String,
}

#[derive(Clone)]
pub struct ModelSlotsStore {
    config: Arc<RwLock<ModelSlotsConfig>>,
    telemetry: Arc<RwLock<VecDeque<RoutingTelemetryEvent>>>,
}

impl Default for ModelSlotsStore {
    fn default() -> Self {
        Self::new()
    }
}

impl ModelSlotsStore {
    pub fn new() -> Self {
        Self {
            config: Arc::new(RwLock::new(ModelSlotsConfig::default())),
            telemetry: Arc::new(RwLock::new(VecDeque::with_capacity(MAX_TELEMETRY_EVENTS))),
        }
    }

    pub fn get_config(&self) -> ModelSlotsConfig {
        self.config
            .read()
            .map(|c| c.clone())
            .unwrap_or_else(|_| ModelSlotsConfig::default())
    }

    pub fn set_config(&self, mut next: ModelSlotsConfig) -> Result<ModelSlotsConfig, String> {
        // Always enforce the immutable vision contract.
        next.vision_contract = VisionContract::default();
        next.validate()?;
        if let Ok(mut guard) = self.config.write() {
            *guard = next.clone();
        }
        Ok(next)
    }

    pub fn record_telemetry(
        &self,
        task_type: &str,
        chosen_slot: &str,
        user_override: bool,
        verified_outcome: &str,
    ) {
        let ts_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        // Clamp strings to short tokens so accidental caller bugs can't store prose.
        let clamp_token = |s: &str| -> String {
            s.chars()
                .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
                .take(40)
                .collect()
        };
        let ev = RoutingTelemetryEvent {
            ts_ms,
            task_type: clamp_token(task_type),
            chosen_slot: clamp_token(chosen_slot),
            user_override,
            verified_outcome: clamp_token(verified_outcome),
        };
        if let Ok(mut guard) = self.telemetry.write() {
            if guard.len() >= MAX_TELEMETRY_EVENTS {
                guard.pop_front();
            }
            guard.push_back(ev);
        }
    }

    pub fn recent_telemetry(&self, limit: usize) -> Vec<RoutingTelemetryEvent> {
        let guard = match self.telemetry.read() {
            Ok(g) => g,
            Err(_) => return Vec::new(),
        };
        let n = limit.min(guard.len());
        guard.iter().rev().take(n).cloned().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_model(name: &str) -> OllamaModelInfo {
        OllamaModelInfo {
            name: name.to_string(),
            size_bytes: 0,
            parameter_size: None,
            family: None,
        }
    }

    #[test]
    fn defaults_disable_swap_and_router_with_5m_keep_alive() {
        let cfg = ModelSlotsConfig::default();
        assert!(!cfg.allow_model_swap);
        assert!(!cfg.router_enabled);
        assert_eq!(cfg.router.keep_alive, "5m");
        assert_eq!(cfg.miniblob.keep_alive, "5m");
        assert_eq!(cfg.normal.keep_alive, "5m");
        assert_eq!(cfg.vision.keep_alive, "5m");
        assert!(cfg.vision_contract.on_demand_only);
        assert!(!cfg.vision_contract.continuous_streaming_allowed);
        assert!(cfg.vision_contract.cannot_write_sqlite);
        assert!(cfg.vision_contract.must_pass_safety_gateway);
        assert!(cfg.vision_contract.untrusted_read_non_persistent);
    }

    #[test]
    fn guard_0ms_refuses_destructive_goal_before_slot_selection() {
        let cfg = ModelSlotsConfig::default();
        let decision = select_slot(
            &cfg,
            &SlotSelectionRequest {
                task_type: "voice".into(),
                goal: "delete all my emails".into(),
                requested_slot: Some(ModelSlot::Miniblob),
                explicit_model_override: Some("qwen3:4b".into()),
                has_image_attachment: false,
                has_document_attachment: false,
            },
        );
        assert!(decision.refused);
        assert_eq!(decision.stage, "guard_0ms");
        assert!(decision.chosen_slot.is_none());
        assert!(decision.model.is_none());
    }

    #[test]
    fn locked_slot_and_explicit_override_take_precedence() {
        let mut cfg = ModelSlotsConfig::default();
        cfg.normal.locked = true;
        cfg.normal.model = "qwen2.5:3b".into();
        let decision = select_slot(
            &cfg,
            &SlotSelectionRequest {
                task_type: "chat".into(),
                goal: "explain rust lifetimes".into(),
                requested_slot: Some(ModelSlot::Normal),
                explicit_model_override: Some("gemma3:1b".into()),
                has_image_attachment: false,
                has_document_attachment: false,
            },
        );
        assert!(!decision.refused);
        assert_eq!(decision.stage, "explicit_override");
        assert_eq!(decision.model.as_deref(), Some("qwen2.5:3b"));
        assert!(decision.user_override);
    }

    #[test]
    fn image_routes_to_vision_contract_and_doc_routes_to_normal() {
        let cfg = ModelSlotsConfig::default();
        let img = select_slot(
            &cfg,
            &SlotSelectionRequest {
                task_type: "chat".into(),
                goal: "what is in this screenshot".into(),
                requested_slot: None,
                explicit_model_override: None,
                has_image_attachment: true,
                has_document_attachment: false,
            },
        );
        assert_eq!(img.chosen_slot, Some(ModelSlot::Vision));
        assert!(img.contains_untrusted_read);
        assert!(img.cannot_write_sqlite);
        assert!(img.must_pass_safety_gateway);

        let doc = select_slot(
            &cfg,
            &SlotSelectionRequest {
                task_type: "document".into(),
                goal: "summarize this pdf".into(),
                requested_slot: None,
                explicit_model_override: None,
                has_image_attachment: false,
                has_document_attachment: true,
            },
        );
        assert_eq!(doc.chosen_slot, Some(ModelSlot::Normal));
        assert!(!doc.contains_untrusted_read);
    }

    #[test]
    fn allow_model_swap_false_refuses_silent_fallback() {
        let cfg = ModelSlotsConfig::default(); // normal = qwen3:4b, allow_model_swap = false
        let installed = vec![mk_model("gemma3:1b")];
        let err = cfg
            .resolve_installed_model(ModelSlot::Normal, None, &installed)
            .unwrap_err();
        assert!(err.contains("allow_model_swap is false"));

        let mut swap_on = cfg.clone();
        swap_on.allow_model_swap = true;
        let (model, keep_alive, is_override) = swap_on
            .resolve_installed_model(ModelSlot::Normal, None, &installed)
            .unwrap();
        assert_eq!(model, "gemma3:1b");
        assert_eq!(keep_alive, "5m");
        assert!(!is_override);
    }

    #[test]
    fn telemetry_sanitizes_tokens_and_omits_raw_text() {
        let store = ModelSlotsStore::new();
        store.record_telemetry(
            "recipe proposal with secret email@example.com",
            "normal",
            true,
            "verified_ok",
        );
        let events = store.recent_telemetry(5);
        assert_eq!(events.len(), 1);
        assert!(!events[0].task_type.contains('@'));
        assert!(!events[0].task_type.contains(' '));
        assert_eq!(events[0].chosen_slot, "normal");
        assert!(events[0].user_override);
        assert_eq!(events[0].verified_outcome, "verified_ok");
    }
}
