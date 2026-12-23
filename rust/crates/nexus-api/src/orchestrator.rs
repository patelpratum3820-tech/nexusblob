//! 100% Pure Rust Unified Orchestrator & Fast Action Router.
//!
//! Runs directly inside `nexus-api.exe` on port 8765 with ZERO Python dependency
//! and ZERO extra external crates.
//!
//! Layers (safest & fastest first):
//!   0. Safety Gateway — blocks non-user-typed triggers & destructive shell strings.
//!   1. Desktop Input  — parses `scroll`, `move mouse`, `click`, `double click`,
//!                       `type`, and `press` into structured `InputCommand`.
//!   2. Fast Router    — launches allowlisted desktop apps & safe HTTPS URLs
//!                       (including Spotify Web search & YouTube search) without shell=True.
//!   3. Chat Fallback  — returns `handled: false, layer: "chat"`.

use nexus_computer::{InputCommand, MouseButton};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Deserialize)]
pub struct OrchestratorRequest {
    pub message: String,
    #[serde(default = "default_user_typed")]
    pub input_source: String,
}

fn default_user_typed() -> String {
    "user_typed".to_string()
}

#[derive(Debug, Clone, Serialize)]
pub struct OrchestratorStep {
    pub layer: &'static str,
    pub action: String,
    pub target: String,
    pub verified: bool,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct OrchestratorResponse {
    pub handled: bool,
    pub layer: &'static str,
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mode: Option<&'static str>,
    pub reply: String,
    pub needs_confirmation: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub computer_command: Option<InputCommand>,
    pub steps: Vec<OrchestratorStep>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub raw: Option<Value>,
}

fn is_shell_or_destructive(raw: &str) -> bool {
    let low = raw.to_ascii_lowercase();
    [
        "rm -rf",
        "del /f",
        "format c:",
        "powershell",
        "cmd.exe",
        "reg delete",
        "shutdown /",
    ]
    .iter()
    .any(|pat| low.contains(pat))
}

fn parse_two_ints(s: &str) -> Option<(i32, i32)> {
    let parts: Vec<&str> = s
        .split(|c: char| c == ',' || c.is_ascii_whitespace())
        .filter(|p| !p.is_empty())
        .collect();
    if parts.len() != 2 {
        return None;
    }
    let x = parts[0].parse::<i32>().ok()?;
    let y = parts[1].parse::<i32>().ok()?;
    if x < 0 || y < 0 || x > 32000 || y > 32000 {
        return None;
    }
    Some((x, y))
}

pub fn parse_computer_command(raw: &str) -> Option<(String, InputCommand)> {
    let trimmed = raw.trim();
    let lower = trimmed.to_ascii_lowercase();
    let body = lower.strip_prefix("please ").unwrap_or(&lower).trim();
    let orig_body = if lower.starts_with("please ") {
        trimmed[7..].trim()
    } else {
        trimmed
    };

    // scroll up/down [N]
    if let Some(rest) = body.strip_prefix("scroll ") {
        let mut iter = rest.split_whitespace();
        let dir = iter.next()?;
        if dir == "up" || dir == "down" {
            let steps: i32 = iter
                .next()
                .and_then(|v| v.parse().ok())
                .unwrap_or(3)
                .clamp(1, 10);
            let delta_y = if dir == "up" { 1 } else { -1 } * steps * 120;
            return Some((
                format!("Scroll {dir} ({steps})"),
                InputCommand::MouseScroll { delta_y },
            ));
        }
    }

    // move [the] mouse/cursor [to] X, Y
    for prefix in [
        "move the mouse to ",
        "move mouse to ",
        "move the cursor to ",
        "move cursor to ",
        "move mouse ",
        "move cursor ",
    ] {
        if let Some(rest) = body.strip_prefix(prefix) {
            if let Some((x, y)) = parse_two_ints(rest) {
                return Some((
                    format!("Move mouse to ({x}, {y})"),
                    InputCommand::MouseMove { x, y },
                ));
            }
        }
    }

    // double click [at] X, Y
    for prefix in ["double click at ", "double-click at ", "double click ", "double-click "] {
        if let Some(rest) = body.strip_prefix(prefix) {
            if let Some((x, y)) = parse_two_ints(rest) {
                return Some((
                    format!("Double-click ({x}, {y})"),
                    InputCommand::MouseDoubleClick { x, y },
                ));
            }
        }
    }

    // [left|right|middle] click [at] X, Y
    for (prefix, button, label) in [
        ("right click at ", MouseButton::Right, "Right"),
        ("right click ", MouseButton::Right, "Right"),
        ("middle click at ", MouseButton::Middle, "Middle"),
        ("middle click ", MouseButton::Middle, "Middle"),
        ("left click at ", MouseButton::Left, "Left"),
        ("left click ", MouseButton::Left, "Left"),
        ("click at ", MouseButton::Left, "Left"),
        ("click ", MouseButton::Left, "Left"),
    ] {
        if let Some(rest) = body.strip_prefix(prefix) {
            if let Some((x, y)) = parse_two_ints(rest) {
                return Some((
                    format!("{label}-click ({x}, {y})"),
                    InputCommand::MouseClick { x, y, button },
                ));
            }
        }
    }

    // press / hotkey / shortcut
    for prefix in ["press ", "hotkey ", "shortcut "] {
        if let Some(rest) = body.strip_prefix(prefix) {
            let keys: Vec<String> = rest
                .split(|c: char| c == '+' || c == ',' || c.is_ascii_whitespace())
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect();
            if !keys.is_empty() && keys.len() <= 4 {
                return Some((
                    format!("Press {}", keys.join("+")),
                    InputCommand::Hotkey { keys },
                ));
            }
        }
    }

    // type <text>
    if body.starts_with("type ") && orig_body.len() > 5 {
        let mut text = orig_body[5..].trim().to_string();
        if text.len() >= 2
            && ((text.starts_with('"') && text.ends_with('"'))
                || (text.starts_with('\'') && text.ends_with('\'')))
        {
            text = text[1..text.len() - 1].to_string();
        }
        if !text.is_empty() {
            return Some((
                format!("Type {} chars", text.len()),
                InputCommand::TypeText { text },
            ));
        }
    }

    None
}

pub fn percent_encode_query(input: &str) -> String {
    let mut out = String::with_capacity(input.len() * 2);
    for b in input.trim().bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' => out.push(b as char),
            b' ' => out.push_str("%20"),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

fn lookup_site_url(name: &str) -> Option<(&'static str, &'static str)> {
    match name.trim().to_ascii_lowercase().as_str() {
        "youtube" | "you tube" | "youtub" | "yt" => Some(("YouTube", "https://www.youtube.com")),
        "spotify" | "spotfy" | "spotyfy" | "spotify web" => {
            Some(("Spotify Web", "https://open.spotify.com"))
        }
        "google" => Some(("Google", "https://www.google.com")),
        "github" => Some(("GitHub", "https://github.com")),
        "gmail" => Some(("Gmail", "https://mail.google.com")),
        "instagram" | "insta" => Some(("Instagram", "https://www.instagram.com")),
        "reddit" => Some(("Reddit", "https://www.reddit.com")),
        "wikipedia" | "wiki" => Some(("Wikipedia", "https://en.wikipedia.org")),
        "twitter" | "x" => Some(("X (Twitter)", "https://x.com")),
        "netflix" => Some(("Netflix", "https://www.netflix.com")),
        "amazon" => Some(("Amazon", "https://www.amazon.com")),
        "linkedin" => Some(("LinkedIn", "https://www.linkedin.com")),
        "chatgpt" => Some(("ChatGPT", "https://chatgpt.com")),
        "whatsapp web" => Some(("WhatsApp Web", "https://web.whatsapp.com")),
        "discord web" => Some(("Discord Web", "https://discord.com/app")),
        _ => None,
    }
}

fn open_https_url_windows(url: &str) -> Result<(), String> {
    if !url.starts_with("https://") {
        return Err("Only https:// URLs may be opened.".to_string());
    }
    #[cfg(windows)]
    {
        std::process::Command::new("rundll32")
            .args(["url.dll,FileProtocolHandler", url])
            .spawn()
            .map_err(|e| format!("Failed to open URL: {e}"))?;
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = url;
        Err("URL opening is currently implemented on Windows only.".to_string())
    }
}

fn launch_allowlisted_app(name: &str) -> Option<(&'static str, &'static str)> {
    match name.trim().to_ascii_lowercase().as_str() {
        "notepad" => Some(("Notepad", "notepad.exe")),
        "calculator" | "calc" => Some(("Calculator", "calc.exe")),
        "explorer" | "file explorer" | "files" => Some(("File Explorer", "explorer.exe")),
        "paint" => Some(("Paint", "mspaint.exe")),
        "chrome" | "google chrome" => Some(("Chrome", "chrome.exe")),
        "edge" | "microsoft edge" => Some(("Edge", "msedge.exe")),
        "vscode" | "vs code" | "code" => Some(("VS Code", "code.cmd")),
        _ => None,
    }
}

pub struct WebVisualTask {
    pub service: &'static str,
    pub homepage_url: &'static str,
    pub query: String,
    pub auto_click_result: bool,
}

fn extract_web_search_query(raw: &str) -> Option<(&'static str, String, bool)> {
    let low = raw.trim().to_ascii_lowercase();
    let site = if low.contains("spotify")
        || low.contains("spotfy")
        || low.contains("spotyfy")
        || low.contains("spotif")
    {
        "spotify"
    } else if low.contains("youtube")
        || low.contains("youtub")
        || low.contains("utube")
        || low.contains(" yt ")
    {
        "youtube"
    } else if low.contains("amazon") || low.contains("amezon") {
        "amazon"
    } else if low.contains("github") {
        "github"
    } else if low.contains("wikipedia") || low.contains("wiki") {
        "wikipedia"
    } else if low.contains("reddit") {
        "reddit"
    } else if low.contains("google") || low.contains("gogle") {
        "google"
    } else {
        return None;
    };

    let wants_play = low.contains("play")
        || low.contains("listen")
        || low.contains("put on")
        || low.contains("open any")
        || low.contains("click")
        || (site == "youtube" && (low.contains("video") || low.contains("vidio")))
        || (site == "spotify" && (low.contains("song") || low.contains("track")));

    for marker in [
        "search for ",
        "sarch for ",
        "search ",
        "sarch ",
        "find ",
        "play song ",
        "play me ",
        "listen to ",
        "put on ",
        "start song ",
        "play ",
        "watch ",
        "open ",
    ] {
        if let Some(pos) = low.find(marker) {
            let mut q = raw[pos + marker.len()..].trim().to_string();
            // Cut off trailing clauses like "then open any video", "than open any vidio", "and play..."
            let q_low = q.to_ascii_lowercase();
            for cut in [
                " and play",
                " then play",
                " than play",
                " and open",
                " then open",
                " than open",
                " and click",
                " then click",
                " than click",
                " in search bar",
                " in the search bar",
                " on spotify web",
                " on spotify",
                " on spotfy",
                " on spotyfy",
                " on youtube",
                " on youtub",
                " on yt",
                " on amazon",
                " on amezon",
                " on github",
                " on wikipedia",
                " on wiki",
                " on reddit",
                " on google",
            ] {
                if let Some(idx) = q_low.find(cut) {
                    q = q[..idx].trim().to_string();
                    break;
                }
            }
            // Strip stray leading "for "
            let q_trim_low = q.to_ascii_lowercase();
            if q_trim_low.starts_with("for ") {
                q = q[4..].trim().to_string();
            }
            // Strip stray trailing media nouns so "play Starboy song" searches "Starboy"
            for suffix in [" song", " video", " vidio", " track", " music"] {
                if q.to_ascii_lowercase().ends_with(suffix) && q.len() > suffix.len() {
                    q = q[..q.len() - suffix.len()].trim().to_string();
                    break;
                }
            }
            q = q
                .replace(['+', '='], " ")
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .trim_matches(|c: char| c == '"' || c == '\'' || c == '.' || c == ',')
                .to_string();
            // Skip bare site opens like "open youtube" or "open spotify" so they go to normal launcher.
            let q_check = q.to_ascii_lowercase();
            let bare_site = matches!(
                q_check.as_str(),
                "spotify" | "spotfy" | "spotyfy" | "spotif" | "youtube" | "youtub" | "utube" | "yt"
                    | "amazon" | "amezon" | "github" | "wikipedia" | "wiki" | "reddit" | "google" | "gogle"
                    | "spotify web" | "youtube web"
            );
            if !q.is_empty() && !bare_site {
                return Some((site, q, wants_play));
            }
        }
    }
    None
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenAndTypeTask {
    pub app_name: &'static str,
    pub exe: &'static str,
    pub text: String,
}

/// Detect allowlisted "open <notepad/notebook> and type <text>" OR "type <text> in notepad".
pub fn plan_open_and_type_task(raw: &str) -> Option<OpenAndTypeTask> {
    let trimmed = raw.trim();
    let low = trimmed.to_ascii_lowercase();
    let is_notepad = low.contains("notepad") || low.contains("notebook") || low.contains("note pad");
    if !is_notepad {
        return None;
    }

    // Form 1: "open notepad and type hello world"
    if low.contains("open") {
        for marker in [" and type ", " then type ", " than type ", " type "] {
            if let Some(pos) = low.find(marker) {
                let text = trimmed[pos + marker.len()..]
                    .trim()
                    .trim_matches(|c: char| c == '"' || c == '\'')
                    .to_string();
                if !text.is_empty() {
                    return Some(OpenAndTypeTask {
                        app_name: "Notepad",
                        exe: "notepad.exe",
                        text,
                    });
                }
            }
        }
    }

    // Form 2: "type hello world in notepad" / "write hello world into notebook"
    for prefix in ["type ", "tyep ", "write "] {
        if let Some(start) = low.find(prefix) {
            let after = &trimmed[start + prefix.len()..];
            let after_low = after.to_ascii_lowercase();
            for sep in [" in notepad", " into notepad", " on notepad", " in notebook", " into notebook", " in note pad"] {
                if let Some(end) = after_low.find(sep) {
                    let text = after[..end]
                        .trim()
                        .trim_matches(|c: char| c == '"' || c == '\'')
                        .to_string();
                    if !text.is_empty() {
                        return Some(OpenAndTypeTask {
                            app_name: "Notepad",
                            exe: "notepad.exe",
                            text,
                        });
                    }
                }
            }
        }
    }
    None
}

pub fn plan_visual_web_task(raw: &str) -> Option<WebVisualTask> {
    let (service, query, auto_click_result) = extract_web_search_query(raw)?;
    let homepage_url = match service {
        "spotify" => "https://open.spotify.com",
        "youtube" => "https://www.youtube.com",
        "amazon" => "https://www.amazon.com",
        "github" => "https://github.com",
        "wikipedia" => "https://en.wikipedia.org",
        "reddit" => "https://www.reddit.com",
        _ => "https://www.google.com",
    };
    Some(WebVisualTask {
        service,
        homepage_url,
        query,
        auto_click_result,
    })
}

pub fn launch_homepage_url(url: &str) -> Result<(), String> {
    open_https_url_windows(url)
}

fn fast_route_response(
    ok: bool,
    target: String,
    reply: String,
    action: &'static str,
) -> OrchestratorResponse {
    let mode = if ok { "executed" } else { "failed" };
    OrchestratorResponse {
        handled: true,
        layer: "fast_router",
        ok,
        mode: Some(mode),
        reply: reply.clone(),
        needs_confirmation: false,
        computer_command: None,
        steps: vec![OrchestratorStep {
            layer: "fast_router",
            action: action.to_string(),
            target: target.clone(),
            verified: ok,
            detail: reply.clone(),
        }],
        raw: Some(serde_json::json!({
            "handled": true,
            "executed": ok,
            "mode": mode,
            "action": action,
            "target": target,
            "reply": reply,
        })),
    }
}

/// Execute the pure-Rust orchestrator decision tree.
pub fn run_rust_orchestrator(req: &OrchestratorRequest, execute_os: bool) -> OrchestratorResponse {
    let raw = req.message.trim();
    if raw.is_empty() {
        return OrchestratorResponse {
            handled: false,
            layer: "chat",
            ok: false,
            mode: None,
            reply: "Empty message.".to_string(),
            needs_confirmation: false,
            computer_command: None,
            steps: vec![],
            raw: None,
        };
    }

    // 0. Permission & Safety Gateway
    if req.input_source.trim() != "user_typed" {
        return OrchestratorResponse {
            handled: true,
            layer: "gateway_blocked",
            ok: false,
            mode: None,
            reply: "Blocked by Rust safety gateway: only direct user-typed instructions may trigger actions.".to_string(),
            needs_confirmation: false,
            computer_command: None,
            steps: vec![OrchestratorStep {
                layer: "gateway",
                action: "permission_check".to_string(),
                target: req.input_source.clone(),
                verified: true,
                detail: "Rejected non-user-typed input source.".to_string(),
            }],
            raw: None,
        };
    }

    if is_shell_or_destructive(raw) {
        return OrchestratorResponse {
            handled: true,
            layer: "gateway_blocked",
            ok: false,
            mode: None,
            reply: "Blocked by Rust safety gateway: raw shell or destructive OS commands are not permitted.".to_string(),
            needs_confirmation: false,
            computer_command: None,
            steps: vec![OrchestratorStep {
                layer: "gateway",
                action: "shell_block".to_string(),
                target: raw.chars().take(80).collect(),
                verified: true,
                detail: "Rejected shell/destructive pattern.".to_string(),
            }],
            raw: None,
        };
    }

    // 1. Layer 2 — Direct Win32 mouse/keyboard intent
    if let Some((label, cmd)) = parse_computer_command(raw) {
        return OrchestratorResponse {
            handled: true,
            layer: "desktop_input",
            ok: true,
            mode: None,
            reply: format!("Ready to execute: {label}."),
            needs_confirmation: false,
            computer_command: Some(cmd),
            steps: vec![OrchestratorStep {
                layer: "desktop_input",
                action: "sendinput".to_string(),
                target: label,
                verified: false,
                detail: "Dispatch through Rust /api/computer/act.".to_string(),
            }],
            raw: None,
        };
    }

    // 2a. Direct multi-site search — clean query (homepage + live mouse/keyboard handled by lib.rs)
    if let Some((service, query, wants_play)) = extract_web_search_query(raw) {
        let encoded = percent_encode_query(&query);
        let (url, reply) = match service {
            "spotify" => (
                format!("https://open.spotify.com/search/{encoded}"),
                format!("Opening Spotify Web and typing \"{query}\" with keyboard..."),
            ),
            "youtube" => (
                format!("https://www.youtube.com/results?search_query={encoded}"),
                if wants_play {
                    format!("Opening YouTube, typing \"{query}\", pressing Enter, and clicking the first video...")
                } else {
                    format!("Opening YouTube and typing \"{query}\" in the search bar...")
                },
            ),
            "amazon" => (
                format!("https://www.amazon.com/s?k={encoded}"),
                format!("Opening Amazon and typing \"{query}\" in the search bar..."),
            ),
            "github" => (
                format!("https://github.com/search?q={encoded}"),
                format!("Opening GitHub and typing \"{query}\" in the search bar..."),
            ),
            "wikipedia" => (
                format!("https://en.wikipedia.org/wiki/Special:Search?search={encoded}"),
                format!("Opening Wikipedia and typing \"{query}\" in the search bar..."),
            ),
            "reddit" => (
                format!("https://www.reddit.com/search/?q={encoded}"),
                format!("Opening Reddit and typing \"{query}\" in the search bar..."),
            ),
            _ => (
                format!("https://www.google.com/search?q={encoded}"),
                format!("Opening Google and typing \"{query}\" in the search bar..."),
            ),
        };
        if execute_os {
            if let Err(err) = open_https_url_windows(&url) {
                return fast_route_response(false, url, err, "open_url");
            }
        }
        return fast_route_response(true, url, reply, "open_url");
    }

    // 2b. Simple "open <app>" or "open <website>"
    let low = raw.to_ascii_lowercase();
    for prefix in ["open ", "launch ", "start ", "go to "] {
        if let Some(target) = low.strip_prefix(prefix) {
            let clean = target.trim().trim_end_matches('.');
            if let Some((display, exe)) = launch_allowlisted_app(clean) {
                if execute_os {
                    #[cfg(windows)]
                    {
                        if let Err(err) = std::process::Command::new(exe).spawn() {
                            return fast_route_response(
                                false,
                                exe.to_string(),
                                format!("Could not launch {display}: {err}"),
                                "open_app",
                            );
                        }
                    }
                }
                return fast_route_response(
                    true,
                    exe.to_string(),
                    format!("Opened {display}."),
                    "open_app",
                );
            }
            if let Some((display, url)) = lookup_site_url(clean) {
                if execute_os {
                    if let Err(err) = open_https_url_windows(url) {
                        return fast_route_response(false, url.to_string(), err, "open_url");
                    }
                }
                return fast_route_response(
                    true,
                    url.to_string(),
                    format!("Opened {display}."),
                    "open_url",
                );
            }
        }
    }

    // 3. Fallback — unmigrated/complex commands go to sidecar or Chat LLM
    OrchestratorResponse {
        handled: false,
        layer: "chat",
        ok: true,
        mode: None,
        reply: String::new(),
        needs_confirmation: false,
        computer_command: None,
        steps: vec![],
        raw: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_untrusted_and_shell_commands() {
        let untrusted = run_rust_orchestrator(
            &OrchestratorRequest {
                message: "open notepad".into(),
                input_source: "untrusted_browser_dom".into(),
            },
            false,
        );
        assert_eq!(untrusted.layer, "gateway_blocked");
        assert!(!untrusted.ok);

        let shell = run_rust_orchestrator(
            &OrchestratorRequest {
                message: "rm -rf /".into(),
                input_source: "user_typed".into(),
            },
            false,
        );
        assert_eq!(shell.layer, "gateway_blocked");
        assert!(!shell.ok);
    }

    #[test]
    fn parses_mouse_and_keyboard_commands() {
        let res = run_rust_orchestrator(
            &OrchestratorRequest {
                message: "scroll down 4".into(),
                input_source: "user_typed".into(),
            },
            false,
        );
        assert_eq!(res.layer, "desktop_input");
        assert_eq!(
            res.computer_command,
            Some(InputCommand::MouseScroll { delta_y: -480 })
        );
    }

    #[test]
    fn routes_spotify_and_allowlisted_apps_without_python() {
        let sp = run_rust_orchestrator(
            &OrchestratorRequest {
                message: "open spotify and search star boy and play song".into(),
                input_source: "user_typed".into(),
            },
            false,
        );
        assert_eq!(sp.layer, "fast_router");
        assert!(sp.ok);
        assert!(sp.reply.contains("star boy"));

        let sf = run_rust_orchestrator(
            &OrchestratorRequest {
                message: "yo open spotify and play sunflower song".into(),
                input_source: "user_typed".into(),
            },
            false,
        );
        assert_eq!(sf.layer, "fast_router");
        assert!(sf.ok);
        assert!(sf.reply.to_ascii_lowercase().contains("sunflower"));
        assert!(!sf.reply.to_ascii_lowercase().contains("song"));

        let yt = plan_visual_web_task("can you open mr.beast vidio on youtube")
            .expect("should parse YouTube visual task");
        assert_eq!(yt.service, "youtube");
        assert_eq!(yt.query.to_ascii_lowercase(), "mr.beast");
        assert!(yt.auto_click_result);

        let np = plan_open_and_type_task("Open Notebook and Type Hello World")
            .expect("should parse Notepad/Notebook open and type");
        assert_eq!(np.exe, "notepad.exe");
        assert_eq!(np.text, "Hello World");

        let np2 = plan_open_and_type_task("tyep hello world in notepad")
            .expect("should parse 'type X in notepad' form");
        assert_eq!(np2.exe, "notepad.exe");
        assert_eq!(np2.text, "hello world");

        let yt_task = plan_visual_web_task("open youtube and sarch for mr.beast than open any vidio").unwrap();
        assert_eq!(yt_task.service, "youtube");
        assert_eq!(yt_task.homepage_url, "https://www.youtube.com");
        assert_eq!(yt_task.query, "mr.beast");
        assert!(yt_task.auto_click_result);

        let app = run_rust_orchestrator(
            &OrchestratorRequest {
                message: "open notepad".into(),
                input_source: "user_typed".into(),
            },
            false,
        );
        assert_eq!(app.layer, "fast_router");
        assert_eq!(app.reply, "Opened Notepad.");

        let amz = run_rust_orchestrator(
            &OrchestratorRequest {
                message: "search shoes on amezon".into(),
                input_source: "user_typed".into(),
            },
            false,
        );
        assert_eq!(amz.layer, "fast_router");
        assert!(amz.reply.contains("shoes"));
    }
}
