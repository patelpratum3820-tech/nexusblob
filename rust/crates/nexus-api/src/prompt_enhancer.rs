//! Two-AI Prompt Enhancer & Automatic 3B+ Model Selector.
//!
//! When a user types an action prompt (e.g. "open spotify and play star boy song"):
//!   1. Auto-selects an installed local model >= 3B parameters (or higher if preferred)
//!      as the `executor_model`.
//!   2. Uses the smallest installed local model (with a fast deterministic fallback)
//!      as the `enhancer_model` to expand the short prompt into a detailed,
//!      step-by-step execution brief so the larger 3B+ model makes fewer mistakes.
//!
//! Security invariant: Enhancement is strictly advisory (`advisory_only: true`).
//! It never grants permissions, never runs shell commands, and never bypasses the
//! Rust Safety Gateway or allowlists.

use crate::ollama_client::{self, OllamaChatMessage, OllamaChatRequest, OllamaModelInfo};
use serde::{Deserialize, Serialize};

const MIN_ACTION_PARAMS_B: f64 = 3.0;
const RAM_SAFETY_RESERVE_GB: f64 = 0.0;

pub fn is_vision_only_model(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    n.contains("-vl") || n.contains("moondream") || n.contains("llava") || n.contains("vision")
}

/// Estimate runtime RAM needed for a local model (including KV/context overhead).
pub fn estimate_model_ram_gb(model: &OllamaModelInfo, params_b: Option<f64>) -> f64 {
    if model.size_bytes > 0 {
        let disk_gb = (model.size_bytes as f64) / 1_000_000_000.0;
        return (disk_gb * 1.25).max(0.4);
    }
    match params_b {
        Some(p) => (p * 0.75 + 0.5).max(0.4),
        None => 2.5,
    }
}

fn fits_in_ram(model: &OllamaModelInfo, params_b: Option<f64>, available_ram_gb: Option<f64>) -> bool {
    match available_ram_gb {
        Some(avail) => {
            let budget = (avail - RAM_SAFETY_RESERVE_GB).max(0.0);
            estimate_model_ram_gb(model, params_b) <= budget
        }
        None => true,
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct EnhancePromptRequest {
    pub prompt: String,
    pub preferred_model: Option<String>,
    #[serde(default = "default_true")]
    pub use_small_model: bool,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TwoAiModelSelection {
    pub is_action_prompt: bool,
    pub enhancer_model: Option<String>,
    pub executor_model: Option<String>,
    pub executor_param_billions: Option<f64>,
    pub meets_3b_minimum: bool,
    pub auto_switched: bool,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EnhancedPromptResponse {
    pub original_prompt: String,
    pub enhanced_prompt: String,
    pub steps: Vec<String>,
    pub is_action_prompt: bool,
    pub model_selection: TwoAiModelSelection,
    pub used_small_model: bool,
    pub advisory_only: bool,
    pub engine: String,
}

/// Detect whether a user prompt is an action/automation request that benefits
/// from the 2-AI flow and a 3B+ parameter model.
pub fn is_action_prompt(prompt: &str) -> bool {
    let lower = prompt.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return false;
    }
    const ACTION_TRIGGERS: &[&str] = &[
        "open ", "play ", "search ", "watch ", "listen ", "launch ", "start ",
        "go to ", "click ", "scroll ", "type ", "navigate ", "find ", "press ",
    ];
    lower == "open"
        || lower == "play"
        || ACTION_TRIGGERS.iter().any(|t| lower.contains(t))
}

/// Parse parameter count in billions (e.g. "0.5B" -> 0.5, "qwen2.5:3b" -> 3.0).
pub fn parse_param_billions(model: &OllamaModelInfo) -> Option<f64> {
    if let Some(ref ps) = model.parameter_size {
        if let Some(val) = parse_b_token(ps) {
            return Some(val);
        }
    }
    parse_b_token(&model.name)
}

fn parse_b_token(raw: &str) -> Option<f64> {
    let lower = raw.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    for i in 0..bytes.len() {
        if bytes[i] == b'b' {
            // Check trailing boundary (end, space, -, _, :, /).
            let next_ok = i + 1 == bytes.len()
                || !bytes[i + 1].is_ascii_alphanumeric();
            if !next_ok {
                continue;
            }
            // Walk backwards across digits and optional single '.'.
            let mut start = i;
            let mut saw_digit = false;
            let mut saw_dot = false;
            while start > 0 {
                let c = bytes[start - 1];
                if c.is_ascii_digit() {
                    saw_digit = true;
                    start -= 1;
                } else if c == b'.' && !saw_dot {
                    saw_dot = true;
                    start -= 1;
                } else {
                    break;
                }
            }
            if saw_digit {
                // Ensure the char before the number is a separator or start of string.
                let prev_ok = start == 0
                    || matches!(bytes[start - 1], b':' | b'-' | b'_' | b' ' | b'/' | b'(');
                if prev_ok {
                    if let Ok(num) = lower[start..i].parse::<f64>() {
                        if num > 0.0 && num < 500.0 {
                            return Some(num);
                        }
                    }
                }
            }
        }
    }
    None
}

/// Choose the smallest installed local model as the prompt enhancer and an
/// installed 3B+ model (or higher if preferred) as the executor.
pub fn select_two_ai_models(
    installed: &[OllamaModelInfo],
    prompt: &str,
    preferred_executor: Option<&str>,
) -> TwoAiModelSelection {
    select_two_ai_models_hw(installed, prompt, preferred_executor, None)
}

/// Hardware-aware 2-AI model selector: respects available RAM reserve, never picks
/// vision-only models for text/action planning, and explains limitations clearly.
pub fn select_two_ai_models_hw(
    installed: &[OllamaModelInfo],
    prompt: &str,
    preferred_executor: Option<&str>,
    available_ram_gb: Option<f64>,
) -> TwoAiModelSelection {
    let action = is_action_prompt(prompt);
    let preferred = preferred_executor
        .map(str::trim)
        .filter(|s| !s.is_empty());

    if installed.is_empty() {
        return TwoAiModelSelection {
            is_action_prompt: action,
            enhancer_model: None,
            executor_model: preferred.map(ToString::to_string),
            executor_param_billions: None,
            meets_3b_minimum: false,
            auto_switched: false,
            reason: "No local Ollama models detected; using deterministic step brief.".into(),
        };
    }

    // Rank installed models by parsed parameter size (fallback: byte size).
    let mut ranked: Vec<(&OllamaModelInfo, Option<f64>)> = installed
        .iter()
        .map(|m| (m, parse_param_billions(m)))
        .collect();
    ranked.sort_by(|a, b| match (a.1, b.1) {
        (Some(pa), Some(pb)) => pa.partial_cmp(&pb).unwrap_or(std::cmp::Ordering::Equal),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => a.0.size_bytes.cmp(&b.0.size_bytes),
    });

    let enhancer = ranked
        .iter()
        .find(|(m, _)| !is_vision_only_model(&m.name))
        .map(|(m, _)| m.name.clone());

    let text_models: Vec<(&OllamaModelInfo, Option<f64>)> = ranked
        .iter()
        .copied()
        .filter(|(m, _)| !is_vision_only_model(&m.name))
        .collect();
    let candidates = if text_models.is_empty() {
        &ranked
    } else {
        &text_models
    };

    if !action {
        let chosen = preferred
            .and_then(|p| candidates.iter().find(|(m, _)| m.name == p))
            .copied()
            .unwrap_or_else(|| candidates[0]);
        let meets = chosen.1.map(|b| b >= MIN_ACTION_PARAMS_B).unwrap_or(false);
        return TwoAiModelSelection {
            is_action_prompt: false,
            enhancer_model: enhancer,
            executor_model: Some(chosen.0.name.clone()),
            executor_param_billions: chosen.1,
            meets_3b_minimum: meets,
            auto_switched: false,
            reason: "Regular chat prompt; keeping current model.".into(),
        };
    }

    // Action prompt: keep user's preferred non-vision model if it is installed, >= 3B, and fits RAM.
    if let Some(p) = preferred {
        if let Some((m, params)) = candidates.iter().find(|(m, _)| m.name == p).copied() {
            if params.map(|b| b >= MIN_ACTION_PARAMS_B).unwrap_or(false)
                && fits_in_ram(m, params, available_ram_gb)
            {
                return TwoAiModelSelection {
                    is_action_prompt: true,
                    enhancer_model: enhancer,
                    executor_model: Some(m.name.clone()),
                    executor_param_billions: params,
                    meets_3b_minimum: true,
                    auto_switched: false,
                    reason: format!("Preferred model '{}' already meets the 3B+ action tier and fits free RAM.", m.name),
                };
            }
        }
    }

    // Otherwise auto-select the smallest installed non-vision >= 3B model that fits RAM.
    if let Some((m, params)) = candidates
        .iter()
        .find(|(m, p)| {
            p.map(|b| b >= MIN_ACTION_PARAMS_B).unwrap_or(false)
                && fits_in_ram(m, *p, available_ram_gb)
        })
        .copied()
    {
        let switched = preferred.map(|p| p != m.name).unwrap_or(true);
        return TwoAiModelSelection {
            is_action_prompt: true,
            enhancer_model: enhancer,
            executor_model: Some(m.name.clone()),
            executor_param_billions: params,
            meets_3b_minimum: true,
            auto_switched: switched,
            reason: format!(
                "Auto-switched to '{}' ({:.1}B) — fits safely within available RAM.",
                m.name,
                params.unwrap_or(MIN_ACTION_PARAMS_B)
            ),
        };
    }

    // RAM-safe fallback: pick the largest non-vision model that actually fits RAM.
    if let Some((m, params)) = candidates
        .iter()
        .rev()
        .find(|(m, p)| fits_in_ram(m, *p, available_ram_gb))
        .copied()
    {
        let switched = preferred.map(|p| p != m.name).unwrap_or(true);
        let ram_note = match available_ram_gb {
            Some(avail) => format!(
                " (free RAM {avail:.2} GB, reserve {RAM_SAFETY_RESERVE_GB:.1} GB)"
            ),
            None => String::new(),
        };
        return TwoAiModelSelection {
            is_action_prompt: true,
            enhancer_model: enhancer,
            executor_model: Some(m.name.clone()),
            executor_param_billions: params,
            meets_3b_minimum: false,
            auto_switched: switched,
            reason: format!(
                "No 3B+ model fits safely right now{ram_note}; using '{}' as RAM-safe fallback.",
                m.name
            ),
        };
    }

    // Last resort when free RAM is below every installed model's estimate.
    let smallest = candidates.first().copied().unwrap();
    TwoAiModelSelection {
        is_action_prompt: true,
        enhancer_model: enhancer,
        executor_model: Some(smallest.0.name.clone()),
        executor_param_billions: smallest.1,
        meets_3b_minimum: false,
        auto_switched: preferred.map(|p| p != smallest.0.name).unwrap_or(true),
        reason: format!(
            "Free RAM is too low for all installed models; selecting smallest '{}' with caution.",
            smallest.0.name
        ),
    }
}

/// Extract a clean target phrase after "play " / "search " / "watch ".
fn extract_media_query(lower: &str) -> Option<String> {
    for marker in ["play ", "search for ", "search ", "watch ", "listen to "] {
        if let Some(idx) = lower.find(marker) {
            let mut q = lower[idx + marker.len()..].trim().to_string();
            for suffix in [" song", " video", " on spotify", " on youtube", " in youtube"] {
                if q.ends_with(suffix) {
                    q = q[..q.len() - suffix.len()].trim().to_string();
                }
            }
            if !q.is_empty() {
                return Some(q);
            }
        }
    }
    None
}

/// Build a clear, deterministic step-by-step execution brief so even without a
/// small model call (or when offline), the 3B+ model gets rich context.
pub fn build_deterministic_steps(prompt: &str) -> (Vec<String>, String) {
    let lower = prompt.trim().to_ascii_lowercase();
    let query = extract_media_query(&lower);

    let steps = if lower.contains("spotify") {
        let q = query.unwrap_or_else(|| "requested song".into());
        vec![
            "Open Spotify (installed app or https://open.spotify.com in the browser).".into(),
            "Wait until the Spotify interface finishes loading.".into(),
            "Locate and click the Search bar (or press Ctrl+K / Ctrl+L).".into(),
            format!("Type the exact search query: \"{q}\" and press Enter."),
            format!("Inspect the search results and select the exact song matching \"{q}\"."),
            "Click the Play button on the matching track.".into(),
            "Verify that playback started (pause button / progress bar moving) and report the result.".into(),
        ]
    } else if lower.contains("youtube") {
        let q = query.unwrap_or_else(|| "requested video".into());
        vec![
            "Open YouTube (https://www.youtube.com in the browser).".into(),
            "Wait until the homepage search box is visible.".into(),
            "Locate and click the YouTube Search bar.".into(),
            format!("Type the exact search query: \"{q}\" and press Enter."),
            format!("Inspect the loaded video results and click the best matching video for \"{q}\"."),
            "Verify the video page opened and playback started, then report the result.".into(),
        ]
    } else if let Some(q) = query {
        vec![
            "Identify the target app or website requested by the user.".into(),
            "Open the target safely using an allowlisted launcher or HTTPS URL.".into(),
            "Locate and focus the search bar using accessibility/DOM first, then visual fallback.".into(),
            format!("Type \"{q}\" and submit the search."),
            format!("Select the matching result for \"{q}\" and perform the requested play/open action."),
            "Verify the resulting screen state before reporting completion.".into(),
        ]
    } else if lower.contains("open ") {
        vec![
            "Identify the exact application or HTTPS website requested by the user.".into(),
            "Check the allowlist/app registry and launch it safely (no arbitrary shell commands).".into(),
            "Wait for the window or page to appear and verify it opened successfully.".into(),
            "Report the actual result to the user.".into(),
        ]
    } else {
        vec![
            format!("Understand the user's goal clearly: \"{}\"", prompt.trim()),
            "Respond accurately using only verified information and safe allowlisted actions.".into(),
        ]
    };

    let brief = format!(
        "User Goal: {}\n\nDetailed Step-by-Step Plan (advisory only):\n{}\n\nSafety Rule: Use allowlisted launchers, HTTPS URLs, and controlled UI actions only. Never run unrestricted shell commands or bypass confirmation for sensitive actions.",
        prompt.trim(),
        steps
            .iter()
            .enumerate()
            .map(|(i, s)| format!("{}. {}", i + 1, s))
            .collect::<Vec<_>>()
            .join("\n")
    );

    (steps, brief)
}

/// Run the full 2-AI prompt enhancement flow:
/// small installed model refines the brief -> larger 3B+ installed model executes.
pub async fn enhance_prompt(req: &EnhancePromptRequest) -> EnhancedPromptResponse {
    let original = req.prompt.trim().to_string();
    let addr = ollama_client::configured_ollama_addr();
    let installed = ollama_client::list_installed_models(&addr)
        .await
        .unwrap_or_default();

    #[cfg(windows)]
    let avail_ram = nexus_resource::sample_host_memory().ram_available_gb;
    #[cfg(not(windows))]
    let avail_ram = None;
    let selection = select_two_ai_models_hw(
        &installed,
        &original,
        req.preferred_model.as_deref(),
        avail_ram,
    );
    let (steps, deterministic_brief) = build_deterministic_steps(&original);

    let mut used_small_model = false;
    let mut enhanced = deterministic_brief.clone();

    if req.use_small_model && selection.is_action_prompt {
        if let Some(ref enhancer) = selection.enhancer_model {
            // Only invoke the small enhancer separately when it differs from the executor
            // (or when it is lightweight <= 2B) so we keep RAM/latency low on laptops.
            let sys_prompt = "You are a concise prompt-enhancer assistant for a desktop AI agent. \
Rewrite the user's short command into clear, numbered, concrete UI steps (open app/URL, \
focus search bar, type exact query, select matching result, click play/verify). \
Do NOT invent shell commands, passwords, or extra risky actions. Keep it under 120 words.";
            let chat_req = OllamaChatRequest {
                model: enhancer.clone(),
                messages: vec![
                    OllamaChatMessage {
                        role: "system".into(),
                        content: sys_prompt.into(),
                    },
                    OllamaChatMessage {
                        role: "user".into(),
                        content: format!(
                            "Short user request: {original}\nDraft steps:\n{deterministic_brief}"
                        ),
                    },
                ],
                stream: false,
                format: None,
            };
            if let Ok(resp) = ollama_client::chat_once(&addr, &chat_req).await {
                let text = resp.content.trim();
                if !text.is_empty() {
                    enhanced = format!(
                        "{text}\n\n(Refined by small helper model '{enhancer}' for executor '{}')",
                        selection.executor_model.as_deref().unwrap_or("default")
                    );
                    used_small_model = true;
                }
            }
        }
    }

    EnhancedPromptResponse {
        original_prompt: original,
        enhanced_prompt: enhanced,
        steps,
        is_action_prompt: selection.is_action_prompt,
        model_selection: selection,
        used_small_model,
        advisory_only: true,
        engine: "rust".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_model(name: &str, param: &str, size_bytes: u64) -> OllamaModelInfo {
        OllamaModelInfo {
            name: name.into(),
            size_bytes,
            parameter_size: Some(param.into()),
            family: None,
        }
    }

    #[test]
    fn detects_action_prompts_for_open_and_play() {
        assert!(is_action_prompt("open spotify and play star boy song"));
        assert!(is_action_prompt("play relaxing music"));
        assert!(is_action_prompt("open youtube"));
        assert!(!is_action_prompt("what is the capital of France?"));
        assert!(!is_action_prompt("explain Rust ownership rules"));
    }

    #[test]
    fn parses_parameter_billions_from_metadata_or_name() {
        assert_eq!(parse_param_billions(&mk_model("qwen2.5:0.5b", "0.5B", 1)), Some(0.5));
        assert_eq!(parse_param_billions(&mk_model("llama3.2:3b", "3.2B", 2)), Some(3.2));
        assert_eq!(
            parse_param_billions(&OllamaModelInfo {
                name: "qwen2.5:7b-instruct".into(),
                size_bytes: 3,
                parameter_size: None,
                family: None,
            }),
            Some(7.0)
        );
    }

    #[test]
    fn auto_switches_to_3b_plus_for_action_prompts_and_keeps_larger() {
        let installed = vec![
            mk_model("qwen2.5:0.5b", "0.5B", 400_000_000),
            mk_model("qwen2.5:3b", "3.1B", 1_900_000_000),
            mk_model("qwen2.5:7b", "7.6B", 4_700_000_000),
        ];

        // Small model selected -> auto-switches to 3b!
        let sel = select_two_ai_models(
            &installed,
            "open spotify and play star boy song",
            Some("qwen2.5:0.5b"),
        );
        assert!(sel.is_action_prompt);
        assert_eq!(sel.enhancer_model.as_deref(), Some("qwen2.5:0.5b"));
        assert_eq!(sel.executor_model.as_deref(), Some("qwen2.5:3b"));
        assert!(sel.meets_3b_minimum);
        assert!(sel.auto_switched);

        // User already has 7b selected -> keeps 7b!
        let keep = select_two_ai_models(
            &installed,
            "open youtube and play mr beast",
            Some("qwen2.5:7b"),
        );
        assert_eq!(keep.enhancer_model.as_deref(), Some("qwen2.5:0.5b"));
        assert_eq!(keep.executor_model.as_deref(), Some("qwen2.5:7b"));
        assert!(!keep.auto_switched);
    }

    #[test]
    fn builds_detailed_spotify_star_boy_steps() {
        let (steps, brief) = build_deterministic_steps("open spotify and play star boy song");
        assert!(steps.len() >= 5);
        assert!(brief.to_ascii_lowercase().contains("spotify"));
        assert!(brief.to_ascii_lowercase().contains("star boy"));
        assert!(brief.to_ascii_lowercase().contains("search bar"));
        assert!(brief.to_ascii_lowercase().contains("play"));
    }

    #[test]
    fn hardware_aware_selection_respects_ram_reserve_and_skips_vision_only() {
        assert!(is_vision_only_model("qwen3-vl:2b"));
        assert!(is_vision_only_model("moondream:latest"));
        let installed = vec![
            mk_model("qwen3-vl:2b", "2B", 1_900_000_000),
            mk_model("moondream:latest", "1.8B", 1_700_000_000),
            mk_model("qwen2.5:0.5b", "0.5B", 400_000_000),
            mk_model("qwen2.5:3b", "3.1B", 1_900_000_000),
            mk_model("qwen2.5:7b", "7.6B", 4_700_000_000),
        ];

        // Plenty of free RAM (8.0 GB, 0.0 GB reserve): picks 3b, never vision-only.
        let ample = select_two_ai_models_hw(
            &installed,
            "open spotify and play starboy",
            Some("qwen3-vl:2b"),
            Some(8.0),
        );
        assert_eq!(ample.executor_model.as_deref(), Some("qwen2.5:3b"));
        assert!(ample.meets_3b_minimum);
        assert!(ample.auto_switched);

        // Tight free RAM (1.2 GB budget with 0.0 GB reserve): refuses 3b (2.38 GB est), picks 0.5b!
        let tight = select_two_ai_models_hw(
            &installed,
            "open spotify and play starboy",
            Some("qwen2.5:3b"),
            Some(1.2),
        );
        assert_eq!(tight.executor_model.as_deref(), Some("qwen2.5:0.5b"));
        assert!(!tight.meets_3b_minimum);
        assert!(tight.reason.contains("RAM"));
    }
}
