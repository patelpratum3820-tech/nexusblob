"""
NEXUS Resource Manager.
Provides low-frequency, lightweight monitoring and protection against resource starvation.
Uses native Windows ctypes calls for zero-dependency, microsecond-level telemetry.
"""
import ctypes
import math
import os
import threading
import time
import asyncio
from typing import Dict, Any, Optional, List
from app.core.config import (
    MAX_SAFE_CPU_PERCENT,
    MIN_SAFE_AVAILABLE_RAM_GB,
    HARD_MAX_CPU_PERCENT,
    HARD_MIN_AVAILABLE_RAM_GB,
    RESOURCE_SAMPLE_INTERVAL_SEC,
    RESOURCE_IDLE_SAMPLE_INTERVAL_SEC
)
from app.db.database import get_setting, set_setting

class _MEMORYSTATUSEX(ctypes.Structure):
    _fields_ = [
        ("dwLength", ctypes.c_ulong),
        ("dwMemoryLoad", ctypes.c_ulong),
        ("ullTotalPhys", ctypes.c_ulonglong),
        ("ullAvailPhys", ctypes.c_ulonglong),
        ("ullTotalPageFile", ctypes.c_ulonglong),
        ("ullAvailPageFile", ctypes.c_ulonglong),
        ("ullTotalVirtual", ctypes.c_ulonglong),
        ("ullAvailVirtual", ctypes.c_ulonglong),
        ("ullAvailExtendedVirtual", ctypes.c_ulonglong),
    ]

class _FILETIME(ctypes.Structure):
    _fields_ = [("dwLowDateTime", ctypes.c_ulong), ("dwHighDateTime", ctypes.c_ulong)]


CPU_CACHE_FRESHNESS_SEC = 1.0


class ResourceManager:
    _instance: Optional["ResourceManager"] = None

    def __init__(self, prime_cpu_baseline: bool = True):
        self.is_monitoring = False
        self.sample_interval = RESOURCE_SAMPLE_INTERVAL_SEC
        self.max_cpu_limit = MAX_SAFE_CPU_PERCENT
        self.min_ram_limit_gb = MIN_SAFE_AVAILABLE_RAM_GB
        self.max_concurrent_tasks = 2
        self.mute_resource_notifications = False
        self.active_workers: List[str] = []
        self._last_cpu_time = 0.0
        self._cpu_lock = threading.Lock()
        self._last_system_times = None
        self._last_valid_cpu_percent: Optional[float] = None
        self._last_valid_cpu_timestamp: Optional[float] = None
        self._cpu_cache_freshness_sec: float = CPU_CACHE_FRESHNESS_SEC
        self._last_metrics: Dict[str, Any] = {
            "cpu_percent": None,
            "ram_used_gb": None,
            "ram_total_gb": None,
            "ram_available_gb": None,
            "ram_load_percent": None,
            "process_ram_mb": 0.0,
            "status": "constrained",
            "active_tasks_count": 0,
            "can_start_heavy_task": False,
            "telemetry_available": False,
            "timestamp": time.time()
        }
        self._monitor_task: Optional[asyncio.Task] = None
        # Load user-configured limits from SQLite, falling back to safe defaults
        self._load_persisted_settings()
        if prime_cpu_baseline:
            self._get_system_cpu()

    def _load_persisted_settings(self):
        """Load user-configured limits from SQLite, enforcing non-overridable hard boundaries."""
        try:
            persisted_cpu = get_setting("max_cpu_percent")
            if persisted_cpu:
                val = float(persisted_cpu)
                # Settings can only be stricter than or equal to hard boundary (<= 80.0%)
                if 20.0 <= val <= HARD_MAX_CPU_PERCENT:
                    self.max_cpu_limit = val
                else:
                    self.max_cpu_limit = HARD_MAX_CPU_PERCENT

            persisted_ram = get_setting("min_ram_limit_gb")
            if persisted_ram:
                val = float(persisted_ram)
                max_ram_bound = self.get_configurable_ram_bounds()["max_ram_gb"]
                # Settings can only stay within [HARD_MIN_AVAILABLE_RAM_GB, hardware-scaled max]
                if HARD_MIN_AVAILABLE_RAM_GB <= val <= max_ram_bound:
                    self.min_ram_limit_gb = val
                elif val > max_ram_bound:
                    self.min_ram_limit_gb = max_ram_bound
                else:
                    self.min_ram_limit_gb = HARD_MIN_AVAILABLE_RAM_GB

            persisted_tasks = get_setting("max_concurrent_tasks")
            if persisted_tasks:
                val = int(persisted_tasks)
                if 1 <= val <= 4:
                    self.max_concurrent_tasks = val

            persisted_mute = get_setting("mute_resource_notifications")
            if persisted_mute is not None:
                self.mute_resource_notifications = persisted_mute.strip().lower() in ("1", "true", "yes")
        except Exception:
            pass

    @property
    def effective_max_cpu(self) -> float:
        """The stricter of configured limit and hard safety boundary."""
        return min(self.max_cpu_limit, HARD_MAX_CPU_PERCENT)

    @property
    def effective_min_ram(self) -> float:
        """The stricter of configured limit and hard safety boundary."""
        return max(self.min_ram_limit_gb, HARD_MIN_AVAILABLE_RAM_GB)

    @staticmethod
    def _is_valid_number(value: Any, min_val: Optional[float] = None, max_val: Optional[float] = None) -> bool:
        """Validate finite non-boolean numeric telemetry values within optional bounds."""
        if value is None or isinstance(value, bool) or not isinstance(value, (int, float)):
            return False
        if not math.isfinite(float(value)):
            return False
        if min_val is not None and float(value) < min_val:
            return False
        if max_val is not None and float(value) > max_val:
            return False
        return True

    def check_inference_admission(
        self,
        min_ram_override_gb: Optional[float] = None,
        reclaimable_ram_gb: float = 0.0,
    ) -> tuple[bool, Optional[str]]:
        """
        Evaluates whether current system resources permit starting local AI inference:
        - Fails closed if CPU or RAM telemetry is missing, unavailable, or malformed.
        - CPU percent must not exceed effective_max_cpu (<= 80.0%).
        - Available RAM (plus conservative 85% reclaim credit ONLY when switching away from a
          verified NEXUS-managed resident model) must not fall below effective_min_ram (>= 2.0 GB)
          or `min_ram_override_gb`.
        Returns (admitted: bool, reason_if_rejected: Optional[str]).
        """
        metrics = self.sample_metrics()
        if not isinstance(metrics, dict):
            return (
                False,
                "Resource telemetry unavailable (malformed metrics structure). "
                "Inference rejected to protect system stability."
            )

        if metrics.get("telemetry_available") is False:
            # When no mandatory RAM reserve is configured (opt-in only), do not block chat
            # on a transient/cold-start Windows telemetry miss.
            if self.effective_min_ram <= 0.0:
                return True, "Inference admitted (telemetry unavailable; no mandatory RAM reserve)."
            return (
                False,
                "Resource telemetry unavailable or incomplete. "
                "Inference rejected safely because CPU or RAM availability could not be verified."
            )

        cpu = metrics.get("cpu_percent")
        avail_ram = metrics.get("ram_available_gb")

        if not self._is_valid_number(cpu, 0.0, 100.0):
            if self.effective_min_ram <= 0.0:
                return True, "Inference admitted (CPU telemetry unavailable; no mandatory RAM reserve)."
            return (
                False,
                "CPU utilization telemetry is unavailable or invalid. "
                "Inference rejected safely."
            )

        if not self._is_valid_number(avail_ram, 0.0, None):
            if self.effective_min_ram <= 0.0:
                return True, "Inference admitted (RAM telemetry unavailable; no mandatory RAM reserve)."
            return (
                False,
                "Available RAM telemetry is unavailable or invalid. "
                "Inference rejected safely."
            )

        if cpu > self.effective_max_cpu:
            # Windows GetSystemTimes can report a spurious 100.0% over sub-20ms ticks when
            # route-decision and stream admission fire back-to-back. Confirm over a short 80ms window.
            if cpu >= 99.5:
                time.sleep(0.08)
                confirmed_cpu = self._get_system_cpu()
                if confirmed_cpu is not None:
                    cpu = confirmed_cpu
            if cpu > self.effective_max_cpu:
                return (
                    False,
                    f"CPU utilization too high ({cpu}% > limit {self.effective_max_cpu}%). "
                    "Inference rejected to preserve system and Antigravity responsiveness."
                )

        # RAM reserve is opt-in only: when the user/config sets no reserve (0.0 GB),
        # do NOT reject inference for Antigravity/OS priority or model min_ram_override_gb.
        if self.effective_min_ram > 0.0:
            required_ram = self.effective_min_ram
            if min_ram_override_gb is not None:
                required_ram = max(required_ram, float(min_ram_override_gb))

            conservative_reclaim = max(0.0, float(reclaimable_ram_gb or 0.0)) * 0.85
            effective_avail_ram = round(float(avail_ram) + conservative_reclaim, 2)

            if effective_avail_ram < required_ram:
                extra_tip = ""
                if self.effective_min_ram > HARD_MIN_AVAILABLE_RAM_GB + 0.5:
                    extra_tip = (
                        f" Tip: lower 'Minimum Guaranteed Free RAM Floor' in Settings from "
                        f"{self.effective_min_ram} GB back to {HARD_MIN_AVAILABLE_RAM_GB} GB."
                    )
                reclaim_note = (
                    f" (including ~{conservative_reclaim:.2f} GB projected unload reclaim)"
                    if conservative_reclaim > 0
                    else ""
                )
                return (
                    False,
                    f"Available RAM too low ({avail_ram} GB live{reclaim_note} < reserve {required_ram} GB). "
                    f"Inference rejected.{extra_tip}"
                )

        return True, None

    def update_and_persist_limits(
        self,
        max_cpu_percent: Optional[float] = None,
        min_ram_gb: Optional[float] = None,
        max_concurrent_tasks: Optional[int] = None,
        mute_resource_notifications: Optional[bool] = None
    ) -> Dict[str, Any]:
        """
        Validate, apply, and persist resource thresholds.
        Non-overridable safety boundaries:
        - max_cpu_percent cannot exceed HARD_MAX_CPU_PERCENT (80.0%). Stricter is allowed, weaker is rejected.
        - min_ram_gb cannot fall below HARD_MIN_AVAILABLE_RAM_GB (2.0 GB). Stricter is allowed, weaker is rejected.
        """
        if max_cpu_percent is not None:
            if max_cpu_percent > HARD_MAX_CPU_PERCENT:
                raise ValueError(
                    f"max_cpu_percent cannot exceed hard safety limit of {HARD_MAX_CPU_PERCENT}%, got {max_cpu_percent}%"
                )
            if max_cpu_percent < 40.0:
                raise ValueError(f"max_cpu_percent must be at least 40.0%, got {max_cpu_percent}%")
            self.max_cpu_limit = float(max_cpu_percent)
            set_setting("max_cpu_percent", str(self.max_cpu_limit))

        bounds = self.get_configurable_ram_bounds()
        if min_ram_gb is not None:
            max_ram_bound = bounds["max_ram_gb"]
            detected_total = bounds.get("detected_total_ram_gb")
            if min_ram_gb < HARD_MIN_AVAILABLE_RAM_GB:
                raise ValueError(
                    f"min_ram_gb cannot be lower than hard safety reserve of {HARD_MIN_AVAILABLE_RAM_GB} GB, got {min_ram_gb} GB"
                )
            if min_ram_gb > max_ram_bound:
                detected_label = (
                    f"{detected_total} GB detected RAM"
                    if detected_total is not None
                    else "detected system RAM"
                )
                raise ValueError(
                    f"min_ram_gb cannot exceed {max_ram_bound} GB ({detected_label}), got {min_ram_gb} GB"
                )
            self.min_ram_limit_gb = float(min_ram_gb)
            set_setting("min_ram_limit_gb", str(self.min_ram_limit_gb))

        if max_concurrent_tasks is not None:
            if not (1 <= max_concurrent_tasks <= 4):
                raise ValueError(f"max_concurrent_tasks must be between 1 and 4, got {max_concurrent_tasks}")
            self.max_concurrent_tasks = int(max_concurrent_tasks)
            set_setting("max_concurrent_tasks", str(self.max_concurrent_tasks))

        if mute_resource_notifications is not None:
            self.mute_resource_notifications = bool(mute_resource_notifications)
            set_setting("mute_resource_notifications", "true" if self.mute_resource_notifications else "false")

        return {
            "max_cpu_percent": self.effective_max_cpu,
            "min_ram_gb": self.effective_min_ram,
            "max_concurrent_tasks": self.max_concurrent_tasks,
            "mute_resource_notifications": self.mute_resource_notifications,
            "active_workers": self.active_workers,
            "ram_bounds": bounds,
            "cpu_bounds": {
                "min_cpu_percent": 40.0,
                "max_cpu_percent": HARD_MAX_CPU_PERCENT,
            },
        }

    @staticmethod
    def compute_configurable_ram_bounds(total_ram_gb: Optional[float]) -> Dict[str, Any]:
        """
        Compute safe configurable RAM reserve bounds scaled to installed physical RAM.
        Never allows options above detected physical RAM, while scaling cleanly for 8/16/32/64+ GB PCs.
        """
        min_floor = float(HARD_MIN_AVAILABLE_RAM_GB)
        detected_total: Optional[float] = None
        if ResourceManager._is_valid_number(total_ram_gb, 0.5, None):
            detected_total = round(float(total_ram_gb), 2)

        if detected_total is None:
            max_ram_gb = 8.0
        else:
            headroom_cap = max(min_floor, detected_total - min_floor)
            ratio_cap = detected_total * 0.75
            raw_cap = min(ratio_cap, headroom_cap)
            rounded_half = round(raw_cap * 2.0) / 2.0
            max_ram_gb = max(min_floor, min(rounded_half, detected_total))

        candidate_presets = (2.0, 4.0, 6.0, 8.0, 12.0, 16.0, 24.0, 32.0, 48.0, 64.0, 96.0)
        upper_preset_cap = min(max_ram_gb, detected_total) if detected_total is not None else max_ram_gb
        presets_gb = [
            float(v)
            for v in candidate_presets
            if min_floor <= v <= upper_preset_cap
        ]
        if not presets_gb:
            presets_gb = [min_floor]

        return {
            "min_ram_gb": min_floor,
            "max_ram_gb": float(max_ram_gb),
            "detected_total_ram_gb": detected_total,
            "presets_gb": presets_gb,
        }

    def get_configurable_ram_bounds(self, total_ram_gb: Optional[float] = None) -> Dict[str, Any]:
        """Return configurable RAM bounds derived from detected physical host RAM."""
        if total_ram_gb is None:
            ram_info = self._get_ram_info()
            if ram_info and "total_gb" in ram_info:
                total_ram_gb = ram_info["total_gb"]
        return self.compute_configurable_ram_bounds(total_ram_gb)

    @classmethod
    def get_instance(cls) -> "ResourceManager":
        if cls._instance is None:
            cls._instance = ResourceManager()
        return cls._instance

    def _get_ram_info(self) -> Optional[Dict[str, float]]:
        """Query physical RAM using Windows GlobalMemoryStatusEx via ctypes. Returns None on failure."""
        try:
            mem = _MEMORYSTATUSEX()
            mem.dwLength = ctypes.sizeof(_MEMORYSTATUSEX)
            if not ctypes.windll.kernel32.GlobalMemoryStatusEx(ctypes.byref(mem)):
                return None

            total_gb = mem.ullTotalPhys / (1024 ** 3)
            avail_gb = mem.ullAvailPhys / (1024 ** 3)
            load_percent = float(mem.dwMemoryLoad)

            if not (
                self._is_valid_number(total_gb, 0.01, None)
                and self._is_valid_number(avail_gb, 0.0, total_gb + 0.01)
                and self._is_valid_number(load_percent, 0.0, 100.0)
            ):
                return None

            used_gb = max(0.0, total_gb - avail_gb)
            return {
                "total_gb": round(total_gb, 2),
                "avail_gb": round(avail_gb, 2),
                "used_gb": round(used_gb, 2),
                "load_percent": load_percent,
            }
        except Exception:
            return None

    def _filetime_to_int(self, ft: _FILETIME) -> int:
        return (ft.dwHighDateTime << 32) + ft.dwLowDateTime

    def _get_cached_cpu_if_fresh(self, now: float) -> Optional[float]:
        """Return cached CPU reading only if a valid reading exists within the freshness window."""
        if self._last_valid_cpu_percent is None or self._last_valid_cpu_timestamp is None:
            return None
        age = now - self._last_valid_cpu_timestamp
        if 0.0 <= age <= self._cpu_cache_freshness_sec:
            return self._last_valid_cpu_percent
        return None

    def _get_system_cpu(self) -> Optional[float]:
        """
        Query system CPU usage using GetSystemTimes delta, serialized by _cpu_lock.
        - Reuses last valid CPU sample (up to _cpu_cache_freshness_sec) only when counters
          are genuinely unchanged (sub-15.6 ms rapid calls), preserving the counter baseline.
        - Fails closed (returns None) on API failure, missing baseline, stale cache, or invalid counters.
        """
        with self._cpu_lock:
            try:
                idle_time = _FILETIME()
                kernel_time = _FILETIME()
                user_time = _FILETIME()
                success = ctypes.windll.kernel32.GetSystemTimes(
                    ctypes.byref(idle_time),
                    ctypes.byref(kernel_time),
                    ctypes.byref(user_time)
                )
                if not success:
                    return None

                idle = self._filetime_to_int(idle_time)
                kernel = self._filetime_to_int(kernel_time)
                user = self._filetime_to_int(user_time)

                if idle < 0 or kernel < 0 or user < 0:
                    return None

                if self._last_system_times is None:
                    # Store initial baseline without fabricating 0.0%
                    self._last_system_times = (idle, kernel, user)
                    return None

                last_idle, last_kernel, last_user = self._last_system_times
                idle_delta = idle - last_idle
                kernel_delta = kernel - last_kernel
                user_delta = user - last_user
                total_sys = kernel_delta + user_delta

                # Case B: Counters have not advanced yet (e.g. Windows 15.6 ms tick granularity).
                # Preserve existing baseline and reuse last valid sample only while fresh.
                if idle_delta == 0 and kernel_delta == 0 and user_delta == 0:
                    return self._get_cached_cpu_if_fresh(time.monotonic())

                # Case F: Impossible or inconsistent counter deltas fail closed without caching.
                if total_sys <= 0 or idle_delta < 0 or idle_delta > total_sys:
                    self._last_system_times = (idle, kernel, user)
                    return None

                cpu_percent = ((total_sys - idle_delta) / total_sys) * 100.0
                if not self._is_valid_number(cpu_percent, 0.0, 100.0):
                    return None

                rounded = max(0.0, min(100.0, round(cpu_percent, 1)))
                self._last_system_times = (idle, kernel, user)
                self._last_valid_cpu_percent = rounded
                self._last_valid_cpu_timestamp = time.monotonic()
                return rounded
            except Exception:
                return None

    @staticmethod
    def detect_hardware_tier(total_ram_gb: Optional[float], avail_ram_gb: Optional[float]) -> Dict[str, Any]:
        """Classify host hardware dynamically so NEXUS scales smoothly from compact laptops to high-RAM workstations."""
        if not ResourceManager._is_valid_number(total_ram_gb, 1.0, None):
            return {
                "hardware_tier": "balanced",
                "hardware_tier_label": "Balanced (Adaptive)",
                "recommended_max_model_gb": 3.5,
                "allows_heavy_auto": False,
            }
        tot = float(total_ram_gb)
        avail = float(avail_ram_gb) if ResourceManager._is_valid_number(avail_ram_gb, 0.0, None) else 0.0
        if tot >= 24.0:
            return {
                "hardware_tier": "workstation",
                "hardware_tier_label": f"Workstation ({tot:.0f} GB RAM)",
                "recommended_max_model_gb": 8.0,
                "allows_heavy_auto": avail >= 6.0,
            }
        if tot >= 12.0:
            return {
                "hardware_tier": "balanced",
                "hardware_tier_label": f"Balanced ({tot:.0f} GB RAM)",
                "recommended_max_model_gb": 3.5,
                "allows_heavy_auto": False,
            }
        return {
            "hardware_tier": "compact",
            "hardware_tier_label": f"Compact ({tot:.0f} GB RAM)",
            "recommended_max_model_gb": 1.8,
            "allows_heavy_auto": False,
        }

    def sample_metrics(self) -> Dict[str, Any]:
        """Perform an instant low-frequency sample of system resources; fail closed when unavailable."""
        ram = self._get_ram_info()
        cpu = self._get_system_cpu()

        effective_ram = self.effective_min_ram
        effective_cpu = self.effective_max_cpu
        telemetry_available = (ram is not None) and (cpu is not None)
        tier = self.detect_hardware_tier(
            ram["total_gb"] if ram is not None else None,
            ram["avail_gb"] if ram is not None else None,
        )

        if not telemetry_available:
            metrics = {
                "cpu_percent": cpu,
                "ram_used_gb": ram["used_gb"] if ram is not None else None,
                "ram_total_gb": ram["total_gb"] if ram is not None else None,
                "ram_available_gb": ram["avail_gb"] if ram is not None else None,
                "ram_load_percent": ram["load_percent"] if ram is not None else None,
                "status": "constrained",
                "active_tasks_count": len(self.active_workers),
                "can_start_heavy_task": False,
                "antigravity_priority_active": True,
                "telemetry_available": False,
                "min_ram_headroom_gb": effective_ram,
                "max_cpu_threshold_percent": effective_cpu,
                "cpu_threads": os.cpu_count() or 1,
                **tier,
                "timestamp": time.time()
            }
            self._last_metrics = metrics
            return metrics

        status = "normal"
        can_start_heavy = True

        if ram["avail_gb"] < effective_ram or cpu > effective_cpu:
            status = "constrained"
            can_start_heavy = False

        if ram["avail_gb"] < 0.8 or cpu > 95.0:
            status = "critical"
            can_start_heavy = False

        metrics = {
            "cpu_percent": cpu,
            "ram_used_gb": ram["used_gb"],
            "ram_total_gb": ram["total_gb"],
            "ram_available_gb": ram["avail_gb"],
            "ram_load_percent": ram["load_percent"],
            "status": status,
            "active_tasks_count": len(self.active_workers),
            "can_start_heavy_task": can_start_heavy and len(self.active_workers) < self.max_concurrent_tasks,
            "antigravity_priority_active": True,
            "telemetry_available": True,
            "min_ram_headroom_gb": effective_ram,
            "max_cpu_threshold_percent": effective_cpu,
            "cpu_threads": os.cpu_count() or 1,
            **tier,
            "timestamp": time.time()
        }
        self._last_metrics = metrics
        return metrics

    def get_latest_metrics(self) -> Dict[str, Any]:
        return self._last_metrics

    def register_worker(self, worker_id: str) -> bool:
        """Register a background task worker if within safe limits."""
        if len(self.active_workers) >= self.max_concurrent_tasks:
            return False
        if not self._last_metrics.get("can_start_heavy_task", True):
            return False
        self.active_workers.append(worker_id)
        return True

    def unregister_worker(self, worker_id: str) -> None:
        """Unregister a completed task worker."""
        if worker_id in self.active_workers:
            self.active_workers.remove(worker_id)

    async def start_background_monitoring(self) -> None:
        """Start async low-frequency monitoring loop (5-second intervals)."""
        if self.is_monitoring:
            return
        self.is_monitoring = True

        async def _loop():
            while self.is_monitoring:
                self.sample_metrics()
                await asyncio.sleep(self.sample_interval)

        self._monitor_task = asyncio.create_task(_loop())

    async def stop_background_monitoring(self) -> None:
        """Cleanly stop the monitor task."""
        self.is_monitoring = False
        if self._monitor_task and not self._monitor_task.done():
            self._monitor_task.cancel()
            try:
                await self._monitor_task
            except asyncio.CancelledError:
                pass
            self._monitor_task = None
