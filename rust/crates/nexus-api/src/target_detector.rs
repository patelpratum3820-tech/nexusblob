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
