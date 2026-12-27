//! Phase C: Declarative Application Profile Registry.
//!
//! Strictly separates app-specific hints, selectors, URL patterns, and capabilities
//! from the universal skill execution engine (`universal_skill.rs`).
//! Contains ZERO execution logic and ZERO hardcoded screen coordinates.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChannelKind {
    UiaDesktop,
    BrowserCdp,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AppCapability {
    SearchAndSelect,
    TabManagement,
    UrlNavigation,
    TextEntry,
    ReadAndExplain,
    UiControl,
    AppLifecycle,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CdpProfileConfig {
    pub home_url: String,
    pub tab_url_hint: String,
    pub search_selectors: Vec<String>,
    pub submit_button_selectors: Vec<String>,
    /// Optional `{query}` template used only if SPA submit does not navigate.
    pub results_url_template: Option<String>,
    pub result_selectors: Vec<String>,
    pub ad_container_selectors: Vec<String>,
    pub verify_url_pattern: String,
}

/// Minimal declarative profile separating app hints from universal skill logic.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppProfile {
    pub id: String,
    pub display_name: String,
    pub aliases: Vec<String>,
    pub channel: ChannelKind,
    pub capabilities: Vec<AppCapability>,
    pub window_hints: Vec<String>,
    pub search_hints: Vec<String>,
    /// Always down-ranked (e.g. ads / sponsored content).
    pub always_noise_labels: Vec<String>,
    /// Down-ranked ONLY when the user query does NOT explicitly ask for them.
    pub conditional_noise_labels: Vec<String>,
    pub cdp: Option<CdpProfileConfig>,
}

impl AppProfile {
    pub fn supports(&self, cap: &AppCapability) -> bool {
        self.capabilities.contains(cap)
    }
}

pub fn youtube_profile() -> AppProfile {
    AppProfile {
        id: "youtube".into(),
        display_name: "YouTube".into(),
        aliases: vec!["yt".into(), "youtube.com".into()],
        channel: ChannelKind::BrowserCdp,
        capabilities: vec![
            AppCapability::SearchAndSelect,
            AppCapability::UrlNavigation,
            AppCapability::ReadAndExplain,
            AppCapability::UiControl,
        ],
        window_hints: vec!["youtube".into(), "chrome".into(), "edge".into()],
        search_hints: vec!["search".into()],
        always_noise_labels: vec!["ad".into(), "sponsored".into(), "advertisement".into()],
        conditional_noise_labels: vec!["playlist".into(), "mix".into()],
        cdp: Some(CdpProfileConfig {
            home_url: "https://www.youtube.com".into(),
            tab_url_hint: "youtube.com".into(),
            search_selectors: vec![
                "input[name=\"search_query\"]".into(),
                "input#search".into(),
                "[role=\"searchbox\"]".into(),
            ],
            submit_button_selectors: vec![
                "button.ytSearchboxComponentSearchButton".into(),
                "button#search-icon-legacy".into(),
                "button[aria-label=\"Search\"]".into(),
            ],
            results_url_template: Some("https://www.youtube.com/results?search_query={query}".into()),
            result_selectors: vec![
                "ytd-video-renderer a#video-title".into(),
                "a#video-title-link".into(),
                "a#video-title".into(),
                "a[href*=\"/watch?v=\"]".into(),
            ],
            ad_container_selectors: vec![
                "ytd-ad-slot-renderer".into(),
                "ytd-promoted-sparkles-web-renderer".into(),
                "[aria-label*=\"Sponsored\"]".into(),
            ],
            verify_url_pattern: "/watch?v=".into(),
        }),
    }
}

pub fn settings_profile() -> AppProfile {
    AppProfile {
        id: "settings".into(),
        display_name: "Windows Settings".into(),
        aliases: vec!["windows settings".into(), "windows_settings".into(), "ms-settings".into()],
        channel: ChannelKind::UiaDesktop,
        capabilities: vec![AppCapability::SearchAndSelect, AppCapability::AppLifecycle],
        window_hints: vec!["settings".into(), "systemsettings".into()],
        search_hints: vec!["find a setting".into(), "search".into()],
        always_noise_labels: vec!["ad".into(), "sponsored".into(), "advertisement".into()],
        conditional_noise_labels: vec![],
        cdp: None,
    }
}

pub fn spotify_profile() -> AppProfile {
    AppProfile {
        id: "spotify".into(),
        display_name: "Spotify".into(),
        aliases: vec!["spotify desktop".into()],
        channel: ChannelKind::UiaDesktop,
        capabilities: vec![
            AppCapability::SearchAndSelect,
            AppCapability::UiControl,
            AppCapability::AppLifecycle,
        ],
        window_hints: vec!["spotify".into()],
        search_hints: vec!["search".into(), "what do you want to play".into()],
        always_noise_labels: vec!["ad".into(), "sponsored".into(), "advertisement".into()],
        conditional_noise_labels: vec!["playlist".into(), "mix".into(), "radio".into()],
        cdp: None,
    }
}

pub fn chrome_profile() -> AppProfile {
    AppProfile {
        id: "chrome".into(),
        display_name: "Google Chrome".into(),
        aliases: vec!["google chrome".into(), "browser".into()],
        channel: ChannelKind::BrowserCdp,
        capabilities: vec![
            AppCapability::TabManagement,
            AppCapability::UrlNavigation,
            AppCapability::ReadAndExplain,
        ],
        window_hints: vec!["chrome".into()],
        search_hints: vec!["address and search bar".into(), "search".into()],
        always_noise_labels: vec!["ad".into(), "sponsored".into()],
        conditional_noise_labels: vec![],
        cdp: Some(CdpProfileConfig {
            home_url: "https://www.google.com".into(),
            tab_url_hint: "".into(),
            search_selectors: vec!["textarea[name=\"q\"]".into(), "input[name=\"q\"]".into()],
            submit_button_selectors: vec!["input[name=\"btnK\"]".into()],
            results_url_template: Some("https://www.google.com/search?q={query}".into()),
            result_selectors: vec!["a h3".into()],
            ad_container_selectors: vec!["[data-text-ad]".into()],
            verify_url_pattern: "https://".into(),
        }),
    }
}

pub fn notepad_profile() -> AppProfile {
    AppProfile {
        id: "notepad".into(),
        display_name: "Notepad".into(),
        aliases: vec!["notpad".into(), "nodepad".into(), "text editor".into()],
        channel: ChannelKind::UiaDesktop,
        capabilities: vec![
            AppCapability::TextEntry,
            AppCapability::TabManagement,
            AppCapability::ReadAndExplain,
            AppCapability::AppLifecycle,
        ],
        window_hints: vec!["notepad".into()],
        search_hints: vec![],
        always_noise_labels: vec![],
        conditional_noise_labels: vec![],
        cdp: None,
    }
}

pub fn edge_profile() -> AppProfile {
    AppProfile {
        id: "edge".into(),
        display_name: "Microsoft Edge".into(),
        aliases: vec!["microsoft edge".into(), "msedge".into()],
        channel: ChannelKind::BrowserCdp,
        capabilities: vec![
            AppCapability::TabManagement,
            AppCapability::UrlNavigation,
            AppCapability::ReadAndExplain,
        ],
        window_hints: vec!["edge".into(), "msedge".into()],
        search_hints: vec!["address and search bar".into(), "search".into()],
        always_noise_labels: vec!["ad".into(), "sponsored".into()],
        conditional_noise_labels: vec![],
        cdp: Some(CdpProfileConfig {
            home_url: "https://www.bing.com".into(),
            tab_url_hint: "".into(),
            search_selectors: vec!["textarea[name=\"q\"]".into(), "input[name=\"q\"]".into()],
            submit_button_selectors: vec!["label[for=\"sb_form_go\"]".into()],
            results_url_template: Some("https://www.bing.com/search?q={query}".into()),
            result_selectors: vec!["li.b_algo h2 a".into()],
            ad_container_selectors: vec!["li.b_ad".into()],
            verify_url_pattern: "https://".into(),
        }),
    }
}

pub fn whatsapp_profile() -> AppProfile {
    AppProfile {
        id: "whatsapp".into(),
        display_name: "WhatsApp Web".into(),
        aliases: vec!["whatsapp web".into(), "wa".into(), "web.whatsapp.com".into()],
        channel: ChannelKind::BrowserCdp,
        capabilities: vec![
            AppCapability::UrlNavigation,
            AppCapability::SearchAndSelect,
            AppCapability::ReadAndExplain,
        ],
        window_hints: vec!["whatsapp".into(), "chrome".into()],
        search_hints: vec!["search".into()],
        always_noise_labels: vec!["ad".into(), "sponsored".into()],
        conditional_noise_labels: vec![],
        cdp: Some(CdpProfileConfig {
            home_url: "https://web.whatsapp.com".into(),
            tab_url_hint: "web.whatsapp.com".into(),
            search_selectors: vec![
                "[role=\"textbox\"][aria-label*=\"Search\"]".into(),
                "[data-testid=\"chat-list-search\"]".into(),
            ],
            submit_button_selectors: vec![],
            results_url_template: None,
            result_selectors: vec![
                "[aria-label=\"Chat list\"] [role=\"listitem\"]".into(),
                "[data-testid=\"cell-frame-container\"]".into(),
            ],
            ad_container_selectors: vec![],
            verify_url_pattern: "web.whatsapp.com".into(),
        }),
    }
}

pub fn google_calendar_profile() -> AppProfile {
    AppProfile {
        id: "google_calendar".into(),
        display_name: "Google Calendar".into(),
        aliases: vec!["calendar".into(), "gcal".into(), "calendar.google.com".into()],
        channel: ChannelKind::BrowserCdp,
        capabilities: vec![
            AppCapability::UrlNavigation,
            AppCapability::SearchAndSelect,
            AppCapability::ReadAndExplain,
            AppCapability::UiControl,
        ],
        window_hints: vec!["calendar".into(), "chrome".into()],
        search_hints: vec!["search".into()],
        always_noise_labels: vec![],
        conditional_noise_labels: vec![],
        cdp: Some(CdpProfileConfig {
            home_url: "https://calendar.google.com".into(),
            tab_url_hint: "calendar.google.com".into(),
            search_selectors: vec![
                "input[aria-label=\"Search\"]".into(),
                "[role=\"search\"] input".into(),
            ],
            submit_button_selectors: vec!["button[aria-label=\"Search\"]".into()],
            results_url_template: None,
            result_selectors: vec![
                "[role=\"grid\"] [role=\"button\"][data-eventid]".into(),
                "[role=\"main\"] [data-eventchip]".into(),
            ],
            ad_container_selectors: vec![],
            verify_url_pattern: "calendar.google.com".into(),
        }),
    }
}

pub fn gmail_profile() -> AppProfile {
    AppProfile {
        id: "gmail".into(),
        display_name: "Gmail".into(),
        aliases: vec!["mail".into(), "google mail".into(), "mail.google.com".into()],
        channel: ChannelKind::BrowserCdp,
        capabilities: vec![
            AppCapability::UrlNavigation,
            AppCapability::SearchAndSelect,
            AppCapability::ReadAndExplain,
        ],
        window_hints: vec!["gmail".into(), "chrome".into()],
        search_hints: vec!["search mail".into(), "search".into()],
        always_noise_labels: vec!["ad".into(), "sponsored".into()],
        conditional_noise_labels: vec![],
        cdp: Some(CdpProfileConfig {
            home_url: "https://mail.google.com".into(),
            tab_url_hint: "mail.google.com".into(),
            search_selectors: vec![
                "input[aria-label=\"Search mail\"]".into(),
                "[role=\"search\"] input[name=\"q\"]".into(),
            ],
            submit_button_selectors: vec![],
            results_url_template: None,
            result_selectors: vec![
                "[role=\"main\"] [role=\"grid\"] [role=\"row\"]".into(),
                "tr.zA".into(),
            ],
            ad_container_selectors: vec![],
            verify_url_pattern: "mail.google.com".into(),
        }),
    }
}

pub fn vscode_profile() -> AppProfile {
    AppProfile {
        id: "vscode".into(),
        display_name: "VS Code".into(),
        aliases: vec!["vs code".into(), "visual studio code".into(), "code".into()],
        channel: ChannelKind::UiaDesktop,
        capabilities: vec![
            AppCapability::SearchAndSelect,
            AppCapability::ReadAndExplain,
            AppCapability::AppLifecycle,
        ],
        window_hints: vec!["visual studio code".into(), "vscode".into()],
        search_hints: vec!["command palette".into(), "search".into()],
        always_noise_labels: vec![],
        conditional_noise_labels: vec![],
        cdp: None,
    }
}

pub fn file_explorer_profile() -> AppProfile {
    AppProfile {
        id: "file_explorer".into(),
        display_name: "File Explorer".into(),
        aliases: vec!["explorer".into(), "file manager".into(), "windows explorer".into()],
        channel: ChannelKind::UiaDesktop,
        capabilities: vec![
            AppCapability::SearchAndSelect,
            AppCapability::ReadAndExplain,
            AppCapability::AppLifecycle,
        ],
        window_hints: vec!["file explorer".into(), "explorer".into()],
        search_hints: vec!["search".into(), "address".into()],
        always_noise_labels: vec![],
        conditional_noise_labels: vec![],
        cdp: None,
    }
}

pub fn list_profiles() -> Vec<AppProfile> {
    vec![
        youtube_profile(),
        settings_profile(),
        spotify_profile(),
        chrome_profile(),
        edge_profile(),
        notepad_profile(),
        whatsapp_profile(),
        google_calendar_profile(),
        gmail_profile(),
        vscode_profile(),
        file_explorer_profile(),
    ]
}

pub fn resolve_profile(app_id_or_alias: &str) -> Option<AppProfile> {
    let needle = app_id_or_alias.trim().to_ascii_lowercase();
    if needle.is_empty() {
        return None;
    }
    list_profiles().into_iter().find(|p| {
        p.id.eq_ignore_ascii_case(&needle)
            || p.display_name.eq_ignore_ascii_case(&needle)
            || p.aliases.iter().any(|a| a.eq_ignore_ascii_case(&needle))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry_resolves_all_eleven_profiles_and_aliases() {
        let all = list_profiles();
        assert_eq!(all.len(), 11);
        for p in &all {
            assert!(!p.window_hints.is_empty(), "{} missing window_hints", p.id);
            assert!(!p.capabilities.is_empty(), "{} missing capabilities", p.id);
        }

        assert_eq!(resolve_profile("yt").unwrap().id, "youtube");
        assert_eq!(resolve_profile("windows settings").unwrap().id, "settings");
        // Cross-resolution: windows_settings map id must resolve to settings_profile().
        assert_eq!(resolve_profile("windows_settings").unwrap().id, "settings");
        assert_eq!(resolve_profile("spotify").unwrap().id, "spotify");
        assert_eq!(resolve_profile("google chrome").unwrap().id, "chrome");
        assert_eq!(resolve_profile("msedge").unwrap().id, "edge");
        assert_eq!(resolve_profile("notpad").unwrap().id, "notepad");
        assert_eq!(resolve_profile("wa").unwrap().id, "whatsapp");
        assert_eq!(resolve_profile("gcal").unwrap().id, "google_calendar");
        assert_eq!(resolve_profile("google mail").unwrap().id, "gmail");
        assert_eq!(resolve_profile("vs code").unwrap().id, "vscode");
        assert_eq!(resolve_profile("windows explorer").unwrap().id, "file_explorer");
        assert!(resolve_profile("unknown-app-xyz").is_none());

        // Capability gating: Notepad must NOT advertise SearchAndSelect; Spotify supports hybrid UiControl.
        assert!(!notepad_profile().supports(&AppCapability::SearchAndSelect));
        assert!(spotify_profile().supports(&AppCapability::UiControl));
        assert!(youtube_profile().supports(&AppCapability::SearchAndSelect));
        assert!(settings_profile().supports(&AppCapability::SearchAndSelect));
        assert!(spotify_profile().supports(&AppCapability::SearchAndSelect));
        assert!(vscode_profile().supports(&AppCapability::SearchAndSelect));
        assert!(file_explorer_profile().supports(&AppCapability::SearchAndSelect));
        assert!(chrome_profile().supports(&AppCapability::TabManagement));
        assert!(chrome_profile().supports(&AppCapability::UrlNavigation));
        assert!(edge_profile().supports(&AppCapability::TabManagement));
        assert!(edge_profile().supports(&AppCapability::UrlNavigation));
        assert!(gmail_profile().supports(&AppCapability::ReadAndExplain));
        assert!(google_calendar_profile().supports(&AppCapability::ReadAndExplain));
        assert!(whatsapp_profile().supports(&AppCapability::ReadAndExplain));
    }
}
