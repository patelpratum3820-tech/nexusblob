//! Compact UIA/CDP element snapshot (capped at 40 interactive items),
//! semantic Song-vs-Playlist-vs-Ad selector, one-shot post-action self-check,
//! and common blocking popup detector.

use serde::{Deserialize, Serialize};

pub const MAX_SNAPSHOT_ELEMENTS: usize = 40;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ElementItem {
    pub id: String,
    pub role: String,
    pub name: String,
    /// Bounding box `[x, y, width, height]`.
    pub bounds: [i32; 4],
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BlockingPopup {
    pub kind: String,
    pub matched_text: String,
    pub recovery_prompt: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ElementSnapshot {
    pub channel: String,
    pub window_title: String,
    pub elements: Vec<ElementItem>,
    pub truncated: bool,
    pub popup: Option<BlockingPopup>,
}

impl ElementSnapshot {
    pub fn from_items(channel: &str, window_title: &str, mut raw: Vec<ElementItem>) -> Self {
        let popup = detect_blocking_popup(
            window_title,
            &raw.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(),
        );
        let truncated = raw.len() > MAX_SNAPSHOT_ELEMENTS;
        if truncated {
            raw.truncate(MAX_SNAPSHOT_ELEMENTS);
        }
        Self {
            channel: channel.to_string(),
            window_title: window_title.trim().to_string(),
            elements: raw,
            truncated,
            popup,
        }
    }

    /// Capture a compact live UIA snapshot from the currently focused window (Windows).
    /// Always capped at `MAX_SNAPSHOT_ELEMENTS` items.
    pub fn capture_live_foreground() -> Self {
        let fg = nexus_computer::capture_foreground_window().ok();
        let title = fg
            .as_ref()
            .map(|w| w.title.clone())
            .unwrap_or_default();
        let mut items = Vec::new();
        #[cfg(windows)]
        {
            if let Some(ref w) = fg {
                if !w.blocked {
                    if let Ok(Some(el)) = crate::uia_native::find_uia_edit_control_sync() {
                        items.push(ElementItem {
                            id: el.id,
                            role: el.role,
                            name: el.name,
                            bounds: [el.x, el.y, el.width, el.height],
                        });
                    }
                    // Include window-level semantic info as element 0 when tree enumeration
                    // returns empty so callers always have a bounded, safe snapshot.
                    items.push(ElementItem {
                        id: "win-0".to_string(),
                        role: "Window".to_string(),
                        name: w.title.clone(),
                        bounds: [0, 0, 0, 0],
                    });
                }
            }
        }
        Self::from_items("uia_desktop", &title, items)
    }
}

/// Detect common blocking popups (notification prompts, cookie banners, save dialogs,
/// permission prompts) so chains pause cleanly with a clear recovery prompt instead of stalling.
pub fn detect_blocking_popup(window_title: &str, labels: &[&str]) -> Option<BlockingPopup> {
    let patterns: &[(&str, &str, &str)] = &[
        (
            "notifications_prompt",
            "enable notifications",
            "Popup detected: 'Enable notifications?'. Dismiss or allow it, then retry.",
        ),
        (
            "notifications_prompt",
            "show notifications",
            "Popup detected: notification permission prompt. Dismiss or allow it, then retry.",
        ),
        (
            "save_changes_dialog",
            "save changes",
            "Popup detected: 'Save changes?' dialog. Choose Save or Don't Save manually, then retry.",
        ),
        (
            "cookie_banner",
            "accept cookies",
            "Popup detected: cookie banner. Dismiss or accept it, then retry.",
        ),
        (
            "cookie_banner",
            "accept all cookies",
            "Popup detected: cookie banner. Dismiss or accept it, then retry.",
        ),
        (
            "permission_prompt",
            "allow?",
            "Popup detected: permission prompt ('Allow?'). Confirm or dismiss it, then retry.",
        ),
        (
            "restore_pages_prompt",
            "restore pages",
            "Popup detected: 'Restore pages?' prompt. Close or restore it, then retry.",
        ),
    ];

    let mut haystack: Vec<String> = vec![window_title.trim().to_ascii_lowercase()];
    for l in labels {
        let s = l.trim().to_ascii_lowercase();
        if !s.is_empty() {
            haystack.push(s);
        }
    }

    for text in &haystack {
        for (kind, needle, prompt) in patterns {
            if text.contains(needle) {
                return Some(BlockingPopup {
                    kind: (*kind).to_string(),
                    matched_text: text.clone(),
                    recovery_prompt: (*prompt).to_string(),
                });
            }
        }
    }
    None
}

/// Select the best matching interactive element for a search query while distinguishing
/// exact Songs/Videos from Ads/Sponsored items and Playlists/Mixes/Radios.
pub fn select_best_element<'a>(
    snapshot: &'a ElementSnapshot,
    query: &str,
    prefer_song: bool,
) -> Option<&'a ElementItem> {
    let q = query.trim().to_ascii_lowercase();
    if q.is_empty() {
        return None;
    }
    let wants_playlist = q.contains("playlist") || q.contains("mix") || q.contains("radio");

    snapshot
        .elements
        .iter()
        .filter_map(|item| {
            let name_l = item.name.trim().to_ascii_lowercase();
            let role_l = item.role.trim().to_ascii_lowercase();
            if name_l.is_empty() {
                return None;
            }
            // Never click ads or sponsored entries.
            if name_l.contains("sponsored") || name_l.starts_with("ad ") || name_l.contains(" ad ·") {
                return None;
            }
            // Must contain the query text (or exact words) to avoid wrong-track clicks.
            let q_core = q
                .replace(" song", "")
                .replace(" track", "")
                .trim()
                .to_string();
            if q_core.is_empty() || !name_l.contains(&q_core) {
                return None;
            }

            let mut score: i32 = 100;
            if name_l == q_core {
                score += 60;
            } else if name_l.starts_with(&q_core) {
                score += 25;
            }
            if matches!(role_l.as_str(), "button" | "link" | "listitem" | "row" | "song") {
                score += 15;
            }
            if prefer_song && !wants_playlist {
                if name_l.contains("song") || role_l == "song" {
                    score += 40;
                }
                if name_l.contains("playlist") || name_l.contains("mix") || name_l.contains("radio") {
                    score -= 120;
                }
            }
            if score > 0 {
                Some((score, item))
            } else {
                None
            }
        })
        .max_by_key(|(score, _)| *score)
        .map(|(_, item)| item)
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PostActionCheck {
    pub changed: bool,
    pub reason: String,
}

/// One-shot lightweight post-action self-check: verifies whether window title, URL, or
/// target text actually changed after a UI step.
pub fn check_post_action_change(
    before_title: &str,
    after_title: &str,
    before_url: &str,
    after_url: &str,
    before_text: &str,
    after_text: &str,
) -> PostActionCheck {
    if before_url.trim() != after_url.trim() {
        return PostActionCheck {
            changed: true,
            reason: "url_changed".to_string(),
        };
    }
    if before_title.trim() != after_title.trim() {
        return PostActionCheck {
            changed: true,
            reason: "title_changed".to_string(),
        };
    }
    if before_text.trim() != after_text.trim() {
        return PostActionCheck {
            changed: true,
            reason: "text_changed".to_string(),
        };
    }
    PostActionCheck {
        changed: false,
        reason: "no_observable_change".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshot_caps_at_40_items_and_detects_popup() {
        let mut raw = Vec::new();
        for i in 0..55 {
            raw.push(ElementItem {
                id: format!("el-{i}"),
                role: "Button".into(),
                name: if i == 3 {
                    "Enable notifications for Gmail".into()
                } else {
                    format!("Item {i}")
                },
                bounds: [0, i as i32 * 10, 100, 20],
            });
        }
        let snap = ElementSnapshot::from_items("cdp_web", "Inbox - Gmail", raw);
        assert_eq!(snap.elements.len(), MAX_SNAPSHOT_ELEMENTS);
        assert!(snap.truncated);
        let popup = snap.popup.expect("must detect notifications popup");
        assert_eq!(popup.kind, "notifications_prompt");
    }

    #[test]
    fn select_best_element_prefers_song_over_playlist_and_skips_ads() {
        let snap = ElementSnapshot::from_items(
            "uia_desktop",
            "Spotify – Search",
            vec![
                ElementItem {
                    id: "ad-1".into(),
                    role: "ListItem".into(),
                    name: "Sponsored Starboy Remix Ad".into(),
                    bounds: [0, 0, 200, 40],
                },
                ElementItem {
                    id: "pl-1".into(),
                    role: "ListItem".into(),
                    name: "Starboy Hits Playlist".into(),
                    bounds: [0, 50, 200, 40],
                },
                ElementItem {
                    id: "song-1".into(),
                    role: "ListItem".into(),
                    name: "Starboy - Song by The Weeknd".into(),
                    bounds: [0, 100, 200, 40],
                },
            ],
        );
        let picked = select_best_element(&snap, "Starboy song", true).expect("must pick song");
        assert_eq!(picked.id, "song-1");
        assert!(select_best_element(&snap, "Totally Different Track", true).is_none());
    }

    #[test]
    fn post_action_self_check_detects_state_change() {
        assert!(
            check_post_action_change("Home", "Search", "", "", "", "").changed
        );
        assert!(
            check_post_action_change("Tab", "Tab", "https://a", "https://b", "", "").changed
        );
        assert!(
            !check_post_action_change("Same", "Same", "https://a", "https://a", "x", "x").changed
        );
    }
}
