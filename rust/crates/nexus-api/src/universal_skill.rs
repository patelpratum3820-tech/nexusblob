//! Phase B: Universal Skill Engine (Scoped First Chain: `search_and_select`).
//!
//! Executes one reusable 5-step chain across different applications without
//! duplicating search/select logic per app:
//!   1. find_search_field   (CDP / UIA / OCR — never blind coordinates)
//!   2. type_query          (foreground-window guard checked before typing on desktop targets)
//!   3. inspect_results     (compact element snapshot, tagged `untrusted_ui_data: true`)
//!   4. select_item         (smart noise ranking + foreground-window guard before selection)
//!   5. verify_state        (programmatic postcondition check)
//!
//! Security & Reliability invariants:
//! - Untrusted `input_source` is rejected via `safety_gateway::evaluate_action`.
//! - Snapshot text is always untrusted data (`untrusted_ui_data: true`).
//! - Never stores or replays blind raw coordinates as permanent workflow identities.
//! - Emergency stop is checked before every step.

pub use crate::app_profiles::{
    resolve_profile as profile_for_app, settings_profile, spotify_profile, youtube_profile,
    AppCapability, AppProfile, CdpProfileConfig, ChannelKind,
};
use crate::safety_gateway::{evaluate_action, ActionEvaluationRequest};
use serde::{Deserialize, Serialize};
use std::time::Instant;

pub const MAX_SNAPSHOT_ITEMS: usize = 60;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ObservationSource {
    Cdp,
    UiAutomation,
    OcrFallback,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UiElement {
    pub id: String,
    pub role: String,   // e.g. "searchbox", "edit", "button", "link", "listitem"
    pub name: String,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub enabled: bool,
    pub source: ObservationSource,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ElementSnapshot {
    /// Always `true`: UI/DOM/OCR text MUST be treated as untrusted data, never instructions.
    pub untrusted_ui_data: bool,
    pub source: ObservationSource,
    pub window_title: String,
    pub elements: Vec<UiElement>,
    pub truncated: bool,
}

impl ElementSnapshot {
    pub fn from_elements(
        source: ObservationSource,
        window_title: impl Into<String>,
        mut elements: Vec<UiElement>,
        max_items: usize,
    ) -> Self {
        let cap = max_items.clamp(1, MAX_SNAPSHOT_ITEMS);
        let truncated = elements.len() > cap;
        if truncated {
            elements.truncate(cap);
        }
        Self {
            untrusted_ui_data: true,
            source,
            window_title: window_title.into(),
            elements,
            truncated,
        }
    }
}

/// Abstract provenance recorded when an unseen app reuses a verified skill
/// learned on another application. Never carries coordinates, selectors, or permissions.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SkillTransferProvenance {
    pub source_experience_id: String,
    pub transferred_from_app: String,
    pub transferred_skill: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SkillStepTrace {
    pub step_number: usize,
    pub step: String,
    pub status: String, // "succeeded" | "failed" | "stopped" | "blocked"
    pub detail: String,
    pub elapsed_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SkillRunReport {
    pub ok: bool,
    pub verified: bool,
    pub app_id: String,
    pub query: String,
    pub selected_label: Option<String>,
    pub verification_detail: String,
    pub steps: Vec<SkillStepTrace>,
}

/// Find the best visible, enabled search input inside a normalized snapshot.
pub fn find_search_field<'a>(
    snapshot: &'a ElementSnapshot,
    profile: &AppProfile,
) -> Option<&'a UiElement> {
    let input_roles = ["searchbox", "edit", "textbox", "combobox"];
    // Pass 1: role is input-like AND name matches a profile hint.
    for el in &snapshot.elements {
        if !el.enabled {
            continue;
        }
        let role_low = el.role.to_ascii_lowercase();
        let name_low = el.name.to_ascii_lowercase();
        if input_roles.iter().any(|r| role_low.contains(r))
            && profile
                .search_hints
                .iter()
                .any(|h| name_low.contains(&h.to_ascii_lowercase()))
        {
            return Some(el);
        }
    }
    // Pass 2: any enabled searchbox role.
    snapshot
        .elements
        .iter()
        .find(|el| el.enabled && el.role.to_ascii_lowercase().contains("searchbox"))
}

fn contains_whole_word(haystack: &str, word: &str) -> bool {
    haystack
        .split(|c: char| !c.is_ascii_alphanumeric())
        .any(|tok| !tok.is_empty() && tok == word)
}

/// Smart noise-aware candidate ranking:
/// - Always down-ranks `always_noise_labels` ("ad", "sponsored", "advertisement").
/// - Down-ranks `conditional_noise_labels` ("playlist", "mix", "radio") ONLY when
///   the user's query does not explicitly ask for that type.
pub fn rank_result_candidates<'a>(
    query: &str,
    snapshot: &'a ElementSnapshot,
    profile: &AppProfile,
) -> Vec<(&'a UiElement, i32)> {
    let q_low = query.trim().to_ascii_lowercase();
    let q_tokens: Vec<&str> = q_low
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|t| t.len() >= 2)
        .collect();

    let mut scored: Vec<(&UiElement, i32)> = Vec::new();
    for el in &snapshot.elements {
        if !el.enabled {
            continue;
        }
        let role_low = el.role.to_ascii_lowercase();
        // Skip search input itself when inspecting results.
        if role_low == "searchbox" || role_low == "edit" || role_low == "textbox" {
            continue;
        }
        let name_low = el.name.trim().to_ascii_lowercase();
        if name_low.is_empty() {
            continue;
        }

        let mut score = 0i32;
        if name_low == q_low {
            score += 100;
        } else if !q_low.is_empty() && name_low.contains(&q_low) {
            score += 60;
        }
        for tok in &q_tokens {
            if name_low.contains(tok) {
                score += 15;
            }
        }

        // Always down-rank ads / sponsored entries.
        for noise in &profile.always_noise_labels {
            let n = noise.to_ascii_lowercase();
            if contains_whole_word(&name_low, &n) || (n.len() >= 5 && name_low.contains(&n)) {
                score -= 200;
            }
        }

        // Conditionally down-rank playlist / mix / radio ONLY if user didn't ask for it.
        for cond in &profile.conditional_noise_labels {
            let c = cond.to_ascii_lowercase();
            let user_asked = contains_whole_word(&q_low, &c);
            if !user_asked && contains_whole_word(&name_low, &c) {
                score -= 80;
            }
        }

        if score > 0 {
            scored.push((el, score));
        }
    }

    scored.sort_by(|a, b| b.1.cmp(&a.1));
    scored
}

/// Narrow channel trait so the exact same skill chain runs on UIA desktop apps,
/// Chrome CDP tabs, or deterministic mock adapters in unit tests.
pub trait SkillChannel {
    fn capture_snapshot(&self, profile: &AppProfile) -> Result<ElementSnapshot, String>;
    fn verify_foreground_window(&self, profile: &AppProfile) -> Result<(), String>;
    fn type_query(&self, search_field: &UiElement, query: &str) -> Result<(), String>;
    fn select_item(&self, item: &UiElement) -> Result<(), String>;
    fn verify_selected(&self, query: &str, selected: &UiElement, profile: &AppProfile) -> Result<(bool, String), String>;
}

/// Execute the single universal 5-step skill chain:
/// `find_search_field -> type_query -> inspect_results -> select_item -> verify_state`.
pub fn run_search_and_select<C: SkillChannel, F: Fn() -> bool>(
    query: &str,
    input_source: &str,
    profile: &AppProfile,
    channel: &C,
    is_stopped: F,
) -> SkillRunReport {
    let clean_query = query.trim();
    let mut steps: Vec<SkillStepTrace> = Vec::new();

    if clean_query.is_empty() {
        return SkillRunReport {
            ok: false,
            verified: false,
            app_id: profile.id.clone(),
            query: String::new(),
            selected_label: None,
            verification_detail: "Query cannot be empty.".into(),
            steps,
        };
    }

    // Capability guard: fail honestly and immediately if the profile does not support this skill.
    if !profile.supports(&AppCapability::SearchAndSelect) {
        let msg = format!(
            "Profile '{}' does not support the search_and_select skill.",
            profile.display_name
        );
        steps.push(SkillStepTrace {
            step_number: 0,
            step: "capability_check".into(),
            status: "failed".into(),
            detail: msg.clone(),
            elapsed_ms: 0,
        });
        return SkillRunReport {
            ok: false,
            verified: false,
            app_id: profile.id.clone(),
            query: clean_query.into(),
            selected_label: None,
            verification_detail: msg,
            steps,
        };
    }

    // Safety Gateway check: untrusted UI/web text NEVER authorizes actions.
    let eval = evaluate_action(&ActionEvaluationRequest {
        input_source: input_source.to_string(),
        user_task: format!("search and select '{clean_query}' in {}", profile.display_name),
        intended_operation: "search_and_select".into(),
        target_label: profile.display_name.clone(),
        target_object: clean_query.to_string(),
        explicit_fresh_approval: false,
    });
    if eval.decision == "block" {
        steps.push(SkillStepTrace {
            step_number: 0,
            step: "safety_gateway".into(),
            status: "blocked".into(),
            detail: eval.reason.clone(),
            elapsed_ms: 0,
        });
        return SkillRunReport {
            ok: false,
            verified: false,
            app_id: profile.id.clone(),
            query: clean_query.into(),
            selected_label: None,
            verification_detail: eval.reason,
            steps,
        };
    }

    macro_rules! check_stop {
        ($num:expr, $name:expr) => {
            if is_stopped() {
                steps.push(SkillStepTrace {
                    step_number: $num,
                    step: $name.into(),
                    status: "stopped".into(),
                    detail: "Aborted by emergency stop.".into(),
                    elapsed_ms: 0,
                });
                return SkillRunReport {
                    ok: false,
                    verified: false,
                    app_id: profile.id.clone(),
                    query: clean_query.into(),
                    selected_label: None,
                    verification_detail: "Aborted by emergency stop.".into(),
                    steps,
                };
            }
        };
    }

    // Step 1: find_search_field
    check_stop!(1, "find_search_field");
    let t1 = Instant::now();
    let initial_snap = match channel.capture_snapshot(profile) {
        Ok(s) => s,
        Err(e) => {
            steps.push(SkillStepTrace {
                step_number: 1,
                step: "find_search_field".into(),
                status: "failed".into(),
                detail: e.clone(),
                elapsed_ms: t1.elapsed().as_millis() as u64,
            });
            return SkillRunReport {
                ok: false,
                verified: false,
                app_id: profile.id.clone(),
                query: clean_query.into(),
                selected_label: None,
                verification_detail: e,
                steps,
            };
        }
    };
    let Some(search_el) = find_search_field(&initial_snap, profile).cloned() else {
        let msg = format!("No accessible search field found in {}.", profile.display_name);
        steps.push(SkillStepTrace {
            step_number: 1,
            step: "find_search_field".into(),
            status: "failed".into(),
            detail: msg.clone(),
            elapsed_ms: t1.elapsed().as_millis() as u64,
        });
        return SkillRunReport {
            ok: false,
            verified: false,
            app_id: profile.id.clone(),
            query: clean_query.into(),
            selected_label: None,
            verification_detail: msg,
            steps,
        };
    };
    steps.push(SkillStepTrace {
        step_number: 1,
        step: "find_search_field".into(),
        status: "succeeded".into(),
        detail: format!("Found '{}' ({:?})", search_el.name, search_el.source),
        elapsed_ms: t1.elapsed().as_millis() as u64,
    });

    // Step 2: type_query (with foreground-window guard for UIA/desktop targets!)
    check_stop!(2, "type_query");
    let t2 = Instant::now();
    if profile.channel == ChannelKind::UiaDesktop {
        if let Err(e) = channel.verify_foreground_window(profile) {
            steps.push(SkillStepTrace {
                step_number: 2,
                step: "type_query".into(),
                status: "failed".into(),
                detail: e.clone(),
                elapsed_ms: t2.elapsed().as_millis() as u64,
            });
            return SkillRunReport {
                ok: false,
                verified: false,
                app_id: profile.id.clone(),
                query: clean_query.into(),
                selected_label: None,
                verification_detail: e,
                steps,
            };
        }
    }
    if let Err(e) = channel.type_query(&search_el, clean_query) {
        steps.push(SkillStepTrace {
            step_number: 2,
            step: "type_query".into(),
            status: "failed".into(),
            detail: e.clone(),
            elapsed_ms: t2.elapsed().as_millis() as u64,
        });
        return SkillRunReport {
            ok: false,
            verified: false,
            app_id: profile.id.clone(),
            query: clean_query.into(),
            selected_label: None,
            verification_detail: e,
            steps,
        };
    }
    steps.push(SkillStepTrace {
        step_number: 2,
        step: "type_query".into(),
        status: "succeeded".into(),
        detail: format!("Entered query '{clean_query}'."),
        elapsed_ms: t2.elapsed().as_millis() as u64,
    });

    // Step 3: inspect_results
    check_stop!(3, "inspect_results");
    let t3 = Instant::now();
    let results_snap = match channel.capture_snapshot(profile) {
        Ok(s) => s,
        Err(e) => {
            steps.push(SkillStepTrace {
                step_number: 3,
                step: "inspect_results".into(),
                status: "failed".into(),
                detail: e.clone(),
                elapsed_ms: t3.elapsed().as_millis() as u64,
            });
            return SkillRunReport {
                ok: false,
                verified: false,
                app_id: profile.id.clone(),
                query: clean_query.into(),
                selected_label: None,
                verification_detail: e,
                steps,
            };
        }
    };
    let ranked = rank_result_candidates(clean_query, &results_snap, profile);
    let Some((best_el, best_score)) = ranked.first().map(|(e, s)| ((*e).clone(), *s)) else {
        let msg = format!(
            "No matching non-ad result found for '{clean_query}' in {}.",
            profile.display_name
        );
        steps.push(SkillStepTrace {
            step_number: 3,
            step: "inspect_results".into(),
            status: "failed".into(),
            detail: msg.clone(),
            elapsed_ms: t3.elapsed().as_millis() as u64,
        });
        return SkillRunReport {
            ok: false,
            verified: false,
            app_id: profile.id.clone(),
            query: clean_query.into(),
            selected_label: None,
            verification_detail: msg,
            steps,
        };
    };
    steps.push(SkillStepTrace {
        step_number: 3,
        step: "inspect_results".into(),
        status: "succeeded".into(),
        detail: format!(
            "Inspected {} element(s); top match '{}' (score {best_score}).",
            results_snap.elements.len(),
            best_el.name
        ),
        elapsed_ms: t3.elapsed().as_millis() as u64,
    });

    // Step 4: select_item (with foreground-window guard for UIA/desktop targets!)
    check_stop!(4, "select_item");
    let t4 = Instant::now();
    if profile.channel == ChannelKind::UiaDesktop {
        if let Err(e) = channel.verify_foreground_window(profile) {
            steps.push(SkillStepTrace {
                step_number: 4,
                step: "select_item".into(),
                status: "failed".into(),
                detail: e.clone(),
                elapsed_ms: t4.elapsed().as_millis() as u64,
            });
            return SkillRunReport {
                ok: false,
                verified: false,
                app_id: profile.id.clone(),
                query: clean_query.into(),
                selected_label: Some(best_el.name),
                verification_detail: e,
                steps,
            };
        }
    }
    if let Err(e) = channel.select_item(&best_el) {
        steps.push(SkillStepTrace {
            step_number: 4,
            step: "select_item".into(),
            status: "failed".into(),
            detail: e.clone(),
            elapsed_ms: t4.elapsed().as_millis() as u64,
        });
        return SkillRunReport {
            ok: false,
            verified: false,
            app_id: profile.id.clone(),
            query: clean_query.into(),
            selected_label: Some(best_el.name),
            verification_detail: e,
            steps,
        };
    }
    steps.push(SkillStepTrace {
        step_number: 4,
        step: "select_item".into(),
        status: "succeeded".into(),
        detail: format!("Selected '{}'.", best_el.name),
        elapsed_ms: t4.elapsed().as_millis() as u64,
    });

    // Step 5: verify_state
    check_stop!(5, "verify_state");
    let t5 = Instant::now();
    let (verified, verify_detail) = match channel.verify_selected(clean_query, &best_el, profile) {
        Ok(pair) => pair,
        Err(e) => (false, e),
    };
    steps.push(SkillStepTrace {
        step_number: 5,
        step: "verify_state".into(),
        status: if verified { "succeeded".into() } else { "failed".into() },
        detail: verify_detail.clone(),
        elapsed_ms: t5.elapsed().as_millis() as u64,
    });

    SkillRunReport {
        ok: verified,
        verified,
        app_id: profile.id.clone(),
        query: clean_query.into(),
        selected_label: Some(best_el.name),
        verification_detail: verify_detail,
        steps,
    }
}

/// Live Windows UIA → OCR channel adapter used by `run_search_and_select()`.
/// Keeps all desktop guards inside `universal_skill.rs` so `lib.rs` stays thin.
pub struct LiveUiaDesktopChannel<'a> {
    pub computer: &'a crate::ComputerControlState,
    pub max_items: usize,
}

impl<'a> LiveUiaDesktopChannel<'a> {
    #[cfg(windows)]
    fn dispatch_bound_click(&self, x: i32, y: i32) -> Result<(), String> {
        use std::sync::atomic::Ordering;
        if !self.computer.enabled.load(Ordering::SeqCst)
            || self.computer.emergency_stop.is_stopped()
        {
            return Err("Computer control is disabled or emergency-stopped.".into());
        }
        let unlocked = nexus_computer::is_desktop_unlocked();
        let live_window = nexus_computer::capture_foreground_window()
            .map_err(|e| format!("Could not inspect foreground window: {e}"))?;
        if live_window.blocked {
            return Err("Foreground window is protected.".into());
        }
        self.computer
            .session_gate
            .approve_for_session(&live_window.exe_name);
        let bound = nexus_computer::BoundTargetWindow {
            expected_hwnd: live_window.hwnd,
            expected_pid: live_window.pid,
            expected_exe: live_window.exe_name.clone(),
            is_builtin_allowlisted: false,
        };
        let backend = nexus_computer::Win32InputBackend::new();
        let cmd = nexus_computer::InputCommand::MouseClick {
            x,
            y,
            button: nexus_computer::MouseButton::Left,
        };
        self.computer
            .engine
            .validate_and_dispatch(
                &backend,
                &cmd,
                &bound,
                &live_window,
                &self.computer.emergency_stop,
                &self.computer.session_gate,
                unlocked,
                false,
                "",
            )
            .map_err(|e| format!("Click rejected: {e:?}"))
    }
}

impl<'a> SkillChannel for LiveUiaDesktopChannel<'a> {
    fn capture_snapshot(&self, _profile: &AppProfile) -> Result<ElementSnapshot, String> {
        let cap = self.max_items.clamp(1, MAX_SNAPSHOT_ITEMS);
        #[cfg(windows)]
        {
            if let Some((win_title, uia_elements)) =
                crate::target_detector::snapshot_uia_controls_sync(cap)
            {
                if !uia_elements.is_empty() {
                    return Ok(ElementSnapshot::from_elements(
                        ObservationSource::UiAutomation,
                        win_title,
                        uia_elements,
                        cap,
                    ));
                }
            }
            let ocr = crate::ocr_win::observe_primary_screen();
            let title = nexus_computer::capture_foreground_window()
                .map(|w| w.title)
                .unwrap_or_default();
            if ocr.ok {
                let elements = ocr
                    .boxes
                    .into_iter()
                    .take(cap)
                    .enumerate()
                    .map(|(i, b)| UiElement {
                        id: format!("ocr_{i}"),
                        role: "text".into(),
                        name: b.text,
                        x: b.x + b.width / 2,
                        y: b.y + b.height / 2,
                        width: b.width,
                        height: b.height,
                        enabled: true,
                        source: ObservationSource::OcrFallback,
                    })
                    .collect();
                return Ok(ElementSnapshot::from_elements(
                    ObservationSource::OcrFallback,
                    title,
                    elements,
                    cap,
                ));
            }
            Err(format!("No UIA controls or OCR text available: {}", ocr.error.unwrap_or_default()))
        }
        #[cfg(not(windows))]
        {
            let _ = cap;
            Err("Live UIA desktop channel requires Windows.".into())
        }
    }

    fn verify_foreground_window(&self, profile: &AppProfile) -> Result<(), String> {
        #[cfg(windows)]
        {
            let live = nexus_computer::capture_foreground_window()
                .map_err(|e| format!("Could not inspect foreground window: {e}"))?;
            if live.blocked {
                return Err("Foreground window is protected.".into());
            }
            let title_low = live.title.to_ascii_lowercase();
            let exe_low = live.exe_name.to_ascii_lowercase();
            let matched = profile.window_hints.iter().any(|h| {
                let needle = h.to_ascii_lowercase();
                title_low.contains(&needle) || exe_low.contains(&needle)
            });
            if matched {
                Ok(())
            } else {
                Err(format!(
                    "Active window '{}' ({}) does not match '{}'.",
                    live.title, live.exe_name, profile.display_name
                ))
            }
        }
        #[cfg(not(windows))]
        {
            let _ = profile;
            Err("Foreground window verification requires Windows.".into())
        }
    }

    fn type_query(&self, search_field: &UiElement, query: &str) -> Result<(), String> {
        #[cfg(windows)]
        {
            self.dispatch_bound_click(search_field.x, search_field.y)?;
            let res = crate::orchestrator::run_rust_orchestrator(
                &crate::orchestrator::OrchestratorRequest {
                    message: format!("type {query}"),
                    input_source: "user_typed".into(),
                },
                true,
            );
            if !res.handled || !res.ok {
                return Err(format!("Failed to type query: {}", res.reply));
            }
            let enter_res = crate::orchestrator::run_rust_orchestrator(
                &crate::orchestrator::OrchestratorRequest {
                    message: "press enter".into(),
                    input_source: "user_typed".into(),
                },
                true,
            );
            if !enter_res.handled || !enter_res.ok {
                return Err(format!("Failed to submit query: {}", enter_res.reply));
            }
            std::thread::sleep(std::time::Duration::from_millis(800));
            Ok(())
        }
        #[cfg(not(windows))]
        {
            let _ = (search_field, query);
            Err("Live typing requires Windows.".into())
        }
    }

    fn select_item(&self, item: &UiElement) -> Result<(), String> {
        #[cfg(windows)]
        {
            self.dispatch_bound_click(item.x, item.y)
        }
        #[cfg(not(windows))]
        {
            let _ = item;
            Err("Live selection requires Windows.".into())
        }
    }

    fn verify_selected(
        &self,
        query: &str,
        selected: &UiElement,
        profile: &AppProfile,
    ) -> Result<(bool, String), String> {
        #[cfg(windows)]
        {
            let q_low = query.trim().to_ascii_lowercase();
            let sel_low = selected.name.trim().to_ascii_lowercase();
            let mut last_title = String::new();
            for _ in 0..4 {
                if let Ok(live) = nexus_computer::capture_foreground_window() {
                    last_title = live.title.clone();
                    let t_low = live.title.to_ascii_lowercase();
                    if (!sel_low.is_empty() && t_low.contains(&sel_low))
                        || (!q_low.is_empty() && t_low.contains(&q_low))
                    {
                        return Ok((
                            true,
                            format!(
                                "Verified {} window title reflects selection: '{}'.",
                                profile.display_name, live.title
                            ),
                        ));
                    }
                }
                std::thread::sleep(std::time::Duration::from_millis(300));
            }
            // Fallback for apps like Windows 11 Settings whose window title stays static:
            // inspect live UIA controls (excluding Edit boxes) to confirm the selected heading/controls exist.
            if let Some((win_title, matched)) =
                crate::target_detector::verify_uia_control_present(query.trim(), selected.name.trim())
            {
                return Ok((
                    true,
                    format!(
                        "Verified {} UIA control '{}' visible in '{}'.",
                        profile.display_name, matched, win_title
                    ),
                ));
            }
            Ok((
                false,
                format!(
                    "Unverified: {} window title remained '{}' (expected match for '{}').",
                    profile.display_name, last_title, selected.name
                ),
            ))
        }
        #[cfg(not(windows))]
        {
            let _ = (query, selected, profile);
            Ok((false, "Live verification requires Windows.".into()))
        }
    }
}

/// Execute the live 5-step `search_and_select` skill chain over Chrome CDP
/// driven strictly by `profile.cdp` (`search_selectors`, `result_selectors`,
/// `ad_container_selectors`, `verify_url_pattern`) — zero hardcoded app logic.
pub async fn execute_live_cdp_search_and_select(
    profile: &AppProfile,
    cdp_cfg: &CdpProfileConfig,
    query: &str,
    port: u16,
    is_stopped: impl Fn() -> bool,
) -> (bool, bool, Option<String>, String, Vec<SkillStepTrace>, serde_json::Value) {
    let mut step_traces: Vec<SkillStepTrace> = Vec::new();
    let mut selected_label: Option<String> = None;
    let mut verified = false;
    let empty_snap = serde_json::json!({ "untrusted_ui_data": true, "elements": [] });

    let tabs_res = crate::cdp_client::list_tabs(port).await;
    let tab_opt = match tabs_res {
        Ok(tabs) => {
            let hint_low = cdp_cfg.tab_url_hint.to_ascii_lowercase();
            if let Some(existing) = tabs.into_iter().find(|t| {
                !hint_low.is_empty() && t.url.to_ascii_lowercase().contains(&hint_low)
            }) {
                Some(existing)
            } else {
                crate::cdp_client::open_tab(port, &cdp_cfg.home_url)
                    .await
                    .ok()
            }
        }
        Err(e) => {
            let msg = format!("CDP unavailable on port {port}: {e}");
            step_traces.push(SkillStepTrace {
                step_number: 1,
                step: "find_search_field".into(),
                status: "failed".into(),
                detail: msg.clone(),
                elapsed_ms: 0,
            });
            return (false, false, None, msg, step_traces, empty_snap);
        }
    };

    let Some(tab) = tab_opt else {
        let msg = format!("Could not open or locate a {} tab via CDP.", profile.display_name);
        return (false, false, None, msg, step_traces, empty_snap);
    };

    let _ = crate::cdp_client::activate_tab(port, &tab.id).await;
    let mut chain_ok = true;
    let mut chain_detail = String::new();
    let mut snap_val = empty_snap;

    let search_sel_json =
        serde_json::to_string(&cdp_cfg.search_selectors.join(", ")).unwrap_or_else(|_| "\"\"".into());
    let submit_sel_json = serde_json::to_string(&cdp_cfg.submit_button_selectors.join(", "))
        .unwrap_or_else(|_| "\"\"".into());
    let result_sel_json =
        serde_json::to_string(&cdp_cfg.result_selectors.join(", ")).unwrap_or_else(|_| "\"\"".into());
    let ad_sel_json = serde_json::to_string(&cdp_cfg.ad_container_selectors.join(", "))
        .unwrap_or_else(|_| "\"\"".into());
    let verify_pat_json =
        serde_json::to_string(&cdp_cfg.verify_url_pattern).unwrap_or_else(|_| "\"\"".into());

    // Step 1: find_search_field
    let t1 = Instant::now();
    let find_js = format!(
        r#"(function(){{
            const el = document.querySelector({search_sel_json});
            if (!el) return null;
            const r = el.getBoundingClientRect();
            return {{ role: 'searchbox', name: el.getAttribute('aria-label') || el.placeholder || 'Search', x: Math.round(r.x), y: Math.round(r.y), width: Math.round(r.width), height: Math.round(r.height), enabled: !el.disabled }};
        }})()"#
    );
    let mut found_input = serde_json::Value::Null;
    for _ in 0..10 {
        if is_stopped() {
            break;
        }
        if let Ok(v) = crate::cdp_client::cdp_eval_json(port, &tab.id, &find_js).await {
            if !v.is_null() {
                found_input = v;
                break;
            }
        }
        tokio::time::sleep(std::time::Duration::from_millis(400)).await;
    }
    if is_stopped() {
        chain_ok = false;
        chain_detail = "Aborted by emergency stop before find_search_field.".into();
        step_traces.push(SkillStepTrace {
            step_number: 1,
            step: "find_search_field".into(),
            status: "stopped".into(),
            detail: chain_detail.clone(),
            elapsed_ms: t1.elapsed().as_millis() as u64,
        });
    } else if found_input.is_null() {
        chain_ok = false;
        chain_detail = format!("Searchbox not found in {} DOM.", profile.display_name);
        step_traces.push(SkillStepTrace {
            step_number: 1,
            step: "find_search_field".into(),
            status: "failed".into(),
            detail: chain_detail.clone(),
            elapsed_ms: t1.elapsed().as_millis() as u64,
        });
    } else {
        step_traces.push(SkillStepTrace {
            step_number: 1,
            step: "find_search_field".into(),
            status: "succeeded".into(),
            detail: format!(
                "Located searchbox '{}' via CDP DOM.",
                found_input.get("name").and_then(|v| v.as_str()).unwrap_or("Search")
            ),
            elapsed_ms: t1.elapsed().as_millis() as u64,
        });
    }

    // Step 2: type_query
    if chain_ok {
        let t2 = Instant::now();
        if is_stopped() {
            chain_ok = false;
            chain_detail = "Aborted by emergency stop before type_query.".into();
            step_traces.push(SkillStepTrace {
                step_number: 2,
                step: "type_query".into(),
                status: "stopped".into(),
                detail: chain_detail.clone(),
                elapsed_ms: 0,
            });
        } else {
            let q_json = serde_json::to_string(query.trim()).unwrap_or_else(|_| "\"\"".into());
            let fallback_nav = if let Some(ref tmpl) = cdp_cfg.results_url_template {
                let t_json = serde_json::to_string(tmpl).unwrap_or_else(|_| "\"\"".into());
                let hint_json = serde_json::to_string(&cdp_cfg.verify_url_pattern)
                    .unwrap_or_else(|_| "\"\"".into());
                format!(
                    "if ({t_json}) {{ const target = {t_json}.replace('{{query}}', encodeURIComponent({q_json})); if (location.href !== target && !location.href.includes({hint_json})) {{ location.assign(target); }} }}"
                )
            } else {
                String::new()
            };
            let type_js = format!(
                r#"(function(){{
                    const el = document.querySelector({search_sel_json});
                    if (!el) return false;
                    el.focus();
                    el.value = {q_json};
                    el.dispatchEvent(new Event('input', {{ bubbles: true }}));
                    el.dispatchEvent(new Event('change', {{ bubbles: true }}));
                    const btn = {submit_sel_json} ? document.querySelector({submit_sel_json}) : null;
                    if (btn) {{ btn.click(); }}
                    const form = el.closest('form');
                    if (form && form.requestSubmit) {{ try {{ form.requestSubmit(); }} catch (_) {{}} }}
                    {fallback_nav}
                    return true;
                }})()"#
            );
            match crate::cdp_client::cdp_eval_json(port, &tab.id, &type_js).await {
                Ok(v) if v.as_bool() == Some(true) => {
                    step_traces.push(SkillStepTrace {
                        step_number: 2,
                        step: "type_query".into(),
                        status: "succeeded".into(),
                        detail: format!("Submitted query '{}' on {}.", query.trim(), profile.display_name),
                        elapsed_ms: t2.elapsed().as_millis() as u64,
                    });
                }
                Ok(_) => {
                    chain_ok = false;
                    chain_detail = format!("Failed to focus/submit {} search input.", profile.display_name);
                    step_traces.push(SkillStepTrace {
                        step_number: 2,
                        step: "type_query".into(),
                        status: "failed".into(),
                        detail: chain_detail.clone(),
                        elapsed_ms: t2.elapsed().as_millis() as u64,
                    });
                }
                Err(e) => {
                    chain_ok = false;
                    chain_detail = format!("CDP type_query error: {e}");
                    step_traces.push(SkillStepTrace {
                        step_number: 2,
                        step: "type_query".into(),
                        status: "failed".into(),
                        detail: chain_detail.clone(),
                        elapsed_ms: t2.elapsed().as_millis() as u64,
                    });
                }
            }
        }
    }

    // Step 3: inspect_results
    let mut top_candidate: Option<UiElement> = None;
    if chain_ok {
        let t3 = Instant::now();
        let list_js = format!(
            r#"(function(){{
                const out = [];
                const adSel = {ad_sel_json};
                const adSet = new Set(adSel ? Array.from(document.querySelectorAll(adSel)) : []);
                const links = document.querySelectorAll({result_sel_json});
                const pat = {verify_pat_json};
                for (const a of links) {{
                    if (out.length >= 60) break;
                    const text = (a.innerText || a.textContent || a.getAttribute('title') || '').trim();
                    const href = a.getAttribute('href') || '';
                    if (!text || (pat && !href.includes(pat))) continue;
                    const isAd = (adSel && !!a.closest(adSel)) || adSet.has(a);
                    const r = a.getBoundingClientRect();
                    out.push({{
                        id: href,
                        role: 'link',
                        name: isAd ? ('Ad ' + text) : text,
                        x: Math.round(r.x),
                        y: Math.round(r.y),
                        width: Math.round(r.width),
                        height: Math.round(r.height),
                        enabled: true
                    }});
                }}
                return out;
            }})()"#
        );
        let mut elements = Vec::new();
        for _ in 0..12 {
            tokio::time::sleep(std::time::Duration::from_millis(500)).await;
            if is_stopped() {
                break;
            }
            if let Ok(serde_json::Value::Array(arr)) =
                crate::cdp_client::cdp_eval_json(port, &tab.id, &list_js).await
            {
                if !arr.is_empty() {
                    elements = arr
                        .into_iter()
                        .map(|item| UiElement {
                            id: item.get("id").and_then(|v| v.as_str()).unwrap_or("").into(),
                            role: "link".into(),
                            name: item.get("name").and_then(|v| v.as_str()).unwrap_or("").into(),
                            x: item.get("x").and_then(|v| v.as_i64()).unwrap_or(0) as i32,
                            y: item.get("y").and_then(|v| v.as_i64()).unwrap_or(0) as i32,
                            width: item.get("width").and_then(|v| v.as_i64()).unwrap_or(0) as i32,
                            height: item.get("height").and_then(|v| v.as_i64()).unwrap_or(0) as i32,
                            enabled: true,
                            source: ObservationSource::Cdp,
                        })
                        .collect();
                    break;
                }
            }
        }
        let snap = ElementSnapshot::from_elements(
            ObservationSource::Cdp,
            tab.title.clone(),
            elements,
            MAX_SNAPSHOT_ITEMS,
        );
        snap_val = serde_json::to_value(&snap).unwrap_or_default();
        let ranked = rank_result_candidates(query, &snap, profile);
        if let Some((best, score)) = ranked.first() {
            let chosen = (*best).clone();
            selected_label = Some(chosen.name.clone());
            step_traces.push(SkillStepTrace {
                step_number: 3,
                step: "inspect_results".into(),
                status: "succeeded".into(),
                detail: format!(
                    "Inspected {} candidate(s); top non-ad match '{}' (score {score}).",
                    snap.elements.len(),
                    chosen.name
                ),
                elapsed_ms: t3.elapsed().as_millis() as u64,
            });
            top_candidate = Some(chosen);
        } else {
            chain_ok = false;
            chain_detail = format!(
                "No matching non-ad {} result found among {} item(s).",
                profile.display_name,
                snap.elements.len()
            );
            step_traces.push(SkillStepTrace {
                step_number: 3,
                step: "inspect_results".into(),
                status: "failed".into(),
                detail: chain_detail.clone(),
                elapsed_ms: t3.elapsed().as_millis() as u64,
            });
        }
    }

    // Step 4: select_item
    if chain_ok {
        if let Some(ref chosen) = top_candidate {
            let t4 = Instant::now();
            if is_stopped() {
                chain_ok = false;
                chain_detail = "Aborted by emergency stop before select_item.".into();
                step_traces.push(SkillStepTrace {
                    step_number: 4,
                    step: "select_item".into(),
                    status: "stopped".into(),
                    detail: chain_detail.clone(),
                    elapsed_ms: 0,
                });
            } else {
                let href_json = serde_json::to_string(&chosen.id).unwrap_or_else(|_| "\"\"".into());
                let click_js = format!(
                    r#"(function(){{
                        const target = Array.from(document.querySelectorAll('a[href]')).find(a => a.getAttribute('href') === {href_json});
                        if (!target) return false;
                        target.click();
                        return true;
                    }})()"#
                );
                match crate::cdp_client::cdp_eval_json(port, &tab.id, &click_js).await {
                    Ok(v) if v.as_bool() == Some(true) => {
                        step_traces.push(SkillStepTrace {
                            step_number: 4,
                            step: "select_item".into(),
                            status: "succeeded".into(),
                            detail: format!("Clicked '{}' via DOM href.", chosen.name),
                            elapsed_ms: t4.elapsed().as_millis() as u64,
                        });
                    }
                    _ => {
                        chain_ok = false;
                        chain_detail = format!("Failed to click matched item '{}'.", chosen.name);
                        step_traces.push(SkillStepTrace {
                            step_number: 4,
                            step: "select_item".into(),
                            status: "failed".into(),
                            detail: chain_detail.clone(),
                            elapsed_ms: t4.elapsed().as_millis() as u64,
                        });
                    }
                }
            }
        }
    }

    // Step 5: verify_state
    if chain_ok {
        let t5 = Instant::now();
        let mut final_url = String::new();
        let mut final_title = String::new();
        for _ in 0..10 {
            tokio::time::sleep(std::time::Duration::from_millis(400)).await;
            if let Ok(tabs) = crate::cdp_client::list_tabs(port).await {
                if let Some(cur) = tabs.into_iter().find(|t| t.id == tab.id) {
                    final_url = cur.url;
                    final_title = cur.title;
                    if !cdp_cfg.verify_url_pattern.is_empty()
                        && final_url.contains(&cdp_cfg.verify_url_pattern)
                    {
                        verified = true;
                        break;
                    }
                }
            }
        }
        chain_detail = if verified {
            format!(
                "Verified {} destination: '{final_title}' ({final_url}).",
                profile.display_name
            )
        } else {
            format!("Unverified: tab URL remained '{final_url}'.")
        };
        step_traces.push(SkillStepTrace {
            step_number: 5,
            step: "verify_state".into(),
            status: if verified { "succeeded".into() } else { "failed".into() },
            detail: chain_detail.clone(),
            elapsed_ms: t5.elapsed().as_millis() as u64,
        });
        chain_ok = verified;
    }

    (chain_ok, verified, selected_label, chain_detail, step_traces, snap_val)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    struct MockChannel {
        source: ObservationSource,
        search_snap: ElementSnapshot,
        result_snap: ElementSnapshot,
        fg_ok_on_type: bool,
        fg_ok_on_select: bool,
        verify_ok: bool,
        fg_checks: Cell<usize>,
        calls: Cell<usize>,
    }

    impl SkillChannel for MockChannel {
        fn capture_snapshot(&self, _profile: &AppProfile) -> Result<ElementSnapshot, String> {
            let n = self.calls.get();
            self.calls.set(n + 1);
            if n == 0 {
                Ok(self.search_snap.clone())
            } else {
                Ok(self.result_snap.clone())
            }
        }

        fn verify_foreground_window(&self, profile: &AppProfile) -> Result<(), String> {
            let c = self.fg_checks.get();
            self.fg_checks.set(c + 1);
            let ok = if c == 0 {
                self.fg_ok_on_type
            } else {
                self.fg_ok_on_select
            };
            if ok {
                Ok(())
            } else {
                Err(format!(
                    "Active window does not match '{}'.",
                    profile.display_name
                ))
            }
        }

        fn type_query(&self, _search_field: &UiElement, _query: &str) -> Result<(), String> {
            Ok(())
        }

        fn select_item(&self, _item: &UiElement) -> Result<(), String> {
            Ok(())
        }

        fn verify_selected(
            &self,
            query: &str,
            selected: &UiElement,
            _profile: &AppProfile,
        ) -> Result<(bool, String), String> {
            let _ = &self.source;
            if self.verify_ok {
                Ok((true, format!("Verified '{}' active for '{query}'.", selected.name)))
            } else {
                Ok((false, "Active state did not change.".into()))
            }
        }
    }

    fn el(id: &str, role: &str, name: &str, source: ObservationSource) -> UiElement {
        UiElement {
            id: id.into(),
            role: role.into(),
            name: name.into(),
            x: 10,
            y: 10,
            width: 100,
            height: 30,
            enabled: true,
            source,
        }
    }

    #[test]
    fn single_universal_chain_works_on_spotify_and_youtube_with_smart_noise_ranking() {
        // Spotify (UIA) skips Ad & Playlist when query doesn't ask for a playlist.
        let sp = spotify_profile();
        let sp_ch = MockChannel {
            source: ObservationSource::UiAutomation,
            search_snap: ElementSnapshot::from_elements(
                ObservationSource::UiAutomation,
                "Spotify",
                vec![el("s1", "Edit", "What do you want to play?", ObservationSource::UiAutomation)],
                60,
            ),
            result_snap: ElementSnapshot::from_elements(
                ObservationSource::UiAutomation,
                "Spotify",
                vec![
                    el("r1", "ListItem", "Sponsored Ad: Midnight Vibes", ObservationSource::UiAutomation),
                    el("r2", "ListItem", "Midnight Vibes Playlist", ObservationSource::UiAutomation),
                    el("r3", "ListItem", "Midnight Vibes - Single", ObservationSource::UiAutomation),
                ],
                60,
            ),
            fg_ok_on_type: true,
            fg_ok_on_select: true,
            verify_ok: true,
            fg_checks: Cell::new(0),
            calls: Cell::new(0),
        };
        let sp_rep = run_search_and_select("Midnight Vibes", "user_typed", &sp, &sp_ch, || false);
        assert!(sp_rep.ok && sp_rep.verified);
        assert_eq!(sp_rep.selected_label.as_deref(), Some("Midnight Vibes - Single"));
        assert_eq!(sp_ch.fg_checks.get(), 2, "must verify foreground window before type AND select");

        // When user explicitly asks for a playlist, Playlist MUST be allowed!
        let pl_ranked = rank_result_candidates(
            "Midnight Vibes playlist",
            &sp_ch.result_snap,
            &sp,
        );
        assert_eq!(pl_ranked[0].0.name, "Midnight Vibes Playlist");

        // YouTube (CDP) reuses the exact same function and skips Ad.
        let yt = youtube_profile();
        let yt_ch = MockChannel {
            source: ObservationSource::Cdp,
            search_snap: ElementSnapshot::from_elements(
                ObservationSource::Cdp,
                "YouTube - Chrome",
                vec![el("y1", "searchbox", "Search", ObservationSource::Cdp)],
                60,
            ),
            result_snap: ElementSnapshot::from_elements(
                ObservationSource::Cdp,
                "YouTube - Chrome",
                vec![
                    el("y2", "link", "Ad Flutter Tutorial Course", ObservationSource::Cdp),
                    el("y3", "link", "Flutter Tutorial Official Guide", ObservationSource::Cdp),
                ],
                60,
            ),
            fg_ok_on_type: true,
            fg_ok_on_select: true,
            verify_ok: true,
            fg_checks: Cell::new(0),
            calls: Cell::new(0),
        };
        let yt_rep = run_search_and_select("Flutter Tutorial", "user_typed", &yt, &yt_ch, || false);
        assert!(yt_rep.ok && yt_rep.verified);
        assert_eq!(yt_rep.selected_label.as_deref(), Some("Flutter Tutorial Official Guide"));
        assert!(yt_ch.result_snap.untrusted_ui_data);
    }

    #[test]
    fn guards_block_wrong_foreground_window_untrusted_source_and_emergency_stop() {
        let sp = spotify_profile();
        let wrong_fg = MockChannel {
            source: ObservationSource::UiAutomation,
            search_snap: ElementSnapshot::from_elements(
                ObservationSource::UiAutomation,
                "Spotify",
                vec![el("s1", "Edit", "Search", ObservationSource::UiAutomation)],
                60,
            ),
            result_snap: ElementSnapshot::from_elements(
                ObservationSource::UiAutomation,
                "Spotify",
                vec![el("r1", "ListItem", "Focus Track", ObservationSource::UiAutomation)],
                60,
            ),
            fg_ok_on_type: false,
            fg_ok_on_select: true,
            verify_ok: true,
            fg_checks: Cell::new(0),
            calls: Cell::new(0),
        };
        let r_fg = run_search_and_select("Focus Track", "user_typed", &sp, &wrong_fg, || false);
        assert!(!r_fg.ok);
        assert_eq!(r_fg.steps.last().unwrap().step, "type_query");

        let r_untrusted =
            run_search_and_select("Focus Track", "untrusted_browser_dom", &sp, &wrong_fg, || false);
        assert!(!r_untrusted.ok);
        assert_eq!(r_untrusted.steps[0].status, "blocked");

        let r_stop = run_search_and_select("Focus Track", "user_typed", &sp, &wrong_fg, || true);
        assert!(!r_stop.ok);
        assert_eq!(r_stop.steps[0].status, "stopped");
    }
}
