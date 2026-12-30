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
        "gmail" | "email" | "mail" | "google mail" => Some(("Gmail", "https://mail.google.com")),
        "calendar" | "calender" | "google calendar" | "google calender" => {
            Some(("Google Calendar", "https://calendar.google.com"))
        }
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

#[cfg(windows)]
fn resolve_windows_app_candidates(exe: &str) -> Vec<std::path::PathBuf> {
    let mut candidates = Vec::new();
    let local_app_data = std::env::var_os("LOCALAPPDATA").map(std::path::PathBuf::from);
    if exe.eq_ignore_ascii_case("chrome.exe") {
        candidates.push(std::path::PathBuf::from(
            r"C:\Program Files\Google\Chrome\Application\chrome.exe",
        ));
        candidates.push(std::path::PathBuf::from(
            r"C:\Program Files (x86)\Google\Chrome\Application\chrome.exe",
        ));
        if let Some(local) = local_app_data {
            candidates.push(local.join(r"Google\Chrome\Application\chrome.exe"));
        }
    } else if exe.eq_ignore_ascii_case("msedge.exe") {
        candidates.push(std::path::PathBuf::from(
            r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe",
        ));
        candidates.push(std::path::PathBuf::from(
            r"C:\Program Files\Microsoft\Edge\Application\msedge.exe",
        ));
        if let Some(local) = local_app_data {
            candidates.push(local.join(r"Microsoft\Edge\Application\msedge.exe"));
        }
    }
    candidates
}

#[cfg(windows)]
fn spawn_allowlisted_app(exe: &str) -> std::io::Result<std::process::Child> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    for candidate in resolve_windows_app_candidates(exe) {
        if candidate.is_file() {
            return std::process::Command::new(candidate)
                .creation_flags(CREATE_NO_WINDOW)
                .spawn();
        }
    }

    std::process::Command::new(exe)
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
}

fn launch_allowlisted_app(name: &str) -> Option<(&'static str, &'static str)> {
    match name.trim().to_ascii_lowercase().as_str() {
        "notepad" | "notpad" | "nodepad" | "node pad" | "note pad" | "not pad" | "no pad" | "note bad" | "notebook" => {
            Some(("Notepad", "notepad.exe"))
        }
        "calculator" | "calc" => Some(("Calculator", "calc.exe")),
        "explorer" | "file explorer" | "files" => Some(("File Explorer", "explorer.exe")),
        "paint" => Some(("Paint", "mspaint.exe")),
        "chrome" | "google chrome" | "chrome browser" => Some(("Chrome", "chrome.exe")),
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
        || low.contains("start")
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
        "start new ",
        "start latest ",
        "start a ",
        "start ",
        "play new ",
        "play latest ",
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
            // Normalize spaces and strip trailing punctuation (like '?' or '!') FIRST
            // so trailing nouns like "video?" strip cleanly.
            q = q
                .replace(['+', '='], " ")
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .trim_matches(|c: char| matches!(c, '"' | '\'' | '.' | ',' | '?' | '!'))
                .to_string();
            // Strip stray leading filler words (e.g. "for ", "new ", "latest ", "a ", "the ")
            loop {
                let q_low_lead = q.to_ascii_lowercase();
                let mut stripped = false;
                for lead in ["for ", "new ", "latest ", "a ", "the ", "some "] {
                    if q_low_lead.starts_with(lead) && q.len() > lead.len() {
                        q = q[lead.len()..].trim().to_string();
                        stripped = true;
                        break;
                    }
                }
                if !stripped {
                    break;
                }
            }
            // Strip stray trailing media/filler nouns so "X new video?" searches "X"
            loop {
                let q_low_suf = q.to_ascii_lowercase();
                let mut stripped = false;
                for suffix in [
                    " song",
                    " video",
                    " vidio",
                    " track",
                    " music",
                    " new",
                    " latest",
                    " for me",
                    " please",
                    " website",
                    " app",
                ] {
                    if q_low_suf.ends_with(suffix) && q.len() > suffix.len() {
                        q = q[..q.len() - suffix.len()].trim().to_string();
                        stripped = true;
                        break;
                    }
                }
                if !stripped {
                    break;
                }
            }
            q = q
                .trim_matches(|c: char| matches!(c, '"' | '\'' | '.' | ',' | '?' | '!'))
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
    pub is_python_code: bool,
    pub suggested_filename: String,
}

fn expand_requested_text(raw_text: &str) -> (String, bool, String) {
    let trimmed = raw_text.trim().trim_matches(|c: char| c == '"' || c == '\'');
    let low = trimmed.to_ascii_lowercase();
    let mentions_python = low.contains("python") || low.contains("paython") || low.contains("pyhton");
    let mentions_hello =
        low.contains("hello") || low.contains("halo") || low.contains("helo") || low.contains("hlo");
    let mentions_world = low.contains("world") || low.contains("worl") || low.contains("wrold");

    if mentions_python && mentions_hello && mentions_world {
        return (
            "print(\"Hello, World!\")".to_string(),
            true,
            "hello_world.py".to_string(),
        );
    }
    if mentions_python {
        return (
            format!("# {trimmed}\nprint(\"Hello, World!\")"),
            true,
            "script.py".to_string(),
        );
    }
    (trimmed.to_string(), false, "note.txt".to_string())
}

/// Detect allowlisted "open <notepad/notebook> and type <text>" OR "type <text> in notepad".
pub fn plan_open_and_type_task(raw: &str) -> Option<OpenAndTypeTask> {
    let trimmed = raw.trim();
    let low = trimmed.to_ascii_lowercase();
    let is_notepad = low.contains("notepad")
        || low.contains("notpad")
        || low.contains("nodepad")
        || low.contains("notebook")
        || low.contains("note pad")
        || low.contains("not pad");
    if !is_notepad {
        return None;
    }

    // Form 1: "open notepad and type hello world" / "open notpad and type helo world in notpad"
    if low.contains("open") {
        for marker in [" and type ", " and tyep ", " then type ", " than type ", " type ", " write "] {
            if let Some(pos) = low.find(marker) {
                let mut raw_text = trimmed[pos + marker.len()..].trim();
                let raw_low = raw_text.to_ascii_lowercase();
                for sep in [
                    " in notepad",
                    " in notpad",
                    " into notepad",
                    " into notpad",
                    " on notepad",
                    " on notpad",
                    " in notebook",
                    " into notebook",
                    " in note pad",
                    " in not pad",
                ] {
                    if let Some(end) = raw_low.find(sep) {
                        raw_text = raw_text[..end].trim();
                        break;
                    }
                }
                if !raw_text.is_empty() {
                    let (text, is_python_code, suggested_filename) = expand_requested_text(raw_text);
                    return Some(OpenAndTypeTask {
                        app_name: "Notepad",
                        exe: "notepad.exe",
                        text,
                        is_python_code,
                        suggested_filename,
                    });
                }
            }
        }
    }

    // Form 2: "type hello world in notepad" / "write python hello world into notebook"
    for prefix in ["type ", "tyep ", "write "] {
        if let Some(start) = low.find(prefix) {
            let after = &trimmed[start + prefix.len()..];
            let after_low = after.to_ascii_lowercase();
            for sep in [
                " in notepad",
                " in notpad",
                " into notepad",
                " into notpad",
                " on notepad",
                " on notpad",
                " in notebook",
                " into notebook",
                " in note pad",
                " in not pad",
            ] {
                if let Some(end) = after_low.find(sep) {
                    let raw_text = after[..end].trim();
                    if !raw_text.is_empty() {
                        let (text, is_python_code, suggested_filename) = expand_requested_text(raw_text);
                        return Some(OpenAndTypeTask {
                            app_name: "Notepad",
                            exe: "notepad.exe",
                            text,
                            is_python_code,
                            suggested_filename,
                        });
                    }
                }
            }
        }
    }
    None
}

/// Find the center coordinates of a YouTube "Skip" / "Skip Ad" button from OCR word boxes.
/// Restricts matching to the lower-right video player region to avoid clicking video titles.
pub fn find_skip_ad_button(
    boxes: &[crate::ocr_win::OcrWordBox],
    screen_width: i32,
    screen_height: i32,
) -> Option<(i32, i32)> {
    let min_x = (screen_width as f32 * 0.45) as i32;
    let min_y = (screen_height as f32 * 0.35) as i32;
    let max_y = (screen_height as f32 * 0.90) as i32;
    for b in boxes {
        let word = b
            .text
            .trim()
            .trim_matches(|c: char| !c.is_ascii_alphanumeric())
            .to_ascii_lowercase();
        if word == "skip" {
            let cx = b.x + (b.width / 2);
            let cy = b.y + (b.height / 2);
            if cx >= min_x && cy >= min_y && cy <= max_y {
                return Some((cx, cy));
            }
        }
    }
    None
}

/// Resolve a user-spoken/typed save location (e.g. "in d drive", "desktop", "documents")
/// and verify it actually exists on disk before saving.
pub fn resolve_save_directory(user_reply: &str) -> Result<std::path::PathBuf, String> {
    let low = user_reply.trim().to_ascii_lowercase();
    if low.contains("..") {
        return Err("Invalid folder path. Please choose a drive or folder like D drive, Desktop, or Documents.".into());
    }

    // Check explicit named user folders first
    if let Ok(profile) = std::env::var("USERPROFILE") {
        let base = std::path::PathBuf::from(profile);
        for (keyword, folder) in [
            ("desktop", "Desktop"),
            ("documents", "Documents"),
            ("document", "Documents"),
            ("downloads", "Downloads"),
            ("download", "Downloads"),
        ] {
            if low.contains(keyword) {
                let target = base.join(folder);
                if target.exists() && target.is_dir() {
                    return Ok(target);
                }
                return Err(format!(
                    "I couldn't find your {folder} folder. Where else should I save it?"
                ));
            }
        }
    }

    // Match drive letters like "d drive", "in d drive", "d:", "e frive" (typo-tolerant!)
    let tokens: Vec<&str> = low
        .split(|c: char| !c.is_ascii_alphanumeric() && c != ':')
        .filter(|t| !t.is_empty())
        .collect();
    for (idx, tok) in tokens.iter().enumerate() {
        let letter: Option<char> = if tok.len() == 2 && tok.ends_with(':') {
            tok.chars().next().filter(|c| c.is_ascii_alphabetic())
        } else if tok.len() == 1
            && tok.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
            && tokens
                .get(idx + 1)
                .is_some_and(|next| *next == "drive" || *next == "frive" || *next == "driv" || *next == "disk")
        {
            tok.chars().next()
        } else {
            None
        };

        if let Some(ch) = letter {
            let upper = ch.to_ascii_uppercase();
            let path = std::path::PathBuf::from(format!("{upper}:\\"));
            if path.exists() && path.is_dir() {
                return Ok(path);
            }
            return Err(format!(
                "I couldn't find {upper}: drive on this PC. Where else should I save it? (for example: C drive, Desktop, or Documents)"
            ));
        }
    }

    Err("I couldn't tell which drive or folder you meant. Please say a location like D drive, Desktop, or Documents.".into())
}

/// Write a file safely without overwriting any existing file.
pub fn write_non_overwriting_file(
    dir: &std::path::Path,
    filename: &str,
    content: &str,
) -> Result<std::path::PathBuf, String> {
    let safe_name = std::path::Path::new(filename)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("note.txt");
    let stem = std::path::Path::new(safe_name)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("note");
    let ext = std::path::Path::new(safe_name)
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("txt");

    let mut candidate = dir.join(safe_name);
    let mut counter = 1u32;
    while candidate.exists() && counter <= 100 {
        candidate = dir.join(format!("{stem}_{counter}.{ext}"));
        counter += 1;
    }
    if candidate.exists() {
        return Err("Too many files with the same name already exist in that folder.".into());
    }
    std::fs::write(&candidate, content)
        .map_err(|e| format!("Failed to save file at {}: {e}", candidate.display()))?;
    Ok(candidate)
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

/// Detect whether the user explicitly asked for a new tab/page.
pub fn wants_new_page(raw: &str) -> bool {
    let low = raw.to_ascii_lowercase();
    low.contains("new page") || low.contains("new tab") || low.contains("another tab") || low.contains("another page")
}

/// Detect a bare `"open spotify"` / `"open youtube"` command so Rust remembers the active service
/// for follow-up `"play <song>"` commands on the same tab.
pub fn detect_bare_media_service(raw: &str) -> Option<&'static str> {
    let low = raw.trim().to_ascii_lowercase();
    if !(low.starts_with("open ") || low.contains(" open ")) {
        return None;
    }
    if low.contains("spotify") || low.contains("spotfy") || low.contains("spotyfy") {
        Some("spotify")
    } else if low.contains("youtube") || low.contains("youtub") || low.contains("utube") {
        Some("youtube")
    } else {
        None
    }
}

/// Build a follow-up visual web task when the user says `"play <query>"` right after
/// `"open spotify"` or `"open youtube"` without repeating the site name.
pub fn plan_follow_up_web_task(raw: &str, last_service: &str) -> Option<WebVisualTask> {
    let service = match last_service {
        "spotify" => "spotify",
        "youtube" => "youtube",
        _ => return None,
    };
    let trimmed = raw.trim();
    let low = trimmed.to_ascii_lowercase();
    for prefix in [
        "play song ",
        "play ",
        "search for ",
        "search ",
        "find ",
        "watch ",
        "listen to ",
        "put on ",
    ] {
        if let Some(pos) = low.find(prefix) {
            let mut q = trimmed[pos + prefix.len()..]
                .trim()
                .trim_matches(|c: char| matches!(c, '"' | '\'' | '.' | ',' | '?' | '!'))
                .to_string();
            for suffix in [" on new page", " in new page", " on new tab", " in new tab", " new page", " new tab", " song", " video", " track"] {
                let q_low = q.to_ascii_lowercase();
                if q_low.ends_with(suffix) && q.len() > suffix.len() {
                    q = q[..q.len() - suffix.len()].trim().to_string();
                }
            }
            if !q.is_empty() {
                let homepage_url = if service == "spotify" {
                    "https://open.spotify.com"
                } else {
                    "https://www.youtube.com"
                };
                return Some(WebVisualTask {
                    service,
                    homepage_url,
                    query: q,
                    auto_click_result: true,
                });
            }
        }
    }
    None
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
/// Guard: distinguish informational questions ("How do I close Spotify?")
/// from real desktop commands ("Close Spotify"). Ambiguous questions go to AI chat.
fn is_question_about_action(raw: &str) -> bool {
    let low = raw.trim().to_ascii_lowercase();
    for prefix in [
        "how do i ",
        "how to ",
        "how can i ",
        "how does ",
        "how do you ",
        "why did ",
        "why doesn't ",
        "why cant ",
        "why can't ",
        "why is ",
        "what is ",
        "what does ",
        "what happens if ",
        "explain how ",
        "explain ",
        "tell me how ",
        "tell me about ",
        "describe ",
    ] {
        if low.starts_with(prefix) {
            return true;
        }
    }
    false
}

/// Universal fallback for `"open <installed app>"` when no hardcoded exe or URL matches.
/// Uses Windows Start Search (`Win` -> type app name -> `Enter`).
/// Strictly blocks shells, scripting hosts, and admin/system tools.
pub fn plan_windows_search_launch(raw: &str) -> Option<String> {
    let mut low = raw.trim().to_ascii_lowercase();
    for polite in [
        "please ",
        "can you ",
        "could you ",
        "would you ",
        "hey nexus ",
        "hey ",
        "yo ",
        "ok ",
        "okay ",
        "nexus ",
    ] {
        if let Some(rest) = low.strip_prefix(polite) {
            low = rest.trim().to_string();
        }
    }
    let target = ["open ", "launch ", "start "]
        .iter()
        .find_map(|p| low.strip_prefix(p))?;
    let mut clean = target
        .trim()
        .trim_matches(|c: char| matches!(c, '"' | '\'' | '.' | ',' | '?' | '!'))
        .trim()
        .to_string();
    for suffix in [" for me", " please", " app", " application", " program"] {
        if clean.ends_with(suffix) && clean.len() > suffix.len() {
            clean = clean[..clean.len() - suffix.len()].trim().to_string();
        }
    }
    // Reject empty, too-long, URLs, or multi-clause commands.
    if clean.is_empty()
        || clean.len() > 40
        || clean.contains("http")
        || clean.contains(" and ")
        || clean.contains(" then ")
        || clean.contains("new tab")
        || clean.contains(" tab")
        || clean.contains(" teb")
    {
        return None;
    }
    // Safety blocklist: never auto-launch shells, admin tools, or scripting hosts.
    let blocked = [
        "cmd",
        "command prompt",
        "powershell",
        "pwsh",
        "terminal",
        "wt",
        "regedit",
        "registry",
        "diskpart",
        "format",
        "shutdown",
        "restart",
        "reboot",
        "wscript",
        "cscript",
        "mshta",
        "rundll32",
        "bash",
        "wsl",
        "gpedit",
        "services",
        "msconfig",
        "control panel",
        "task manager",
        "taskmgr",
    ];
    if blocked.iter().any(|b| clean == *b || clean.starts_with(&format!("{b} "))) {
        return None;
    }
    // Only safe app name characters.
    if !clean
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '-' | '.' | '+'))
    {
        return None;
    }
    Some(clean)
}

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

    // 0. Questions about how to do something ("How do I close Spotify?")
    // must go to AI chat instead of executing OS actions blindly.
    if is_question_about_action(raw) {
        return OrchestratorResponse {
            handled: false,
            layer: "chat",
            ok: true,
            mode: None,
            reply: String::new(),
            needs_confirmation: false,
            computer_command: None,
            steps: vec![],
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

    // 2a-0. In-app tab controls: Notepad ("open new tab in notepad" / "close tab in notepad")
    // and Browser ("open new tab" / "close tab" / "close this tab on chrome").
    let low_tab = raw.trim().to_ascii_lowercase();
    let mentions_notepad_tab = low_tab.contains("notepad")
        || low_tab.contains("notpad")
        || low_tab.contains("note pad")
        || low_tab.contains("not pad")
        || low_tab.contains("notebook");

    if mentions_notepad_tab && (low_tab.contains("new tab") || low_tab.contains("open tab") || low_tab.contains("add tab")) {
        if execute_os {
            #[cfg(windows)]
            {
                if let Some(w) = nexus_computer::list_open_windows().into_iter().find(|win| {
                    !win.is_blocked
                        && (win.exe_name.eq_ignore_ascii_case("notepad.exe")
                            || win.title.to_ascii_lowercase().contains("notepad"))
                }) {
                    let _ = nexus_computer::perform_window_action(
                        w.hwnd,
                        &nexus_computer::WindowAction::Activate,
                    );
                }
            }
        }
        return OrchestratorResponse {
            handled: true,
            layer: "desktop_input",
            ok: true,
            mode: None,
            reply: "Opened a new tab in Notepad.".to_string(),
            needs_confirmation: false,
            computer_command: Some(InputCommand::Hotkey {
                keys: vec!["Ctrl".into(), "N".into()],
            }),
            steps: vec![OrchestratorStep {
                layer: "desktop_input",
                action: "hotkey".to_string(),
                target: "Ctrl+N".to_string(),
                verified: false,
                detail: "Open a new tab in Windows 11 Notepad.".to_string(),
            }],
            raw: None,
        };
    }

    let wants_close_tab = low_tab.contains("close")
        && (low_tab.contains("tab") || low_tab.contains("teb"));
    if wants_close_tab {
        let target_label = if mentions_notepad_tab { "Notepad" } else { "browser" };
        if execute_os {
            #[cfg(windows)]
            {
                if mentions_notepad_tab {
                    if let Some(w) = nexus_computer::list_open_windows().into_iter().find(|win| {
                        !win.is_blocked
                            && (win.exe_name.eq_ignore_ascii_case("notepad.exe")
                                || win.title.to_ascii_lowercase().contains("notepad"))
                    }) {
                        let _ = nexus_computer::perform_window_action(
                            w.hwnd,
                            &nexus_computer::WindowAction::Activate,
                        );
                    }
                } else {
                    let browsers = ["chrome.exe", "msedge.exe", "brave.exe", "firefox.exe", "opera.exe"];
                    if let Some(w) = nexus_computer::list_open_windows().into_iter().find(|win| {
                        !win.is_blocked && browsers.iter().any(|b| win.exe_name.eq_ignore_ascii_case(b))
                    }) {
                        let _ = nexus_computer::perform_window_action(
                            w.hwnd,
                            &nexus_computer::WindowAction::Activate,
                        );
                    }
                }
            }
        }
        return OrchestratorResponse {
            handled: true,
            layer: "desktop_input",
            ok: true,
            mode: None,
            reply: format!("Closed the current {target_label} tab."),
            needs_confirmation: false,
            computer_command: Some(InputCommand::Hotkey {
                keys: vec!["Ctrl".into(), "W".into()],
            }),
            steps: vec![OrchestratorStep {
                layer: "desktop_input",
                action: "hotkey".to_string(),
                target: "Ctrl+W".to_string(),
                verified: false,
                detail: format!("Close active {target_label} tab."),
            }],
            raw: None,
        };
    }

    if low_tab.contains("new tab")
        && (low_tab.contains("open") || low_tab.contains("chrome") || low_tab.contains("crome") || low_tab.contains("edge") || low_tab.contains("browser"))
    {
        if execute_os {
            let _ = open_https_url_windows("https://www.google.com");
        }
        return fast_route_response(
            true,
            "https://www.google.com".to_string(),
            "Opened a new browser tab.".to_string(),
            "open_url",
        );
    }

    // 2a-1. Allowlisted "close <app>" using native Win32 WM_CLOSE (works reliably on Windows 11 UWP/modern apps too).
    for prefix in ["close ", "quit ", "exit "] {
        let mut norm = raw.trim().to_ascii_lowercase();
        for polite in ["please ", "can you ", "could you ", "hey ", "yo "] {
            if let Some(rest) = norm.strip_prefix(polite) {
                norm = rest.trim().to_string();
            }
        }
        if let Some(target) = norm.strip_prefix(prefix) {
            let clean = target
                .trim()
                .trim_matches(|c: char| matches!(c, '"' | '\'' | '.' | ',' | '?' | '!'))
                .trim();
            let close_spec: Option<(&'static str, &'static [&'static str], &'static [&'static str])> =
                match clean {
                    "notepad" | "notpad" | "nodepad" | "node pad" | "note pad" | "not pad" | "no pad" | "note bad" | "notebook" => {
                        Some(("Notepad", &["notepad.exe"], &["notepad"]))
                    }
                    "chrome" | "crome" | "google chrome" => {
                        Some(("Chrome", &["chrome.exe"], &["google chrome"]))
                    }
                    "edge" | "microsoft edge" => {
                        Some(("Edge", &["msedge.exe"], &["microsoft edge"]))
                    }
                    "calculator" | "calc" => {
                        Some(("Calculator", &["calculatorapp.exe", "calc.exe"], &["calculator"]))
                    }
                    "paint" => Some(("Paint", &["mspaint.exe"], &["paint"])),
                    "spotify" | "spotfy" | "spotyfy" => {
                        Some(("Spotify", &["spotify.exe"], &["spotify"]))
                    }
                    "vs code" | "vscode" | "code" => {
                        Some(("VS Code", &["code.exe"], &["visual studio code"]))
                    }
                    "explorer" | "file explorer" | "files" => {
                        Some(("File Explorer", &["explorer.exe"], &["file explorer"]))
                    }
                    _ => None,
                };
            if let Some((display, exes, title_hints)) = close_spec {
                let _ = (execute_os, exes, title_hints);
                return fast_route_response(
                    false,
                    display.to_string(),
                    format!("Closing apps ({display}) is disabled for safety."),
                    "close_app",
                );
            }
        }
    }

    // 2b. Simple "open <app>" or "open <website>" (handles polite prefixes & voice punctuation)
    let mut low = raw.trim().to_ascii_lowercase();
    for polite in [
        "please ",
        "can you ",
        "could you ",
        "would you ",
        "hey nexus ",
        "hey ",
        "yo ",
        "ok ",
        "okay ",
        "nexus ",
    ] {
        if let Some(rest) = low.strip_prefix(polite) {
            low = rest.trim().to_string();
        }
    }
    for prefix in ["open ", "launch ", "start ", "go to "] {
        if let Some(target) = low.strip_prefix(prefix) {
            let mut clean = target
                .trim()
                .trim_matches(|c: char| matches!(c, '"' | '\'' | '.' | ',' | '?' | '!'))
                .trim()
                .to_string();
            for suffix in [
                " in chrome",
                " in crome",
                " in creom",
                " on chrome",
                " on crome",
                " in edge",
                " in browser",
                " on browser",
                " for me",
                " please",
                " website",
                " web",
                " app",
            ] {
                if clean.ends_with(suffix) && clean.len() > suffix.len() {
                    clean = clean[..clean.len() - suffix.len()].trim().to_string();
                }
            }
            if let Some((display, exe)) = launch_allowlisted_app(&clean) {
                if execute_os {
                    #[cfg(windows)]
                    {
                        if let Err(err) = spawn_allowlisted_app(exe) {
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
            if let Some((display, url)) = lookup_site_url(&clean) {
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

        let tr = plan_visual_web_task("Open Spotify and play trending song.")
            .expect("should parse Spotify trending voice task");
        assert_eq!(tr.service, "spotify");
        assert_eq!(tr.query.to_ascii_lowercase(), "trending");
        assert!(tr.auto_click_result);

        assert_eq!(detect_bare_media_service("open spotify"), Some("spotify"));
        assert_eq!(detect_bare_media_service("open youtube"), Some("youtube"));
        assert!(wants_new_page("play starboy on new page"));
        assert!(!wants_new_page("play starboy"));
        let fu = plan_follow_up_web_task("play starboy", "spotify")
            .expect("should plan follow-up play command on already-open Spotify");
        assert_eq!(fu.service, "spotify");
        assert_eq!(fu.query.to_ascii_lowercase(), "starboy");

        let yt = plan_visual_web_task("can you open mr.beast vidio on youtube")
            .expect("should parse YouTube visual task");
        assert_eq!(yt.service, "youtube");
        assert_eq!(yt.query.to_ascii_lowercase(), "mr.beast");
        assert!(yt.auto_click_result);

        let yt_voice = plan_visual_web_task("Can you open YouTube and start new Mr. Based video?")
            .expect("should parse voice YouTube task with 'start new' and '?'");
        assert_eq!(yt_voice.service, "youtube");
        assert_eq!(yt_voice.query, "Mr. Based");
        assert!(yt_voice.auto_click_result);

        let np = plan_open_and_type_task("Open Notebook and Type Hello World")
            .expect("should parse Notepad/Notebook open and type");
        assert_eq!(np.exe, "notepad.exe");
        assert_eq!(np.text, "Hello World");

        let np2 = plan_open_and_type_task("tyep hello world in notepad")
            .expect("should parse 'type X in notepad' form");
        assert_eq!(np2.exe, "notepad.exe");
        assert_eq!(np2.text, "hello world");

        let np3 = plan_open_and_type_task("open notpad and type helo world in notpad")
            .expect("should parse typo 'notpad' and strip trailing 'in notpad'");
        assert_eq!(np3.exe, "notepad.exe");
        assert_eq!(np3.text, "helo world");

        let py = plan_open_and_type_task("open notepad and type paython code halo worl")
            .expect("should parse typo-tolerant Python Hello World");
        assert!(py.is_python_code);
        assert_eq!(py.text, "print(\"Hello, World!\")");
        assert_eq!(py.suggested_filename, "hello_world.py");

        let skip = find_skip_ad_button(
            &[
                crate::ocr_win::OcrWordBox {
                    text: "Skip".into(),
                    x: 1200,
                    y: 700,
                    width: 60,
                    height: 30,
                },
                crate::ocr_win::OcrWordBox {
                    text: "Skip".into(),
                    x: 100,
                    y: 100,
                    width: 40,
                    height: 20,
                },
            ],
            1920,
            1080,
        );
        assert_eq!(skip, Some((1230, 715)));

        // Non-existent drive letter must return friendly error
        let missing = resolve_save_directory("in z frive");
        assert!(missing.is_err());
        assert!(missing.unwrap_err().contains("Z:"));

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

        for sp_cmd in ["Open Spotify.", "can you open spotify?", "please open spotify for me!"] {
            let sp_open = run_rust_orchestrator(
                &OrchestratorRequest {
                    message: sp_cmd.into(),
                    input_source: "user_typed".into(),
                },
                false,
            );
            assert_eq!(sp_open.layer, "fast_router", "failed for {sp_cmd}");
            assert!(sp_open.ok, "not ok for {sp_cmd}");
            assert_eq!(sp_open.reply, "Opened Spotify Web.");
        }

        let ct = run_rust_orchestrator(
            &OrchestratorRequest {
                message: "close tab on chrome".into(),
                input_source: "user_typed".into(),
            },
            false,
        );
        assert!(ct.handled && ct.ok);
        assert_eq!(ct.layer, "desktop_input");

        let ca = run_rust_orchestrator(
            &OrchestratorRequest {
                message: "close notepad".into(),
                input_source: "user_typed".into(),
            },
            false,
        );
        assert!(ca.handled && !ca.ok);
        assert!(ca.reply.to_ascii_lowercase().contains("disabled"));

        let nt = run_rust_orchestrator(
            &OrchestratorRequest {
                message: "open new tab in notepad".into(),
                input_source: "user_typed".into(),
            },
            false,
        );
        assert!(nt.handled && nt.ok);
        assert_eq!(nt.reply, "Opened a new tab in Notepad.");

        let cal = run_rust_orchestrator(
            &OrchestratorRequest {
                message: "open calendar".into(),
                input_source: "user_typed".into(),
            },
            false,
        );
        assert!(cal.handled && cal.ok);
        assert_eq!(cal.reply, "Opened Google Calendar.");

        let gm = run_rust_orchestrator(
            &OrchestratorRequest {
                message: "open gmail".into(),
                input_source: "user_typed".into(),
            },
            false,
        );
        assert!(gm.handled && gm.ok);
        assert_eq!(gm.reply, "Opened Gmail.");

        for (cmd, expected) in [
            ("open calendar in chrome", "Opened Google Calendar."),
            ("open gmail in creom", "Opened Gmail."),
            ("close teb", "Closed the current browser tab."),
            ("close tebs in chrome", "Closed the current browser tab."),
        ] {
            let r = run_rust_orchestrator(
                &OrchestratorRequest {
                    message: cmd.into(),
                    input_source: "user_typed".into(),
                },
                false,
            );
            assert!(r.handled && r.ok, "failed for {cmd}");
            assert_eq!(r.reply, expected, "unexpected reply for {cmd}");
        }

        // Universal Windows Search launcher (any installed app, blocking shells/admin tools)
        assert_eq!(plan_windows_search_launch("open Discord"), Some("discord".into()));
        assert_eq!(plan_windows_search_launch("please open Telegram app!"), Some("telegram".into()));
        assert_eq!(plan_windows_search_launch("open Steam"), Some("steam".into()));
        assert_eq!(plan_windows_search_launch("open powershell"), None);
        assert_eq!(plan_windows_search_launch("open cmd"), None);
        assert_eq!(plan_windows_search_launch("open regedit"), None);

        // Question guard: informational questions must NOT execute OS actions.
        for q in [
            "How do I close Spotify?",
            "how to open a new tab in chrome",
            "explain how to open notepad",
            "what happens if I close tab",
        ] {
            let qr = run_rust_orchestrator(
                &OrchestratorRequest {
                    message: q.into(),
                    input_source: "user_typed".into(),
                },
                false,
            );
            assert!(!qr.handled, "question should route to chat: {q}");
            assert_eq!(qr.layer, "chat", "question should route to chat: {q}");
        }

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
