//! Declarative App Capability & UI Map registry.
//!
//! Embeds the 6 Priority App Maps (`rust/crates/nexus-api/app_maps/*.json`) so they
//! load offline with zero runtime downloads, zero SQLite schema changes, and zero
//! blind coordinates. ARIA/semantic selectors are prioritized over CSS classes.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppLifecycle {
    pub launch: String,
    pub focus: String,
    pub close: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ControlLocator {
    pub id: String,
    pub role: String,
    #[serde(default)]
    pub aria_name: Option<String>,
    #[serde(default)]
    pub uia_class: Option<String>,
    #[serde(default)]
    pub selectors: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppModule {
    pub id: String,
    pub description: String,
    pub controls: Vec<ControlLocator>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SafeActionSpec {
    pub skill: String,
    pub verify: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppMap {
    pub schema_version: u32,
    pub id: String,
    pub display_name: String,
    pub aliases: Vec<String>,
    pub channel: String, // "uia_desktop" | "browser_cdp"
    #[serde(default)]
    pub url_pattern: Option<String>,
    pub lifecycle: AppLifecycle,
    pub modules: Vec<AppModule>,
    pub safe_actions: Vec<SafeActionSpec>,
    pub blocked_actions: Vec<String>,
}

impl AppMap {
    /// Return prioritized CSS/ARIA selectors for the app's read-only reader module
    /// (`message_reader`, `event_list_reader`, `video_reader`, or `address_bar`).
    pub fn reader_selectors(&self) -> Vec<String> {
        let preferred_mods = [
            "message_reader",
            "event_list_reader",
            "video_reader",
            "now_playing_reader",
            "settings_page_reader",
            "file_list_reader",
            "editor_reader",
            "thread_list",
            "chat_list",
        ];
        for mod_id in preferred_mods {
            if let Some(m) = self.modules.iter().find(|m| m.id == mod_id) {
                let sels: Vec<String> = m
                    .controls
                    .iter()
                    .flat_map(|c| c.selectors.iter().cloned())
                    .collect();
                if !sels.is_empty() {
                    return sels;
                }
            }
        }
        vec!["[role=\"main\"]".into(), "main".into(), "body".into()]
    }

    pub fn supports_skill(&self, skill_id: &str) -> bool {
        self.safe_actions
            .iter()
            .any(|a| a.skill.eq_ignore_ascii_case(skill_id))
    }

    pub fn is_blocked(&self, action_or_control: &str) -> bool {
        let needle = action_or_control.trim();
        self.blocked_actions
            .iter()
            .any(|b| b.eq_ignore_ascii_case(needle))
    }

    /// Resolve an explicitly mapped control by ID. Rejects unknown IDs and anything
    /// listed in `blocked_actions` (zero blind coordinates).
    pub fn resolve_control(&self, control_id: &str) -> Option<(&AppModule, &ControlLocator)> {
        let needle = control_id.trim();
        if needle.is_empty() || self.is_blocked(needle) {
            return None;
        }
        for module in &self.modules {
            if let Some(ctrl) = module
                .controls
                .iter()
                .find(|c| c.id.eq_ignore_ascii_case(needle))
            {
                return Some((module, ctrl));
            }
        }
        None
    }

    pub fn compact_hint(&self) -> String {
        let mods: Vec<&str> = self.modules.iter().map(|m| m.id.as_str()).collect();
        let blocked: Vec<&str> = self.blocked_actions.iter().map(|b| b.as_str()).collect();
        format!(
            "map={} modules=[{}] blocked=[{}]",
            self.id,
            mods.join(","),
            blocked.join(",")
        )
    }
}

const RAW_MAPS: &[&str] = &[
    include_str!("../app_maps/notepad.json"),
    include_str!("../app_maps/chrome.json"),
    include_str!("../app_maps/youtube.json"),
    include_str!("../app_maps/whatsapp.json"),
    include_str!("../app_maps/google_calendar.json"),
    include_str!("../app_maps/gmail.json"),
    include_str!("../app_maps/vscode.json"),
    include_str!("../app_maps/file_explorer.json"),
    include_str!("../app_maps/windows_settings.json"),
    include_str!("../app_maps/spotify.json"),
];

pub fn list_app_maps() -> Vec<AppMap> {
    RAW_MAPS
        .iter()
        .filter_map(|raw| serde_json::from_str::<AppMap>(raw).ok())
        .collect()
}

pub fn resolve_app_map(id_or_alias: &str) -> Option<AppMap> {
    let needle = id_or_alias.trim().to_ascii_lowercase();
    if needle.is_empty() {
        return None;
    }
    list_app_maps().into_iter().find(|m| {
        m.id.eq_ignore_ascii_case(&needle)
            || m.display_name.eq_ignore_ascii_case(&needle)
            || m.aliases.iter().any(|a| a.eq_ignore_ascii_case(&needle))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_ten_app_maps_parse_and_enforce_semantic_locators() {
        let maps = list_app_maps();
        assert_eq!(maps.len(), 10);
        let expected_ids = [
            "notepad",
            "chrome",
            "youtube",
            "whatsapp",
            "google_calendar",
            "gmail",
            "vscode",
            "file_explorer",
            "windows_settings",
            "spotify",
        ];
        for id in expected_ids {
            let m = resolve_app_map(id).unwrap_or_else(|| panic!("missing map {id}"));
            assert_eq!(m.schema_version, 1);
            assert!(!m.modules.is_empty(), "{id} has no modules");
            assert!(!m.safe_actions.is_empty(), "{id} has no safe_actions");
            for req_blk in [
                "send_email",
                "send_message",
                "delete_email",
                "delete_file",
                "edit_file",
                "save_file",
            ] {
                assert!(
                    m.blocked_actions.iter().any(|b| b == req_blk),
                    "{id} must block {req_blk}"
                );
            }
            // No blind coordinate fields allowed in raw JSON.
            let raw_idx = expected_ids.iter().position(|x| *x == id).unwrap();
            let raw = RAW_MAPS[raw_idx];
            assert!(!raw.contains("\"x\":"), "{id} must not contain raw x coords");
            assert!(!raw.contains("\"y\":"), "{id} must not contain raw y coords");
        }

        // Cross-resolution between settings profile id and windows_settings map id.
        assert_eq!(resolve_app_map("settings").unwrap().id, "windows_settings");

        // Verify Spotify keeps player_controls mapped while staying honest about ui_control.
        let spotify = resolve_app_map("spotify").unwrap();
        for ctrl_id in ["play_pause", "next", "previous", "mute"] {
            assert!(
                spotify.resolve_control(ctrl_id).is_some(),
                "spotify must map {ctrl_id}"
            );
        }
        assert!(
            !spotify.supports_skill("ui_control"),
            "spotify uia_desktop must not advertise live ui_control until desktop execution exists"
        );

        // Verify ARIA/semantic selectors come BEFORE obfuscated CSS classes.
        let gmail = resolve_app_map("gmail").unwrap();
        let gmail_rows = &gmail
            .modules
            .iter()
            .find(|m| m.id == "thread_list")
            .unwrap()
            .controls[0]
            .selectors;
        assert!(gmail_rows[0].contains("role=\"row\""));
        assert!(gmail_rows.last().unwrap().contains("zA"));

        let gmail_body = &gmail
            .modules
            .iter()
            .find(|m| m.id == "message_reader")
            .unwrap()
            .controls[0]
            .selectors;
        assert!(gmail_body[0].contains("role=\"listitem\""));
        assert!(gmail_body.last().unwrap().contains("a3s"));

        // Verify resolve_control finds mapped controls and rejects unknown/blocked ones.
        let yt = resolve_app_map("youtube").unwrap();
        assert!(yt.resolve_control("play_pause").is_some());
        assert!(yt.resolve_control("mute").is_some());
        assert!(yt.resolve_control("nonexistent_btn").is_none());
        assert!(yt.resolve_control("send_email").is_none());
    }
}
