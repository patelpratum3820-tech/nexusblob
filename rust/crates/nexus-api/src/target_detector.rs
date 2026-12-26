//! Universal Smart Target Detector (`UIA -> OCR`).
//!
//! Finds clickable controls in the active Windows application by accessible
//! name first (via Windows UI Automation), falling back to offline Windows OCR
//! bounding boxes when UIA does not expose the element.
//! Always evaluates the target through `safety_gateway` before dispatching clicks.

use serde::{Deserialize, Serialize};
use std::time::Instant;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DetectionMethod {
    UiAutomation,
    OcrFallback,
    NotFound,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DetectedTarget {
    pub found: bool,
    pub method: DetectionMethod,
    pub label: String,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub elapsed_ms: u64,
    pub detail: String,
}

/// Query the active window's live Windows UI Automation tree for a visible, enabled
/// element whose Name matches `target_name` (exact or substring, case-insensitive).
/// Uses a bounded read-only PowerShell UIAutomationClient call with zero shell interpolation.
#[cfg(windows)]
pub fn find_via_ui_automation(target_name: &str) -> Option<(String, i32, i32, i32, i32)> {
    match crate::uia_native::find_via_ui_automation(target_name) {
        Ok(res) => return res,
        Err(_e) => {}
    }
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    let clean = target_name.trim();
    if clean.is_empty() || clean.len() > 80 {
        return None;
    }
    // Pass target strictly via environment variable so no user text is interpolated into script code.
    let script = r#"
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes
$needle = ($env:NEXUS_UIA_TARGET).ToLower()
$fg = [System.Windows.Automation.AutomationElement]::FocusedElement
if (-not $fg) { exit 2 }
$root = $fg
while ($true) {
  $parent = [System.Windows.Automation.TreeWalker]::RawViewWalker.GetParent($root)
  if (-not $parent -or $parent.Current.ControlType.ProgrammaticName -eq 'ControlType.Pane' -and $parent.Current.Name -like 'Desktop*') { break }
  if ($parent.Current.ControlType.ProgrammaticName -eq 'ControlType.Window') { $root = $parent; break }
  $root = $parent
}
$cond = [System.Windows.Automation.Condition]::TrueCondition
$els = $root.FindAll([System.Windows.Automation.TreeScope]::Descendants, $cond)
$best = $null
foreach ($el in $els) {
  try {
    if ($el.Current.IsOffscreen -or -not $el.Current.IsEnabled) { continue }
    $n = [string]$el.Current.Name
    if ([string]::IsNullOrWhiteSpace($n)) { continue }
    $nl = $n.ToLower()
    if ($nl -eq $needle) { $best = $el; break }
    if (-not $best -and $nl.Contains($needle)) { $best = $el }
  } catch {}
}
if (-not $best) { exit 3 }
$r = $best.Current.BoundingRectangle
if ($r.Width -le 0 -or $r.Height -le 0) { exit 4 }
$cx = [int]($r.X + $r.Width / 2)
$cy = [int]($r.Y + $r.Height / 2)
Write-Output ("$($best.Current.Name)|$cx|$cy|$([int]$r.Width)|$([int]$r.Height)")
"#;

    let out = std::process::Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", script])
        .env("NEXUS_UIA_TARGET", clean)
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let line = String::from_utf8_lossy(&out.stdout).lines().next()?.trim().to_string();
    let parts: Vec<&str> = line.split('|').collect();
    if parts.len() != 5 {
        return None;
    }
    let label = parts[0].trim().to_string();
    let x = parts[1].trim().parse::<i32>().ok()?;
    let y = parts[2].trim().parse::<i32>().ok()?;
    let w = parts[3].trim().parse::<i32>().ok()?;
    let h = parts[4].trim().parse::<i32>().ok()?;
    if w <= 0 || h <= 0 {
        return None;
    }
    Some((label, x, y, w, h))
}

#[cfg(not(windows))]
pub fn find_via_ui_automation(_target_name: &str) -> Option<(String, i32, i32, i32, i32)> {
    None
}

/// Find a clickable target using priority: **Windows UI Automation → offline Windows OCR**.
pub async fn detect_target(target_name: &str) -> DetectedTarget {
    let start = Instant::now();
    let clean = target_name.trim().to_string();
    if clean.is_empty() {
        return DetectedTarget {
            found: false,
            method: DetectionMethod::NotFound,
            label: String::new(),
            x: 0,
            y: 0,
            width: 0,
            height: 0,
            elapsed_ms: 0,
            detail: "Target name cannot be empty.".to_string(),
        };
    }

    // 1. Windows UI Automation (blocking thread so async runtime stays responsive)
    let uia_query = clean.clone();
    if let Ok(Some((label, x, y, w, h))) =
        tokio::task::spawn_blocking(move || find_via_ui_automation(&uia_query)).await
    {
        return DetectedTarget {
            found: true,
            method: DetectionMethod::UiAutomation,
            label,
            x,
            y,
            width: w,
            height: h,
            elapsed_ms: start.elapsed().as_millis() as u64,
            detail: "Matched live Windows UI Automation control.".to_string(),
        };
    }

    // 2. Offline Windows OCR fallback
    let ocr_query = clean.to_ascii_lowercase();
    if let Ok(ocr) = tokio::task::spawn_blocking(crate::ocr_win::observe_primary_screen).await {
        if ocr.ok {
            if let Some(b) = find_best_ocr_box(&ocr.boxes, &ocr_query) {
                let cx = b.x + b.width / 2;
                let cy = b.y + b.height / 2;
                return DetectedTarget {
                    found: true,
                    method: DetectionMethod::OcrFallback,
                    label: b.text,
                    x: cx,
                    y: cy,
                    width: b.width,
                    height: b.height,
                    elapsed_ms: start.elapsed().as_millis() as u64,
                    detail: "Matched visible screen text via offline Windows OCR.".to_string(),
                };
            }
        }
    }

    DetectedTarget {
        found: false,
        method: DetectionMethod::NotFound,
        label: clean,
        x: 0,
        y: 0,
        width: 0,
        height: 0,
        elapsed_ms: start.elapsed().as_millis() as u64,
        detail: "Target not found via UI Automation or OCR.".to_string(),
    }
}

fn find_best_ocr_box(
    boxes: &[crate::ocr_win::OcrWordBox],
    needle_low: &str,
) -> Option<crate::ocr_win::OcrWordBox> {
    if needle_low.is_empty() {
        return None;
    }
    if let Some(exact) = boxes
        .iter()
        .find(|b| b.text.trim().to_ascii_lowercase() == needle_low)
    {
        return Some(exact.clone());
    }
    boxes
        .iter()
        .find(|b| b.text.trim().to_ascii_lowercase().contains(needle_low))
        .cloned()
}

/// Read-only Windows UI Automation check: returns the first visible control name
/// matching `query` or `alt` anywhere inside the active window (not capped to top 45).
#[cfg(windows)]
pub fn verify_uia_control_present(query: &str, alt: &str) -> Option<(String, String)> {
    match crate::uia_native::verify_uia_control_present(query, alt) {
        Ok(res) => return res,
        Err(_e) => {}
    }
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    let ps = r#"
Add-Type -AssemblyName UIAutomationClient
Add-Type -AssemblyName UIAutomationTypes
$root = [System.Windows.Automation.AutomationElement]::FocusedElement
if ($null -eq $root) { exit 0 }
$walker = [System.Windows.Automation.TreeWalker]::ControlViewWalker
$win = $root
for ($i = 0; $i -lt 12; $i++) {
    $parent = $walker.GetParent($win)
    if ($null -eq $parent -or $parent -eq [System.Windows.Automation.AutomationElement]::RootElement) { break }
    $win = $parent
}
$q = ($env:NEXUS_UIA_Q).Trim().ToLowerInvariant()
$alt = ($env:NEXUS_UIA_ALT).Trim().ToLowerInvariant()
$all = $win.FindAll([System.Windows.Automation.TreeScope]::Descendants, [System.Windows.Automation.Condition]::TrueCondition)
foreach ($el in $all) {
    try {
        if (-not $el.Current.IsEnabled -or $el.Current.IsOffscreen) { continue }
        $name = [string]$el.Current.Name
        if ([string]::IsNullOrWhiteSpace($name)) { continue }
        $ct = $el.Current.ControlType.ProgrammaticName -replace '^ControlType\.', ''
        if ($ct -eq 'Edit') { continue }
        $low = $name.ToLowerInvariant()
        if (($q -and $low.Contains($q)) -or ($alt -and $low.Contains($alt))) {
            [pscustomobject]@{ title = [string]$win.Current.Name; matched = $name.Trim() } | ConvertTo-Json -Compress
            exit 0
        }
    } catch {}
}
"#;
    let output = std::process::Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", ps])
        .env("NEXUS_UIA_Q", query)
        .env("NEXUS_UIA_ALT", alt)
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let trimmed = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if trimmed.is_empty() {
        return None;
    }
    let parsed: serde_json::Value = serde_json::from_str(&trimmed).ok()?;
    let title = parsed.get("title").and_then(|v| v.as_str())?.to_string();
    let matched = parsed.get("matched").and_then(|v| v.as_str())?.to_string();
    Some((title, matched))
}

#[cfg(not(windows))]
pub fn verify_uia_control_present(_query: &str, _alt: &str) -> Option<(String, String)> {
    None
}

/// Read-only Windows UI Automation tree snapshot returning up to `max_items` visible,
/// enabled interactive controls (never sends input, uses zero shell interpolation).
#[cfg(windows)]
pub fn snapshot_uia_controls_sync(max_items: usize) -> Option<(String, Vec<crate::universal_skill::UiElement>)> {
    match crate::uia_native::snapshot_uia_controls_sync(max_items) {
        Ok(res) => return res,
        Err(_e) => {}
    }
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    let cap = max_items.clamp(1, crate::universal_skill::MAX_SNAPSHOT_ITEMS);
    let ps = r#"
Add-Type -AssemblyName UIAutomationClient
Add-Type -AssemblyName UIAutomationTypes
$root = [System.Windows.Automation.AutomationElement]::FocusedElement
if ($null -eq $root) { exit 0 }
$walker = [System.Windows.Automation.TreeWalker]::ControlViewWalker
$win = $root
for ($i = 0; $i -lt 12; $i++) {
    $parent = $walker.GetParent($win)
    if ($null -eq $parent -or $parent -eq [System.Windows.Automation.AutomationElement]::RootElement) { break }
    $win = $parent
}
$cap = [int]$env:NEXUS_UIA_CAP
$cond = [System.Windows.Automation.Condition]::TrueCondition
$all = $win.FindAll([System.Windows.Automation.TreeScope]::Descendants, $cond)
$out = @()
foreach ($el in $all) {
    if ($out.Count -ge $cap) { break }
    try {
        if (-not $el.Current.IsEnabled -or $el.Current.IsOffscreen) { continue }
        $name = [string]$el.Current.Name
        if ([string]::IsNullOrWhiteSpace($name)) { continue }
        $ct = $el.Current.ControlType.ProgrammaticName -replace '^ControlType\.', ''
        if ($ct -notin @('Edit','Button','ListItem','Hyperlink','MenuItem','TabItem','ComboBox','Text')) { continue }
        $r = $el.Current.BoundingRectangle
        if ($r.Width -le 0 -or $r.Height -le 0) { continue }
        $out += [pscustomobject]@{
            id = "uia_$($out.Count)"
            role = $ct
            name = $name.Trim()
            x = [int][Math]::Round($r.X + $r.Width / 2)
            y = [int][Math]::Round($r.Y + $r.Height / 2)
            width = [int][Math]::Round($r.Width)
            height = [int][Math]::Round($r.Height)
        }
    } catch {}
}
[pscustomobject]@{ title = [string]$win.Current.Name; elements = $out } | ConvertTo-Json -Compress -Depth 4
"#;

    let output = std::process::Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", ps])
        .env("NEXUS_UIA_CAP", cap.to_string())
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let trimmed = stdout.trim();
    if trimmed.is_empty() {
        return None;
    }
    let parsed: serde_json::Value = serde_json::from_str(trimmed).ok()?;
    let title = parsed.get("title").and_then(|v| v.as_str()).unwrap_or("").to_string();
    let arr = parsed.get("elements").and_then(|v| v.as_array())?;
    let mut elements = Vec::with_capacity(arr.len());
    for item in arr {
        elements.push(crate::universal_skill::UiElement {
            id: item.get("id").and_then(|v| v.as_str()).unwrap_or("").into(),
            role: item.get("role").and_then(|v| v.as_str()).unwrap_or("").into(),
            name: item.get("name").and_then(|v| v.as_str()).unwrap_or("").into(),
            x: item.get("x").and_then(|v| v.as_i64()).unwrap_or(0) as i32,
            y: item.get("y").and_then(|v| v.as_i64()).unwrap_or(0) as i32,
            width: item.get("width").and_then(|v| v.as_i64()).unwrap_or(0) as i32,
            height: item.get("height").and_then(|v| v.as_i64()).unwrap_or(0) as i32,
            enabled: true,
            source: crate::universal_skill::ObservationSource::UiAutomation,
        });
    }
    Some((title, elements))
}

#[cfg(not(windows))]
pub fn snapshot_uia_controls_sync(_max_items: usize) -> Option<(String, Vec<crate::universal_skill::UiElement>)> {
    None
}

/// Locate the focused or first visible, enabled `Edit` or `Document` control in the
/// active foreground window (supports Windows 11 Notepad's `Document` / `RichEditD2DPT`).
/// Passing `target_hwnd` anchors UIA directly on the verified foreground window with zero
/// `Add-Type` compilation overhead.
#[cfg(windows)]
pub fn find_uia_edit_control_sync() -> Option<crate::universal_skill::UiElement> {
    match crate::uia_native::find_uia_edit_control_sync() {
        Ok(res) => return res,
        Err(_e) => {}
    }
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    let fg_hwnd = nexus_computer::capture_foreground_window()
        .ok()
        .map(|w| w.hwnd)
        .unwrap_or(0);

    let ps = r#"
Add-Type -AssemblyName UIAutomationClient
Add-Type -AssemblyName UIAutomationTypes
$win = $null
if ($env:NEXUS_UIA_HWND -and $env:NEXUS_UIA_HWND -ne '0') {
    try { $win = [System.Windows.Automation.AutomationElement]::FromHandle([IntPtr][Int64]$env:NEXUS_UIA_HWND) } catch {}
}
if ($null -eq $win) {
    $focused = [System.Windows.Automation.AutomationElement]::FocusedElement
    if ($null -eq $focused) { exit 0 }
    $walker = [System.Windows.Automation.TreeWalker]::ControlViewWalker
    $win = $focused
    for ($i = 0; $i -lt 12; $i++) {
        $parent = $walker.GetParent($win)
        if ($null -eq $parent -or $parent -eq [System.Windows.Automation.AutomationElement]::RootElement) { break }
        $win = $parent
    }
}
function Emit-El($el) {
    $r = $el.Current.BoundingRectangle
    if ($r.Width -le 0 -or $r.Height -le 0) { return $false }
    $ct = $el.Current.ControlType.ProgrammaticName -replace '^ControlType\.', ''
    $obj = [pscustomobject]@{
        role = $ct
        name = ([string]$el.Current.Name).Trim()
        x = [int][Math]::Round($r.X + $r.Width / 2)
        y = [int][Math]::Round($r.Y + $r.Height / 2)
        width = [int][Math]::Round($r.Width)
        height = [int][Math]::Round($r.Height)
    }
    [Console]::Out.WriteLine(($obj | ConvertTo-Json -Compress))
    return $true
}
$condDoc = New-Object System.Windows.Automation.PropertyCondition([System.Windows.Automation.AutomationElement]::ControlTypeProperty, [System.Windows.Automation.ControlType]::Document)
$condEdit = New-Object System.Windows.Automation.PropertyCondition([System.Windows.Automation.AutomationElement]::ControlTypeProperty, [System.Windows.Automation.ControlType]::Edit)
$orCond = New-Object System.Windows.Automation.OrCondition($condDoc, $condEdit)
$all = $win.FindAll([System.Windows.Automation.TreeScope]::Descendants, $orCond)
foreach ($el in $all) {
    try {
        if (-not $el.Current.IsEnabled -or $el.Current.IsOffscreen) { continue }
        if (Emit-El $el) { exit 0 }
    } catch {}
}
"#;
    let output = std::process::Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", ps])
        .env("NEXUS_UIA_HWND", fg_hwnd.to_string())
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let trimmed = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if trimmed.is_empty() {
        return None;
    }
    let v: serde_json::Value = serde_json::from_str(&trimmed).ok()?;
    Some(crate::universal_skill::UiElement {
        id: "uia_edit_0".into(),
        role: v.get("role").and_then(|x| x.as_str()).unwrap_or("Edit").into(),
        name: v.get("name").and_then(|x| x.as_str()).unwrap_or("").into(),
        x: v.get("x").and_then(|x| x.as_i64()).unwrap_or(0) as i32,
        y: v.get("y").and_then(|x| x.as_i64()).unwrap_or(0) as i32,
        width: v.get("width").and_then(|x| x.as_i64()).unwrap_or(0) as i32,
        height: v.get("height").and_then(|x| x.as_i64()).unwrap_or(0) as i32,
        enabled: true,
        source: crate::universal_skill::ObservationSource::UiAutomation,
    })
}

#[cfg(not(windows))]
pub fn find_uia_edit_control_sync() -> Option<crate::universal_skill::UiElement> {
    None
}

/// Read back the current text inside the active foreground window's `Document` / `Edit` control
/// via UIA `TextPattern` (Windows 11 Notepad) or `ValuePattern` (classic edit controls).
#[cfg(windows)]
pub fn read_uia_edit_value_sync() -> Option<String> {
    match crate::uia_native::read_uia_edit_value_sync() {
        Ok(res) => return res,
        Err(_e) => {}
    }
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    let fg_hwnd = nexus_computer::capture_foreground_window()
        .ok()
        .map(|w| w.hwnd)
        .unwrap_or(0);

    let ps = r#"
Add-Type -AssemblyName UIAutomationClient
Add-Type -AssemblyName UIAutomationTypes
function Try-Read($el) {
    $vpat = $null
    if ($el.TryGetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern, [ref]$vpat)) {
        $val = $vpat.Current.Value
        if ($null -ne $val) { return [string]$val }
    }
    $pat = $null
    if ($el.TryGetCurrentPattern([System.Windows.Automation.TextPattern]::Pattern, [ref]$pat)) {
        $txt = $pat.DocumentRange.GetText(-1)
        if ($null -ne $txt) { return [string]$txt }
    }
    return $null
}
$win = $null
if ($env:NEXUS_UIA_HWND -and $env:NEXUS_UIA_HWND -ne '0') {
    try { $win = [System.Windows.Automation.AutomationElement]::FromHandle([IntPtr][Int64]$env:NEXUS_UIA_HWND) } catch {}
}
if ($null -eq $win) {
    $focused = [System.Windows.Automation.AutomationElement]::FocusedElement
    if ($null -eq $focused) { exit 0 }
    $walker = [System.Windows.Automation.TreeWalker]::ControlViewWalker
    $win = $focused
    for ($i = 0; $i -lt 12; $i++) {
        $parent = $walker.GetParent($win)
        if ($null -eq $parent -or $parent -eq [System.Windows.Automation.AutomationElement]::RootElement) { break }
        $win = $parent
    }
}
$condDoc = New-Object System.Windows.Automation.PropertyCondition([System.Windows.Automation.AutomationElement]::ControlTypeProperty, [System.Windows.Automation.ControlType]::Document)
$condEdit = New-Object System.Windows.Automation.PropertyCondition([System.Windows.Automation.AutomationElement]::ControlTypeProperty, [System.Windows.Automation.ControlType]::Edit)
$orCond = New-Object System.Windows.Automation.OrCondition($condDoc, $condEdit)
$all = $win.FindAll([System.Windows.Automation.TreeScope]::Descendants, $orCond)
foreach ($el in $all) {
    try {
        if (-not $el.Current.IsEnabled -or $el.Current.IsOffscreen) { continue }
        $r = Try-Read $el
        if ($null -ne $r) { [Console]::Out.Write($r); exit 0 }
    } catch {}
}
"#;
    let output = std::process::Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", ps])
        .env("NEXUS_UIA_HWND", fg_hwnd.to_string())
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&output.stdout).to_string())
}

#[cfg(not(windows))]
pub fn read_uia_edit_value_sync() -> Option<String> {
    None
}

/// Return a compact, untrusted-tagged snapshot of visible interactive elements
/// (Windows UI Automation first, offline Windows OCR fallback).
pub async fn snapshot_ui_elements(max_items: usize) -> crate::universal_skill::ElementSnapshot {
    let cap = max_items.clamp(1, crate::universal_skill::MAX_SNAPSHOT_ITEMS);
    if let Ok(Some((win_title, uia_elements))) =
        tokio::task::spawn_blocking(move || snapshot_uia_controls_sync(cap)).await
    {
        if !uia_elements.is_empty() {
            return crate::universal_skill::ElementSnapshot::from_elements(
                crate::universal_skill::ObservationSource::UiAutomation,
                win_title,
                uia_elements,
                cap,
            );
        }
    }

    let mut elements = Vec::new();
    let window_title = {
        #[cfg(windows)]
        {
            nexus_computer::capture_foreground_window()
                .map(|w| w.title)
                .unwrap_or_default()
        }
        #[cfg(not(windows))]
        {
            String::new()
        }
    };

    if let Ok(ocr) = tokio::task::spawn_blocking(crate::ocr_win::observe_primary_screen).await {
        if ocr.ok {
            for (i, b) in ocr.boxes.into_iter().take(cap).enumerate() {
                elements.push(crate::universal_skill::UiElement {
                    id: format!("ocr_{i}"),
                    role: "text".to_string(),
                    name: b.text,
                    x: b.x + b.width / 2,
                    y: b.y + b.height / 2,
                    width: b.width,
                    height: b.height,
                    enabled: true,
                    source: crate::universal_skill::ObservationSource::OcrFallback,
                });
            }
        }
    }

    crate::universal_skill::ElementSnapshot::from_elements(
        crate::universal_skill::ObservationSource::OcrFallback,
        window_title,
        elements,
        cap,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ocr_box_matching_prefers_exact_then_substring() {
        let boxes = vec![
            crate::ocr_win::OcrWordBox {
                text: "Save As".into(),
                x: 10,
                y: 20,
                width: 60,
                height: 20,
            },
            crate::ocr_win::OcrWordBox {
                text: "Save".into(),
                x: 100,
                y: 20,
                width: 40,
                height: 20,
            },
        ];
        let hit = find_best_ocr_box(&boxes, "save").unwrap();
        assert_eq!(hit.text, "Save");
        assert_eq!(hit.x, 100);
        let sub = find_best_ocr_box(&boxes, "as").unwrap();
        assert_eq!(sub.text, "Save As");
    }
}
