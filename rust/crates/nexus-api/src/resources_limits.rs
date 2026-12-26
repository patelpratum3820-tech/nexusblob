//! Pure-Rust persisted Resource Limits store & routes (Step 6.5b).
//!
//! Uses `system_settings` in `nexus.db` (same table as Python `ResourceManager`)
//! and enforces `nexus_core::{HARD_MAX_CPU_PERCENT, HARD_MIN_AVAILABLE_RAM_GB}`.

use nexus_core::{HARD_MAX_CPU_PERCENT, HARD_MIN_AVAILABLE_RAM_GB};
use nexus_db::NexusDb;
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::sync::{Arc, Mutex};

pub type SharedLimitsStore = Arc<ResourceLimitsStore>;

const DEFAULT_MAX_CPU: f64 = 70.0;
const DEFAULT_MIN_RAM_GB: f64 = 2.5;
const DEFAULT_MAX_CONCURRENT: i64 = 1;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResourceLimitsSnapshot {
    pub max_cpu_percent: f64,
    pub min_ram_gb: f64,
    pub max_concurrent_tasks: i64,
    pub mute_resource_notifications: bool,
    pub active_workers: i64,
    pub ram_bounds: RamBounds,
    pub cpu_bounds: CpuBounds,
    pub hard_boundaries: HardBoundaries,
    pub engine: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RamBounds {
    pub min_ram_gb: f64,
    pub max_ram_gb: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CpuBounds {
    pub min_cpu_percent: f64,
    pub max_cpu_percent: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HardBoundaries {
    pub max_cpu_percent: f64,
    pub min_ram_gb: f64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct LimitUpdateRequest {
    pub max_cpu_percent: Option<f64>,
    pub min_ram_gb: Option<f64>,
    pub max_concurrent_tasks: Option<i64>,
    pub mute_resource_notifications: Option<bool>,
}

struct LimitsState {
    max_cpu_percent: f64,
    min_ram_gb: f64,
    max_concurrent_tasks: i64,
    mute_resource_notifications: bool,
    db: Option<NexusDb>,
}

pub struct ResourceLimitsStore {
    inner: Mutex<LimitsState>,
}

impl ResourceLimitsStore {
    pub fn in_memory() -> Self {
        Self {
            inner: Mutex::new(LimitsState {
                max_cpu_percent: DEFAULT_MAX_CPU.min(HARD_MAX_CPU_PERCENT),
                min_ram_gb: DEFAULT_MIN_RAM_GB.max(HARD_MIN_AVAILABLE_RAM_GB),
                max_concurrent_tasks: DEFAULT_MAX_CONCURRENT,
                mute_resource_notifications: false,
                db: None,
            }),
        }
    }

    pub fn open_db(path: &Path) -> Self {
        let store = Self::in_memory();
        if let Ok(db) = NexusDb::open(path) {
            let _ = db.ensure_settings_table();
            let mut inner = store.inner.lock().expect("limits mutex poisoned");
            if let Ok(Some(v)) = db.get_setting("max_cpu_percent") {
                if let Ok(parsed) = v.parse::<f64>() {
                    inner.max_cpu_percent = parsed.clamp(40.0, HARD_MAX_CPU_PERCENT);
                }
            }
            if let Ok(Some(v)) = db.get_setting("min_ram_limit_gb") {
                if let Ok(parsed) = v.parse::<f64>() {
                    inner.min_ram_gb = parsed.max(HARD_MIN_AVAILABLE_RAM_GB);
                }
            }
            if let Ok(Some(v)) = db.get_setting("max_concurrent_tasks") {
                if let Ok(parsed) = v.parse::<i64>() {
                    inner.max_concurrent_tasks = parsed.clamp(1, 4);
                }
            }
            if let Ok(Some(v)) = db.get_setting("mute_resource_notifications") {
                inner.mute_resource_notifications = v == "1" || v.eq_ignore_ascii_case("true");
            }
            inner.db = Some(db);
        }
        store
    }

    pub fn get_snapshot(&self) -> ResourceLimitsSnapshot {
        let inner = self.inner.lock().expect("limits mutex poisoned");
        ResourceLimitsSnapshot {
            max_cpu_percent: inner.max_cpu_percent,
            min_ram_gb: inner.min_ram_gb,
            max_concurrent_tasks: inner.max_concurrent_tasks,
            mute_resource_notifications: inner.mute_resource_notifications,
            active_workers: 0,
            ram_bounds: RamBounds {
                min_ram_gb: HARD_MIN_AVAILABLE_RAM_GB,
                max_ram_gb: 8.0,
            },
            cpu_bounds: CpuBounds {
                min_cpu_percent: 40.0,
                max_cpu_percent: HARD_MAX_CPU_PERCENT,
            },
            hard_boundaries: HardBoundaries {
                max_cpu_percent: HARD_MAX_CPU_PERCENT,
                min_ram_gb: HARD_MIN_AVAILABLE_RAM_GB,
            },
            engine: "rust".into(),
        }
    }

    pub fn update(&self, req: &LimitUpdateRequest) -> Result<ResourceLimitsSnapshot, String> {
        let mut inner = self.inner.lock().expect("limits mutex poisoned");
        if let Some(cpu) = req.max_cpu_percent {
            if !cpu.is_finite() || cpu < 40.0 || cpu > HARD_MAX_CPU_PERCENT {
                return Err(format!(
                    "max_cpu_percent must be between 40.0 and {HARD_MAX_CPU_PERCENT}"
                ));
            }
            inner.max_cpu_percent = cpu;
            if let Some(ref db) = inner.db {
                let _ = db.set_setting("max_cpu_percent", &cpu.to_string());
            }
        }
        if let Some(ram) = req.min_ram_gb {
            if !ram.is_finite() || ram < HARD_MIN_AVAILABLE_RAM_GB {
                return Err(format!(
                    "min_ram_gb must be >= {HARD_MIN_AVAILABLE_RAM_GB} GB"
                ));
            }
            inner.min_ram_gb = ram;
            if let Some(ref db) = inner.db {
                let _ = db.set_setting("min_ram_limit_gb", &ram.to_string());
            }
        }
        if let Some(tasks) = req.max_concurrent_tasks {
            if !(1..=4).contains(&tasks) {
                return Err("max_concurrent_tasks must be between 1 and 4".into());
            }
            inner.max_concurrent_tasks = tasks;
            if let Some(ref db) = inner.db {
                let _ = db.set_setting("max_concurrent_tasks", &tasks.to_string());
            }
        }
        if let Some(mute) = req.mute_resource_notifications {
            inner.mute_resource_notifications = mute;
            if let Some(ref db) = inner.db {
                let _ = db.set_setting("mute_resource_notifications", if mute { "1" } else { "0" });
            }
        }
        drop(inner);
        Ok(self.get_snapshot())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enforces_hard_cpu_and_ram_boundaries() {
        let store = ResourceLimitsStore::in_memory();
        assert!(store
            .update(&LimitUpdateRequest {
                max_cpu_percent: Some(95.0),
                min_ram_gb: None,
                max_concurrent_tasks: None,
                mute_resource_notifications: None,
            })
            .is_err());
        assert!(store
            .update(&LimitUpdateRequest {
                max_cpu_percent: None,
                min_ram_gb: Some(-1.0),
                max_concurrent_tasks: None,
                mute_resource_notifications: None,
            })
            .is_err());
        let ok = store
            .update(&LimitUpdateRequest {
                max_cpu_percent: Some(65.0),
                min_ram_gb: Some(3.0),
                max_concurrent_tasks: Some(1),
                mute_resource_notifications: Some(true),
            })
            .unwrap();
        assert_eq!(ok.max_cpu_percent, 65.0);
        assert_eq!(ok.min_ram_gb, 3.0);
        assert!(ok.mute_resource_notifications);
    }
}
