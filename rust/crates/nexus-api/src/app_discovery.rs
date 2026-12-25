//! Read-only Windows Start Menu application discovery index.
//!
//! Scans Start Menu `.lnk` shortcuts once and caches `(display_name, lnk_path)` in memory
//! so NexusBlob can find and launch installed Windows apps without relying solely on a
//! hardcoded allowlist or pressing the `Win` key every time.
//! Safety: strictly skips shells, scripting hosts, uninstallers, and admin tools.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiscoveredApp {
    pub name: String,
    pub path: String,
}

static APP_CACHE: Mutex<Option<Vec<DiscoveredApp>>> = Mutex::new(None);

const BLOCKED_KEYWORDS: &[&str] = &[
    "uninstall",
    "cmd",
    "command prompt",
    "powershell",
    "pwsh",
    "terminal",
    "registry editor",
    "regedit",
    "task manager",
    "disk cleanup",
    "diskpart",
    "defrag",
    "administrative",
    "event viewer",
    "services",
    "system configuration",
    "windows defender",
    "security",
    "bash",
    "wsl",
    "git bash",
    "developer command prompt",
];

fn is_safe_app_name(name: &str) -> bool {
    let low = name.trim().to_ascii_lowercase();
    if low.is_empty() {
        return false;
    }
    !BLOCKED_KEYWORDS.iter().any(|b| low.contains(b))
}

#[cfg(windows)]
fn collect_lnk_files(dir: &Path, max_depth: usize, out: &mut Vec<DiscoveredApp>) {
    if max_depth == 0 || !dir.is_dir() {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_dir() {
            collect_lnk_files(&p, max_depth - 1, out);
        } else if p
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.eq_ignore_ascii_case("lnk"))
            .unwrap_or(false)
        {
            if let Some(stem) = p.file_stem().and_then(|s| s.to_str()) {
                let clean = stem.trim();
                if is_safe_app_name(clean) {
                    out.push(DiscoveredApp {
                        name: clean.to_string(),
                        path: p.to_string_lossy().to_string(),
                    });
                }
            }
        }
    }
}

pub fn scan_start_menu_apps() -> Vec<DiscoveredApp> {
    let mut found = Vec::new();
    #[cfg(windows)]
    {
        let mut roots: Vec<PathBuf> = Vec::new();
        if let Ok(program_data) = std::env::var("ProgramData") {
            roots.push(
                PathBuf::from(program_data)
                    .join("Microsoft")
                    .join("Windows")
                    .join("Start Menu")
                    .join("Programs"),
            );
        }
        if let Ok(app_data) = std::env::var("APPDATA") {
            roots.push(
                PathBuf::from(app_data)
                    .join("Microsoft")
                    .join("Windows")
                    .join("Start Menu")
                    .join("Programs"),
            );
        }
        for root in roots {
            collect_lnk_files(&root, 4, &mut found);
        }
        found.sort_by(|a, b| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()));
        found.dedup_by(|a, b| a.name.eq_ignore_ascii_case(&b.name));
    }
    found
}

/// Return cached Start Menu apps (scanning on first call).
pub fn list_cached_apps(force_refresh: bool) -> Vec<DiscoveredApp> {
    if let Ok(mut guard) = APP_CACHE.lock() {
        if force_refresh || guard.is_none() {
            let scanned = scan_start_menu_apps();
            *guard = Some(scanned.clone());
            return scanned;
        }
        if let Some(ref cached) = *guard {
            return cached.clone();
        }
    }
    scan_start_menu_apps()
}

/// Find the best matching installed Start Menu app (exact match first, then prefix/substring).
pub fn find_matching_app(query: &str, apps: &[DiscoveredApp]) -> Option<DiscoveredApp> {
    let q = query.trim().to_ascii_lowercase();
    if q.is_empty() || !is_safe_app_name(&q) {
        return None;
    }
    // 1. Exact match
    if let Some(app) = apps.iter().find(|a| a.name.to_ascii_lowercase() == q) {
        return Some(app.clone());
    }
    // 2. Prefix match (prefer shortest name)
    let mut prefixes: Vec<&DiscoveredApp> = apps
        .iter()
        .filter(|a| a.name.to_ascii_lowercase().starts_with(&q))
        .collect();
    prefixes.sort_by_key(|a| a.name.len());
    if let Some(app) = prefixes.first() {
        return Some((*app).clone());
    }
    // 3. Substring match (prefer shortest name)
    let mut subs: Vec<&DiscoveredApp> = apps
        .iter()
        .filter(|a| a.name.to_ascii_lowercase().contains(&q))
        .collect();
    subs.sort_by_key(|a| a.name.len());
    subs.first().map(|a| (*a).clone())
}

/// Launch a discovered `.lnk` shortcut via Windows `explorer.exe` (no shell interpolation).
pub fn launch_discovered_app(app: &DiscoveredApp) -> Result<(), String> {
    if !is_safe_app_name(&app.name) {
        return Err(format!("Blocked unsafe app launch: {}", app.name));
    }
    let path = Path::new(&app.path);
    if !path.is_file() {
        return Err(format!("App shortcut no longer exists: {}", app.path));
    }
    #[cfg(windows)]
    {
        std::process::Command::new("explorer.exe")
            .arg(&app.path)
            .spawn()
            .map_err(|e| format!("Failed to launch {}: {e}", app.name))?;
        Ok(())
    }
    #[cfg(not(windows))]
    {
        Err("App launching is supported on Windows only.".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_exact_prefix_and_blocks_unsafe_names() {
        let apps = vec![
            DiscoveredApp {
                name: "Discord".into(),
                path: "C:\\Discord.lnk".into(),
            },
            DiscoveredApp {
                name: "Visual Studio Code".into(),
                path: "C:\\Code.lnk".into(),
            },
            DiscoveredApp {
                name: "Windows PowerShell".into(),
                path: "C:\\pwsh.lnk".into(),
            },
        ];
        assert_eq!(find_matching_app("discord", &apps).unwrap().name, "Discord");
        assert_eq!(
            find_matching_app("visual studio", &apps).unwrap().name,
            "Visual Studio Code"
        );
        assert!(find_matching_app("powershell", &apps).is_none());
        assert!(!is_safe_app_name("Uninstall Discord"));
        assert!(!is_safe_app_name("Command Prompt"));
    }
}
