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
        capabilities: vec![AppCapability::SearchAndSelect],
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
        capabilities: vec![AppCapability::SearchAndSelect],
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

pub fn list_profiles() -> Vec<AppProfile> {
    vec![
        youtube_profile(),
        settings_profile(),
        spotify_profile(),
        chrome_profile(),
        edge_profile(),
        notepad_profile(),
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
    fn registry_resolves_all_six_profiles_and_aliases() {
        let all = list_profiles();
        assert_eq!(all.len(), 6);
        for p in &all {
            assert!(!p.window_hints.is_empty(), "{} missing window_hints", p.id);
            assert!(!p.capabilities.is_empty(), "{} missing capabilities", p.id);
        }

        assert_eq!(resolve_profile("yt").unwrap().id, "youtube");
        assert_eq!(resolve_profile("windows settings").unwrap().id, "settings");
        assert_eq!(resolve_profile("spotify").unwrap().id, "spotify");
        assert_eq!(resolve_profile("google chrome").unwrap().id, "chrome");
        assert_eq!(resolve_profile("msedge").unwrap().id, "edge");
        assert_eq!(resolve_profile("notpad").unwrap().id, "notepad");
        assert!(resolve_profile("unknown-app-xyz").is_none());

        // Capability gating: Notepad must NOT advertise SearchAndSelect.
        assert!(!notepad_profile().supports(&AppCapability::SearchAndSelect));
        assert!(youtube_profile().supports(&AppCapability::SearchAndSelect));
        assert!(settings_profile().supports(&AppCapability::SearchAndSelect));
        assert!(spotify_profile().supports(&AppCapability::SearchAndSelect));
        assert!(chrome_profile().supports(&AppCapability::TabManagement));
        assert!(chrome_profile().supports(&AppCapability::UrlNavigation));
        assert!(edge_profile().supports(&AppCapability::TabManagement));
        assert!(edge_profile().supports(&AppCapability::UrlNavigation));
    }
}
