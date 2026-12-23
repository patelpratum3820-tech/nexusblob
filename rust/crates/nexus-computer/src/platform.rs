//! Phase 8 Cross-Platform Adapter Status & Adaptive Hardware Report.
//!
//! Honest platform status:
//! - Windows 10/11: primary supported target (`implemented: true`).
//! - macOS & Linux: cleanly separated adapter contracts (`implemented: false`
//!   until implemented and validated on real hardware).

use crate::session::CapabilityProfile;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TargetOs {
    Windows,
    MacOs,
    Linux,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlatformAdapterStatus {
    pub os: TargetOs,
    pub accessibility_api: &'static str,
    pub capture_api: &'static str,
    pub input_api: &'static str,
    pub implemented: bool,
}

/// Truthful capability matrix across supported and planned operating systems.
pub fn platform_support_matrix() -> Vec<PlatformAdapterStatus> {
    vec![
        PlatformAdapterStatus {
            os: TargetOs::Windows,
            accessibility_api: "IUIAutomation",
            capture_api: "Electron desktopCapturer",
            input_api: "Win32 SendInput (guarded)",
            implemented: true,
        },
        PlatformAdapterStatus {
            os: TargetOs::MacOs,
            accessibility_api: "AXUIElement (TCC required)",
            capture_api: "ScreenCaptureKit",
            input_api: "CGEventPost (planned)",
            implemented: false,
        },
        PlatformAdapterStatus {
            os: TargetOs::Linux,
            accessibility_api: "AT-SPI2 (D-Bus)",
            capture_api: "PipeWire / XDG Portal",
            input_api: "libei / uinput (planned)",
            implemented: false,
        },
    ]
}

/// Adaptive capability recommendation derived from detected user hardware.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HardwareCapabilityReport {
    pub total_ram_gb: Option<f64>,
    pub has_dedicated_gpu: bool,
    pub profile: CapabilityProfile,
    pub ocr_engine: &'static str,
    pub browser_engine: &'static str,
    pub local_vlm_required: bool,
}

impl HardwareCapabilityReport {
    pub fn build(total_ram_gb: Option<f64>, has_dedicated_gpu: bool) -> Self {
        let profile = CapabilityProfile::recommend(total_ram_gb, has_dedicated_gpu);
        Self {
            total_ram_gb,
            has_dedicated_gpu,
            profile,
            ocr_engine: "windows.media.ocr",
            browser_engine: "playwright-isolated-profile",
            local_vlm_required: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_truthful_platform_status_and_hardware_profiles() {
        let matrix = platform_support_matrix();
        let win = matrix.iter().find(|p| p.os == TargetOs::Windows).unwrap();
        let mac = matrix.iter().find(|p| p.os == TargetOs::MacOs).unwrap();
        let linux = matrix.iter().find(|p| p.os == TargetOs::Linux).unwrap();
        assert!(win.implemented);
        assert!(!mac.implemented);
        assert!(!linux.implemented);

        let entry = HardwareCapabilityReport::build(Some(6.0), false);
        assert_eq!(entry.profile, CapabilityProfile::Basic);
        assert!(!entry.local_vlm_required);

        let workstation = HardwareCapabilityReport::build(Some(64.0), true);
        assert_eq!(workstation.profile, CapabilityProfile::Advanced);
    }
}
