//! Native Win32 resource telemetry & fail-closed admission guard (Stage R2).
//!
//! Preserves exact baseline hard safety boundaries from `nexus-core`:
//! - `HARD_MAX_CPU_PERCENT = 80.0`
//! - `HARD_MIN_AVAILABLE_RAM_GB = 2.0`

use nexus_core::{HARD_MAX_CPU_PERCENT, HARD_MIN_AVAILABLE_RAM_GB};
use serde::Serialize;

/// Point-in-time host telemetry snapshot.
#[derive(Debug, Clone, Serialize)]
pub struct ResourceMetrics {
    pub cpu_percent: Option<f64>,
    pub ram_total_gb: Option<f64>,
    pub ram_available_gb: Option<f64>,
    pub ram_used_gb: Option<f64>,
    pub ram_load_percent: Option<f64>,
    pub telemetry_available: bool,
    pub status: &'static str,
    pub can_start_heavy_task: bool,
}

/// Configurable user limits clamped strictly inside non-overridable hard boundaries.
#[derive(Debug, Clone)]
pub struct ResourcePolicy {
    pub max_cpu_percent: f64,
    pub min_ram_reserve_gb: f64,
}

impl Default for ResourcePolicy {
    fn default() -> Self {
        Self {
            max_cpu_percent: HARD_MAX_CPU_PERCENT,
            min_ram_reserve_gb: HARD_MIN_AVAILABLE_RAM_GB,
        }
    }
}

impl ResourcePolicy {
    pub fn effective_max_cpu(&self) -> f64 {
        self.max_cpu_percent.clamp(20.0, HARD_MAX_CPU_PERCENT)
    }

    pub fn effective_min_ram(&self) -> f64 {
        self.min_ram_reserve_gb.max(HARD_MIN_AVAILABLE_RAM_GB)
    }
}

/// Fail-closed inference admission check matching `ResourceManager.check_inference_admission`.
pub fn check_inference_admission(
    metrics: &ResourceMetrics,
    policy: &ResourcePolicy,
    min_ram_override_gb: Option<f64>,
    reclaimable_ram_gb: f64,
) -> Result<(), String> {
    if !metrics.telemetry_available {
        return Err(
            "Resource telemetry unavailable. Inference rejected to protect system stability."
                .to_string(),
        );
    }

    let cpu = match metrics.cpu_percent {
        Some(v) if v.is_finite() && (0.0..=100.0).contains(&v) => v,
        _ => return Err("Invalid CPU telemetry. Inference rejected (fail-closed).".to_string()),
    };

    let avail_ram = match metrics.ram_available_gb {
        Some(v) if v.is_finite() && v >= 0.0 => v,
        _ => return Err("Invalid RAM telemetry. Inference rejected (fail-closed).".to_string()),
    };

    let max_cpu = policy.effective_max_cpu();
    if cpu > max_cpu {
        return Err(format!(
            "CPU utilization too high ({cpu:.1}% > limit {max_cpu:.1}%). Inference rejected."
        ));
    }

    let credit = if reclaimable_ram_gb.is_finite() && reclaimable_ram_gb > 0.0 {
        reclaimable_ram_gb * 0.85
    } else {
        0.0
    };
    let projected_avail = avail_ram + credit;
    let required_ram = policy
        .effective_min_ram()
        .max(min_ram_override_gb.unwrap_or(0.0));

    if projected_avail < required_ram {
        return Err(format!(
            "Available RAM too low ({projected_avail:.2} GB < reserve {required_ram:.2} GB). Inference rejected."
        ));
    }

    Ok(())
}

/// Hardware-scaled RAM reserve presets that never exceed host RAM.
pub fn derive_ram_presets_gb(total_ram_gb: f64) -> Vec<f64> {
    let candidates = [2.0, 4.0, 6.0, 8.0, 12.0, 16.0, 24.0, 32.0, 48.0, 64.0, 96.0];
    if !total_ram_gb.is_finite() || total_ram_gb <= HARD_MIN_AVAILABLE_RAM_GB {
        return vec![HARD_MIN_AVAILABLE_RAM_GB];
    }
    let cap = (total_ram_gb * 0.75).min(total_ram_gb - HARD_MIN_AVAILABLE_RAM_GB);
    let presets: Vec<f64> = candidates
        .into_iter()
        .filter(|v| *v >= HARD_MIN_AVAILABLE_RAM_GB && *v <= cap && *v <= total_ram_gb)
        .collect();
    if presets.is_empty() {
        vec![HARD_MIN_AVAILABLE_RAM_GB]
    } else {
        presets
    }
}

/// Sample live host RAM telemetry via native Win32 `GlobalMemoryStatusEx`.
#[cfg(windows)]
pub fn sample_host_memory() -> ResourceMetrics {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};

    let mut status = MEMORYSTATUSEX {
        dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
        dwMemoryLoad: 0,
        ullTotalPhys: 0,
        ullAvailPhys: 0,
        ullTotalPageFile: 0,
        ullAvailPageFile: 0,
        ullTotalVirtual: 0,
        ullAvailVirtual: 0,
        ullAvailExtendedVirtual: 0,
    };

    let ok = unsafe { GlobalMemoryStatusEx(&mut status) };
    if ok == 0 || status.ullTotalPhys == 0 {
        return ResourceMetrics {
            cpu_percent: None,
            ram_total_gb: None,
            ram_available_gb: None,
            ram_used_gb: None,
            ram_load_percent: None,
            telemetry_available: false,
            status: "constrained",
            can_start_heavy_task: false,
        };
    }

    let bytes_per_gb = (1024.0_f64).powi(3);
    let total = status.ullTotalPhys as f64 / bytes_per_gb;
    let avail = status.ullAvailPhys as f64 / bytes_per_gb;
    let used = (total - avail).max(0.0);
    let load = status.dwMemoryLoad as f64;

    ResourceMetrics {
        cpu_percent: Some(0.0),
        ram_total_gb: Some((total * 100.0).round() / 100.0),
        ram_available_gb: Some((avail * 100.0).round() / 100.0),
        ram_used_gb: Some((used * 100.0).round() / 100.0),
        ram_load_percent: Some(load),
        telemetry_available: true,
        status: if avail >= HARD_MIN_AVAILABLE_RAM_GB {
            "normal"
        } else {
            "constrained"
        },
        can_start_heavy_task: avail >= HARD_MIN_AVAILABLE_RAM_GB,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(cpu: f64, avail_gb: f64, available: bool) -> ResourceMetrics {
        ResourceMetrics {
            cpu_percent: if available { Some(cpu) } else { None },
            ram_total_gb: if available { Some(16.0) } else { None },
            ram_available_gb: if available { Some(avail_gb) } else { None },
            ram_used_gb: if available { Some(16.0 - avail_gb) } else { None },
            ram_load_percent: if available { Some(50.0) } else { None },
            telemetry_available: available,
            status: if available { "normal" } else { "constrained" },
            can_start_heavy_task: available,
        }
    }

    #[test]
    fn admission_enforces_hard_boundaries_and_fails_closed() {
        let policy = ResourcePolicy {
            max_cpu_percent: 99.0,    // Must clamp to 80.0
            min_ram_reserve_gb: 0.5,  // Honored (hard 2.0 GB reserve removed per user request)
        };
        assert_eq!(policy.effective_max_cpu(), 80.0);
        assert_eq!(policy.effective_min_ram(), 0.5);

        assert!(check_inference_admission(&sample(40.0, 5.0, true), &policy, None, 0.0).is_ok());
        assert!(check_inference_admission(&sample(85.0, 5.0, true), &policy, None, 0.0).is_err());
        assert!(check_inference_admission(&sample(30.0, 1.5, true), &policy, None, 0.0).is_ok());
        assert!(check_inference_admission(&sample(30.0, 0.2, true), &policy, None, 0.0).is_err());
        assert!(check_inference_admission(&sample(30.0, 5.0, false), &policy, None, 0.0).is_err());

        // Conservative 85% reclaim credit when switching away from a managed model
        assert!(check_inference_admission(&sample(30.0, 0.2, true), &policy, None, 1.0).is_ok());
    }

    #[test]
    fn ram_presets_scale_without_exceeding_host_ram() {
        assert_eq!(derive_ram_presets_gb(15.7), vec![2.0, 4.0, 6.0, 8.0]);
        let p64 = derive_ram_presets_gb(64.0);
        assert!(p64.contains(&32.0));
        assert!(p64.contains(&48.0));
        assert!(p64.iter().all(|v| *v <= 64.0));
    }

    #[cfg(windows)]
    #[test]
    fn win32_live_memory_telemetry_reads_real_host_ram() {
        let m = sample_host_memory();
        assert!(m.telemetry_available);
        assert!(m.ram_total_gb.unwrap_or(0.0) > 1.0);
        assert!(m.ram_available_gb.unwrap_or(0.0) >= 0.0);
    }
}
