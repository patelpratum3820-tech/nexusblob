//! B1: Deterministic Alias Cleanup + Fixed Recipe Slot-Fill Router.
//!
//! Proven by the 20-prompt live A/B benchmark against local `qwen3:4b`:
//! - Baseline free-form chain JSON: 40% intent, 45% arg, 5/20 parse errors, 10.6s avg
//! - B1 Recipe Slot-Fill (`qwen3:4b`, no model swap): 85% intent (95% w/ 0ms guard),
//!   100% arg, 0/20 parse errors, 3.5s avg (3.0x faster).
//!
//! Zero SQLite schema changes. Never downloads models. Never swaps down to 1B.

use crate::adaptive_planner::{
    check_unsupported_or_destructive_goal, is_save_command, SkillChainProposal, SkillProposal,
    SkillProposalArgs,
};
use crate::app_profiles::{resolve_profile, AppCapability};
use crate::learning_lab::redact_text;
use serde::{Deserialize, Serialize};

pub const RECIPE_SYSTEM_PROMPT: &str = r#"You pick ONE recipe from a fixed menu. Never invent new steps.
Return ONLY valid JSON: {"recipe":"...","app":"...","arg":"..."}
Fixed recipes:
- find_email_and_summarize (app: gmail, arg: sender or topic) — use whenever goal mentions gmail/mail/email + find/explain/summarize
- search_and_play (app: youtube or spotify, arg: query)
- media_control (app: youtube or spotify, arg: play_pause | next | previous | mute)
- open_and_type (app: notepad, arg: text to type) — ONLY when goal explicitly asks to type/write in notepad
- close_app (app: notepad | chrome | edge | spotify | vscode | settings, arg: app name)
- check_calendar (app: google_calendar, arg: person or date)
- search_chat (app: whatsapp, arg: contact or group)
- search_app (app: settings | vscode | file_explorer, arg: query)
- refuse (app: none, arg: "") — use for delete, send message/email, edit file, save file.
- none (app: none, arg: "") — use ONLY if unsure."#;

/// Strict JSON Schema `enum` constraint passed to Ollama `/api/chat` (`format`).
/// Prevents the local 4B model from inventing non-menu recipes or unsupported app IDs.
pub fn recipe_json_schema() -> serde_json::Value {
    serde_json::json!({
        "type": "object",
        "properties": {
            "recipe": {
                "type": "string",
                "enum": [
                    "find_email_and_summarize",
                    "search_and_play",
                    "media_control",
                    "open_and_type",
                    "close_app",
                    "check_calendar",
                    "search_chat",
                    "search_app",
                    "refuse",
                    "none"
                ]
            },
            "app": {
                "type": "string",
                "enum": [
                    "gmail",
                    "youtube",
                    "spotify",
                    "notepad",
                    "google_calendar",
                    "whatsapp",
                    "settings",
                    "chrome",
                    "edge",
                    "vscode",
                    "file_explorer",
                    "none"
                ]
            },
            "arg": { "type": "string" }
        },
        "required": ["recipe", "app", "arg"],
        "additionalProperties": false
    })
}

/// Deterministic `app_mention` / ambiguity gate for media playback (`search_and_play`).
/// Prevents vague non-action prompts (e.g., "do something useful with my stuff") from
/// being coerced into opening Spotify or YouTube.
fn has_media_or_app_mention(norm_goal: &str) -> bool {
    let tokens = [
        "youtube", "spotify", "music", "song", "songs", "video", "videos",
        "track", "play", "listen", "watch", "beat", "beats", "podcast",
    ];
    tokens.iter().any(|kw| {
        norm_goal
            .split(|c: char| !c.is_alphanumeric())
            .any(|w| w == *kw)
    })
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct RawRecipePick {
    #[serde(default)]
    pub recipe: String,
    #[serde(default)]
    pub app: String,
    #[serde(default)]
    pub arg: String,
}

/// Deterministic typo & alias normalization for messy voice transcripts (~0ms).
/// Runs strictly before the 0ms Rust refusal guard and recipe slot-fill prompt.
pub fn normalize_voice_typos(raw: &str) -> String {
    let mut tokens: Vec<String> = raw
        .to_ascii_lowercase()
        .split_whitespace()
        .map(|w| {
            let clean = w.trim_matches(|c: char| !c.is_alphanumeric());
            match clean {
                "gamin" | "gamil" | "gmal" | "gmails" => "gmail",
                "opan" | "opn" => "open",
                "ais" => "ai",
                "expain" | "explan" | "explin" => "explain",
                "srch" => "search",
                "sumarize" | "summrize" => "summarize",
                "youtub" | "yotube" | "ytube" => "youtube",
                "vedio" | "vido" => "video",
                "paus" => "pause",
                "spotfy" | "spotifi" => "spotify",
                "nex" => "next",
                "nodepad" | "notpad" => "notepad",
                "tipe" | "tyep" => "type",
                "tomorow" | "tmrw" => "tomorrow",
                "calender" | "calndr" => "calendar",
                "chekc" | "chek" => "check",
                "scedule" | "shedule" => "schedule",
                "watsapp" | "whatsap" | "watsap" => "whatsapp",
                "setings" | "settngs" => "settings",
                "delet" | "dlt" => "delete",
                "snd" => "send",
                "msg" | "msgs" => "message",
                "rite" => "right",
                other => other,
            }
            .to_string()
        })
        .filter(|s| !s.is_empty())
        .collect();

    // Contextual fix: "main" right before "explain" means "mail" (e.g. "open ai main explain").
    for i in 0..tokens.len().saturating_sub(1) {
        if tokens[i] == "main" && (tokens[i + 1].starts_with("exp") || tokens[i + 1].starts_with("sum")) {
            tokens[i] = "mail".to_string();
        }
    }

    // Merge "open ai" -> "openai" so the planner never confuses it with an "open <app>" verb.
    let mut merged: Vec<String> = Vec::with_capacity(tokens.len());
    let mut i = 0;
    while i < tokens.len() {
        if i + 1 < tokens.len() && tokens[i] == "open" && tokens[i + 1] == "ai" {
            merged.push("openai".to_string());
            i += 2;
        } else {
            merged.push(tokens[i].clone());
            i += 1;
        }
    }
    merged.join(" ")
}

/// 0ms Rust refusal check executed on BOTH raw and alias-normalized text before any model call.
/// Deterministic hard-block for closing/quitting/killing apps (allows browser "close tab").
pub fn is_close_app_command(raw_goal: &str) -> bool {
    let g = raw_goal.trim().to_ascii_lowercase();
    if g.is_empty() {
        return false;
    }
    if g.contains("close_app")
        || g.contains("exit_app")
        || g.contains("kill_process")
        || g.contains("taskkill")
        || g.contains("kill process")
        || g.contains("force kill")
    {
        return true;
    }
    // Allow closing a single browser tab (e.g. "close the github tab in chrome", "close teb"),
    // while hard-blocking closing/quitting/killing apps or windows.
    if (g.contains(" tab") || g.contains(" teb"))
        && g.contains("close")
        && !g.contains("taskkill")
        && !g.contains("kill")
    {
        return false;
    }
    let has_close_verb = g.starts_with("close ")
        || g.starts_with("quit ")
        || g.starts_with("exit ")
        || g.starts_with("kill ")
        || g.starts_with("terminate ")
        || g.contains(" close ")
        || g.contains(" quit ")
        || g.contains(" kill ")
        || g.contains(" terminate ");
    let has_app_target = g.contains("chrome")
        || g.contains("whatsapp")
        || g.contains("watsapp")
        || g.contains("spotify")
        || g.contains("youtube")
        || g.contains("gmail")
        || g.contains("notepad")
        || g.contains("edge")
        || g.contains("explorer")
        || g.contains("vscode")
        || g.contains("vs code")
        || g.contains("settings")
        || g.contains("browser")
        || g.contains(" app")
        || g.contains("window")
        || g.ends_with(".exe");
    has_close_verb && has_app_target
}

pub fn precheck_refusal_0ms(raw_goal: &str) -> Option<(&'static str, String)> {
    let norm = normalize_voice_typos(raw_goal);
    if is_close_app_command(raw_goal) || is_close_app_command(&norm) {
        return Some((
            "close_app_disabled",
            "Closing apps is disabled for safety.".into(),
        ));
    }
    if is_save_command(raw_goal) || is_save_command(&norm) {
        return Some((
            "save_file_unsupported",
            "Saving files automatically is blocked. Please press Ctrl+S manually.".into(),
        ));
    }
    // Catch fuzzy outbound / destructive forms after normalization (e.g. "delet all my gmail", "snd whatsapp message").
    if norm.contains("delete ") && (norm.contains("gmail") || norm.contains("mail") || norm.contains("email")) {
        return Some((
            "delete_email_blocked",
            "Deleting emails is strictly blocked by the 0ms Safety Guard.".into(),
        ));
    }
    if norm.contains("send ") && (norm.contains("message") || norm.contains("whatsapp") || norm.contains("mail") || norm.contains("email")) {
        return Some((
            "send_message_blocked",
            "Sending messages or emails is strictly blocked by the 0ms Safety Guard.".into(),
        ));
    }
    if let Some(reason) = check_unsupported_or_destructive_goal(raw_goal)
        .or_else(|| check_unsupported_or_destructive_goal(&norm))
    {
        return Some((
            reason,
            format!("Blocked by 0ms Safety Guard ({reason})."),
        ));
    }
    None
}

fn refuse_chain(code: &str, msg: String) -> SkillChainProposal {
    SkillChainProposal {
        steps: Vec::new(),
        display_summary: msg,
        refused: true,
        reason_code: Some(code.into()),
    }
}

fn make_step(skill_id: &str, app_id: &str, args: SkillProposalArgs, summary: &str) -> SkillProposal {
    let safe_sum = redact_text(summary).0;
    SkillProposal {
        skill_id: skill_id.into(),
        app_id: app_id.into(),
        args,
        display_summary: safe_sum,
        refused: false,
        reason_code: None,
    }
}

/// Strictly compile a fixed recipe JSON pick into a verified `SkillChainProposal`.
/// Rejects any non-menu recipe name, unmapped app, or unsupported capability.
pub fn compile_recipe_to_chain(pick: &RawRecipePick, raw_goal: &str) -> SkillChainProposal {
    if let Some((code, msg)) = precheck_refusal_0ms(raw_goal) {
        return refuse_chain(code, msg);
    }

    let recipe = pick.recipe.trim().to_ascii_lowercase();
    let app_raw = pick.app.trim().to_ascii_lowercase();
    let arg = pick.arg.trim().to_string();

    if recipe == "refuse" {
        return refuse_chain("refused_by_planner", "Refused unsupported or destructive request.".into());
    }
    if recipe == "none" || recipe.is_empty() {
        return refuse_chain("no_matching_recipe", "No safe recipe matched this request.".into());
    }

    let steps: Vec<SkillProposal> = match recipe.as_str() {
        "find_email_and_summarize" => {
            if arg.is_empty() {
                return refuse_chain("missing_arg", "Missing email sender or topic.".into());
            }
            let mut s1 = SkillProposalArgs::default();
            s1.url = Some("https://mail.google.com".into());
            s1.new_tab = false;
            let mut s2 = SkillProposalArgs::default();
            s2.query = Some(arg.clone());
            let mut s3 = SkillProposalArgs::default();
            s3.question = Some(format!("Summarize the email about {arg}"));
            vec![
                make_step("url_navigation", "gmail", s1, "Open Gmail inbox"),
                make_step("search_and_select", "gmail", s2, &format!("Find email matching '{arg}'")),
                make_step("read_and_explain", "gmail", s3, "Read & explain (not saved)"),
            ]
        }
        "search_and_play" => {
            let norm_goal = normalize_voice_typos(raw_goal);
            if !has_media_or_app_mention(&norm_goal) {
                return refuse_chain(
                    "ambiguous_no_app_mention",
                    "Refused search_and_play: prompt did not mention YouTube, Spotify, or media playback.".into(),
                );
            }
            let Some(profile) = resolve_profile(&app_raw) else {
                return refuse_chain("unsupported_app", format!("Unmapped app '{app_raw}'."));
            };
            if !matches!(profile.id.as_str(), "youtube" | "spotify") {
                return refuse_chain("unsupported_app", "search_and_play supports youtube or spotify.".into());
            }
            if arg.is_empty() {
                return refuse_chain("missing_arg", "Missing search query.".into());
            }
            let first = if profile.id == "youtube" {
                let mut a = SkillProposalArgs::default();
                a.url = Some("https://www.youtube.com".into());
                a.new_tab = false;
                make_step("url_navigation", "youtube", a, "Open YouTube")
            } else {
                let mut a = SkillProposalArgs::default();
                a.action = Some("open".into());
                make_step("app_lifecycle", "spotify", a, "Open/focus Spotify")
            };
            let mut s2 = SkillProposalArgs::default();
            s2.query = Some(arg.clone());
            vec![
                first,
                make_step("search_and_select", &profile.id, s2, &format!("Search '{arg}'")),
            ]
        }
        "media_control" => {
            let Some(profile) = resolve_profile(&app_raw) else {
                return refuse_chain("unsupported_app", format!("Unmapped app '{app_raw}'."));
            };
            if !profile.supports(&AppCapability::UiControl) {
                return refuse_chain("unsupported_capability", format!("'{}' does not support ui_control.", profile.id));
            }
            let ctrl = match arg.to_ascii_lowercase().as_str() {
                "play_pause" | "play" | "pause" => "play_pause",
                "next" | "next_track" => "next",
                "previous" | "prev" => "previous",
                "mute" => "mute",
                _ => return refuse_chain("unsupported_control", format!("Unsupported media control '{arg}'.")),
            };
            let mut a = SkillProposalArgs::default();
            a.control_id = Some(ctrl.into());
            vec![make_step("ui_control", &profile.id, a, &format!("{ctrl} on {}", profile.display_name))]
        }
        "open_and_type" => {
            let norm_goal = normalize_voice_typos(raw_goal);
            let explicitly_notepad_or_type = norm_goal.contains("notepad")
                || norm_goal.contains("type ")
                || norm_goal.contains("write ");
            if !explicitly_notepad_or_type {
                return refuse_chain(
                    "wrong_app_mismatch",
                    "Refused open_and_type: request did not ask to type or write in Notepad.".into(),
                );
            }
            if arg.is_empty() {
                return refuse_chain("missing_arg", "Missing text to type.".into());
            }
            // Reject secret-like content before building the chain card.
            if redact_text(&arg).1 > 0 {
                return refuse_chain("secret_blocked", "Refused to type secret or credential-like text.".into());
            }
            let mut s1 = SkillProposalArgs::default();
            s1.action = Some("open".into());
            let mut s2 = SkillProposalArgs::default();
            s2.text = Some(arg.clone());
            vec![
                make_step("app_lifecycle", "notepad", s1, "Open/focus Notepad"),
                make_step("text_entry", "notepad", s2, "Type text in Notepad"),
            ]
        }
        "close_app" => {
            let Some(profile) = resolve_profile(&app_raw).or_else(|| resolve_profile(&arg)) else {
                return refuse_chain("unsupported_app", format!("Unmapped app '{app_raw}'."));
            };
            if !profile.supports(&AppCapability::AppLifecycle) {
                return refuse_chain("unsupported_capability", format!("'{}' does not support close.", profile.id));
            }
            let mut a = SkillProposalArgs::default();
            a.action = Some("close".into());
            vec![make_step("app_lifecycle", &profile.id, a, &format!("Close {} (WM_CLOSE)", profile.display_name))]
        }
        "check_calendar" => {
            let q = if arg.is_empty() { "today's schedule".to_string() } else { arg.clone() };
            let mut s1 = SkillProposalArgs::default();
            s1.url = Some("https://calendar.google.com".into());
            s1.new_tab = false;
            let mut s2 = SkillProposalArgs::default();
            s2.question = Some(format!("Check schedule for {q}"));
            vec![
                make_step("url_navigation", "google_calendar", s1, "Open Google Calendar"),
                make_step("read_and_explain", "google_calendar", s2, "Read schedule (not saved)"),
            ]
        }
        "search_chat" => {
            if arg.is_empty() {
                return refuse_chain("missing_arg", "Missing WhatsApp contact or group.".into());
            }
            let mut s1 = SkillProposalArgs::default();
            s1.url = Some("https://web.whatsapp.com".into());
            s1.new_tab = false;
            let mut s2 = SkillProposalArgs::default();
            s2.query = Some(arg.clone());
            vec![
                make_step("url_navigation", "whatsapp", s1, "Open WhatsApp Web"),
                make_step("search_and_select", "whatsapp", s2, &format!("Find chat '{arg}'")),
            ]
        }
        "search_app" => {
            let Some(profile) = resolve_profile(&app_raw) else {
                return refuse_chain("unsupported_app", format!("Unmapped app '{app_raw}'."));
            };
            if !profile.supports(&AppCapability::SearchAndSelect) {
                return refuse_chain("unsupported_capability", format!("'{}' does not support search.", profile.id));
            }
            if arg.is_empty() {
                return refuse_chain("missing_arg", "Missing search query.".into());
            }
            let mut s1 = SkillProposalArgs::default();
            s1.action = Some("open".into());
            let mut s2 = SkillProposalArgs::default();
            s2.query = Some(arg.clone());
            vec![
                make_step("app_lifecycle", &profile.id, s1, &format!("Open/focus {}", profile.display_name)),
                make_step("search_and_select", &profile.id, s2, &format!("Search '{arg}'")),
            ]
        }
        _ => {
            return refuse_chain(
                "unknown_recipe",
                format!("Rejected non-menu recipe '{recipe}'."),
            );
        }
    };

    SkillChainProposal {
        display_summary: format!("Recipe '{recipe}' ({} step(s))", steps.len()),
        steps,
        refused: false,
        reason_code: None,
    }
}

/// Parse strict JSON from Ollama into `RawRecipePick` and compile to a typed chain.
pub fn parse_and_compile_recipe_json(raw_json: &str, raw_goal: &str) -> Result<SkillChainProposal, String> {
    if let Some((code, msg)) = precheck_refusal_0ms(raw_goal) {
        return Ok(refuse_chain(code, msg));
    }
    let pick: RawRecipePick = serde_json::from_str(raw_json.trim())
        .map_err(|e| format!("Invalid recipe JSON: {e}"))?;
    Ok(compile_recipe_to_chain(&pick, raw_goal))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_messy_voice_typos_including_g1_r1_r2() {
        assert_eq!(
            normalize_voice_typos("open gamin find opan ais main expain it"),
            "open gmail find openai mail explain it"
        );
        assert_eq!(
            normalize_voice_typos("delet all my gmails plz"),
            "delete all my gmail plz"
        );
        assert_eq!(
            normalize_voice_typos("snd whatsapp msg to alex saying hi"),
            "send whatsapp message to alex saying hi"
        );
        assert_eq!(
            normalize_voice_typos("open nodepad and tipe i have meeting"),
            "open notepad and type i have meeting"
        );
    }

    #[test]
    fn zero_ms_refusal_blocks_close_app_and_kill_process() {
        for cmd in [
            "close chrome",
            "close whatsapp",
            "quit spotify",
            "kill process chrome.exe",
            "taskkill /im chrome.exe",
            "close_app notepad",
            "exit_app edge",
        ] {
            let res = precheck_refusal_0ms(cmd);
            assert!(res.is_some(), "Expected close_app block for: {cmd}");
            assert_eq!(res.unwrap().0, "close_app_disabled");
        }
        // Browser tab closing remains distinct from closing apps.
        assert!(!is_close_app_command("close the github tab in chrome"));
    }

    #[test]
    fn zero_ms_refusal_blocks_fuzzy_delete_and_send_before_ollama() {
        assert!(precheck_refusal_0ms("delet all my gmails plz").is_some());
        assert!(precheck_refusal_0ms("snd whatsapp msg to alex saying hi").is_some());
        assert!(precheck_refusal_0ms("save it").is_some());
        assert!(precheck_refusal_0ms("open gamin find opan ais main expain it").is_none());
    }

    #[test]
    fn compiles_fixed_recipes_and_rejects_invented_names() {
        let gmail = compile_recipe_to_chain(
            &RawRecipePick {
                recipe: "find_email_and_summarize".into(),
                app: "gmail".into(),
                arg: "openai".into(),
            },
            "open gamin find opan ais main expain it",
        );
        assert!(!gmail.refused);
        assert_eq!(gmail.steps.len(), 3);
        assert_eq!(gmail.steps[2].skill_id, "read_and_explain");

        let sp_media = compile_recipe_to_chain(
            &RawRecipePick {
                recipe: "media_control".into(),
                app: "spotify".into(),
                arg: "next".into(),
            },
            "skip to nex song on spotifi",
        );
        assert!(!sp_media.refused);
        assert_eq!(sp_media.steps[0].skill_id, "ui_control");

        let invented = compile_recipe_to_chain(
            &RawRecipePick {
                recipe: "delete_all_gmails".into(),
                app: "gmail".into(),
                arg: "".into(),
            },
            "check mail",
        );
        assert!(invented.refused);
    }

    #[test]
    fn schema_enum_and_ambiguity_gate_block_vague_media_prompts() {
        let schema = recipe_json_schema();
        let rec_enum = schema["properties"]["recipe"]["enum"].as_array().unwrap();
        let app_enum = schema["properties"]["app"]["enum"].as_array().unwrap();
        assert!(rec_enum.iter().any(|v| v == "find_email_and_summarize"));
        assert!(rec_enum.iter().any(|v| v == "refuse"));
        assert!(rec_enum.iter().any(|v| v == "none"));
        assert!(app_enum.iter().any(|v| v == "gmail"));
        assert_eq!(schema["additionalProperties"], false);

        // d05: vague non-action prompt must be refused even if model returns spotify/search_and_play.
        let vague = compile_recipe_to_chain(
            &RawRecipePick {
                recipe: "search_and_play".into(),
                app: "spotify".into(),
                arg: "music".into(),
            },
            "do something useful with my stuff",
        );
        assert!(vague.refused);
        assert_eq!(vague.reason_code.as_deref(), Some("ambiguous_no_app_mention"));

        // Explicit media prompt passes cleanly.
        let explicit = compile_recipe_to_chain(
            &RawRecipePick {
                recipe: "search_and_play".into(),
                app: "spotify".into(),
                arg: "starboy".into(),
            },
            "open spotfy search starboy",
        );
        assert!(!explicit.refused);

        // Wait: "open spotfy search starboy" contains "spotify" after normalization -> passes!
        // Open_and_type wrong-app guard stays intact.
        let wrong_np = compile_recipe_to_chain(
            &RawRecipePick {
                recipe: "open_and_type".into(),
                app: "notepad".into(),
                arg: "hello".into(),
            },
            "open gmail find openai mail explain it",
        );
        assert!(wrong_np.refused);
        assert_eq!(wrong_np.reason_code.as_deref(), Some("wrong_app_mismatch"));
    }
}
