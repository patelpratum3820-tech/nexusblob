"""
Deterministic unit tests for ResourceManager timestamped CPU cache (Windows 15.6 ms fix).

Tests use mocked Windows GetSystemTimes / GlobalMemoryStatusEx outputs and a
controllable monotonic clock (no arbitrary sleep durations).
"""
import concurrent.futures
import os
import sys
import threading
import unittest
from unittest.mock import patch

sys.path.insert(0, os.path.abspath(os.path.join(os.path.dirname(__file__), "..")))

from tests.isolation import ensure_session_test_db
ensure_session_test_db()

from app.services.resource_mgr import CPU_CACHE_FRESHNESS_SEC, ResourceManager


class FakeClock:
    def __init__(self, initial: float = 100.0):
        self.now = initial

    def __call__(self) -> float:
        return self.now

    def advance(self, delta: float) -> float:
        self.now += delta
        return self.now


class FakeGetSystemTimes:
    """Thread-safe sequence/callable mock populating ctypes _FILETIME structs."""
    def __init__(self, sequence):
        self._seq = list(sequence)
        self._idx = 0
        self._lock = threading.Lock()

    def __call__(self, idle_ref, kernel_ref, user_ref):
        with self._lock:
            item = self._seq[min(self._idx, len(self._seq) - 1)]
            self._idx += 1

        if isinstance(item, Exception):
            raise item
        if item is False or item is None:
            return 0

        idle_val, kernel_val, user_val = item
        idle_ref._obj.dwLowDateTime = idle_val & 0xFFFFFFFF
        idle_ref._obj.dwHighDateTime = (idle_val >> 32) & 0xFFFFFFFF
        kernel_ref._obj.dwLowDateTime = kernel_val & 0xFFFFFFFF
        kernel_ref._obj.dwHighDateTime = (kernel_val >> 32) & 0xFFFFFFFF
        user_ref._obj.dwLowDateTime = user_val & 0xFFFFFFFF
        user_ref._obj.dwHighDateTime = (user_val >> 32) & 0xFFFFFFFF
        return 1


class TestResourceCPUCache(unittest.TestCase):
    def setUp(self):
        self.mgr = ResourceManager(prime_cpu_baseline=False)

    def test_01_normal_counter_advancement_calculates_and_stores_sample(self):
        """Normal counter advancement computes CPU % and records timestamped cache."""
        clock = FakeClock(100.0)
        # Baseline: idle=1000, kernel=1000, user=500
        # Next:     idle=1700, kernel=1800, user=700 -> total_sys = 800 + 200 = 1000, idle_delta = 700 -> 30.0%
        fake_gst = FakeGetSystemTimes([(1000, 1000, 500), (1700, 1800, 700)])

        with patch("ctypes.windll.kernel32.GetSystemTimes", side_effect=fake_gst):
            with patch("time.monotonic", side_effect=clock):
                self.assertIsNone(self.mgr._get_system_cpu())
                clock.advance(0.05)
                cpu = self.mgr._get_system_cpu()
                self.assertEqual(cpu, 30.0)
                self.assertEqual(self.mgr._last_valid_cpu_percent, 30.0)
                self.assertEqual(self.mgr._last_valid_cpu_timestamp, 100.05)
                self.assertEqual(self.mgr._last_system_times, (1700, 1800, 700))

    def test_02_zero_delta_reuses_fresh_sample(self):
        """Immediate repeated calls with unchanged counters reuse fresh cached CPU reading."""
        clock = FakeClock(200.0)
        fake_gst = FakeGetSystemTimes([
            (1000, 1000, 500),
            (1600, 1800, 700),  # total_sys=1000, idle=600 -> 40.0%
            (1600, 1800, 700),  # zero delta 5 ms later
            (1600, 1800, 700),  # zero delta 900 ms later (still <= 1.0 s)
        ])

        with patch("ctypes.windll.kernel32.GetSystemTimes", side_effect=fake_gst):
            with patch("time.monotonic", side_effect=clock):
                self.assertIsNone(self.mgr._get_system_cpu())
                clock.advance(0.05)
                self.assertEqual(self.mgr._get_system_cpu(), 40.0)

                clock.advance(0.005)
                self.assertEqual(self.mgr._get_system_cpu(), 40.0)

                clock.advance(0.895)
                self.assertEqual(self.mgr._get_system_cpu(), 40.0)

    def test_03_reusing_cached_sample_preserves_counter_baseline(self):
        """Reusing cached sample on zero delta must NOT overwrite _last_system_times."""
        clock = FakeClock(300.0)
        fake_gst = FakeGetSystemTimes([
            (1000, 1000, 500),
            (1750, 1800, 700),  # 25.0%, baseline becomes (1750, 1800, 700)
            (1750, 1800, 700),  # zero delta
            (2550, 2600, 900),  # later advance vs preserved (1750, 1800, 700): total=1000, idle=800 -> 20.0%
        ])

        with patch("ctypes.windll.kernel32.GetSystemTimes", side_effect=fake_gst):
            with patch("time.monotonic", side_effect=clock):
                self.mgr._get_system_cpu()
                clock.advance(0.05)
                self.assertEqual(self.mgr._get_system_cpu(), 25.0)
                saved_baseline = self.mgr._last_system_times

                clock.advance(0.004)
                self.assertEqual(self.mgr._get_system_cpu(), 25.0)
                self.assertEqual(self.mgr._last_system_times, saved_baseline)

                clock.advance(0.05)
                self.assertEqual(self.mgr._get_system_cpu(), 20.0)
                self.assertEqual(self.mgr._last_system_times, (2550, 2600, 900))

    def test_04_zero_delta_without_previous_valid_sample_fails_closed(self):
        """Zero counter delta before any valid reading exists must return None."""
        clock = FakeClock(400.0)
        fake_gst = FakeGetSystemTimes([
            (1000, 1000, 500),
            (1000, 1000, 500),
        ])

        with patch("ctypes.windll.kernel32.GetSystemTimes", side_effect=fake_gst):
            with patch("time.monotonic", side_effect=clock):
                self.assertIsNone(self.mgr._get_system_cpu())
                clock.advance(0.005)
                self.assertIsNone(self.mgr._get_system_cpu())

    def test_05_stale_cached_sample_fails_closed(self):
        """Cached CPU reading older than freshness window (1.0 s) must fail closed."""
        clock = FakeClock(500.0)
        fake_gst = FakeGetSystemTimes([
            (1000, 1000, 500),
            (1800, 1800, 700),  # 20.0% at t=500.05
            (1800, 1800, 700),  # zero delta at t=501.06 (> 1.0 s age)
        ])

        with patch("ctypes.windll.kernel32.GetSystemTimes", side_effect=fake_gst):
            with patch("time.monotonic", side_effect=clock):
                self.mgr._get_system_cpu()
                clock.advance(0.05)
                self.assertEqual(self.mgr._get_system_cpu(), 20.0)

                clock.advance(CPU_CACHE_FRESHNESS_SEC + 0.01)
                self.assertIsNone(self.mgr._get_system_cpu())

    def test_06_windows_api_failure_fails_closed_despite_fresh_cache(self):
        """GetSystemTimes failure or exception must fail closed even when fresh cache exists."""
        clock = FakeClock(600.0)
        fake_gst = FakeGetSystemTimes([
            (1000, 1000, 500),
            (1800, 1800, 700),  # 20.0% cached at t=600.05
            False,              # API returns 0 at t=600.06
            OSError("win32 err"),
        ])

        with patch("ctypes.windll.kernel32.GetSystemTimes", side_effect=fake_gst):
            with patch("time.monotonic", side_effect=clock):
                self.mgr._get_system_cpu()
                clock.advance(0.05)
                self.assertEqual(self.mgr._get_system_cpu(), 20.0)

                clock.advance(0.01)
                self.assertIsNone(self.mgr._get_system_cpu())

                clock.advance(0.01)
                self.assertIsNone(self.mgr._get_system_cpu())

    def test_07_invalid_or_impossible_counters_not_cached(self):
        """Impossible counter values must return None and never overwrite valid cache with bad numbers."""
        clock = FakeClock(700.0)
        # Step 1: baseline (1000, 1000, 500)
        # Step 2: idle_delta=1200 > total_sys=500 (impossible)
        # Step 3: total_sys == 0 while idle_delta != 0 (inconsistent)
        # Step 4: counter regression (total_sys < 0)
        fake_gst = FakeGetSystemTimes([
            (1000, 1000, 500),
            (2200, 1500, 500),
            (2250, 1500, 500),
            (2000, 1400, 400),
        ])

        with patch("ctypes.windll.kernel32.GetSystemTimes", side_effect=fake_gst):
            with patch("time.monotonic", side_effect=clock):
                self.mgr._get_system_cpu()
                clock.advance(0.05)
                self.assertIsNone(self.mgr._get_system_cpu())
                self.assertIsNone(self.mgr._last_valid_cpu_percent)

                clock.advance(0.05)
                self.assertIsNone(self.mgr._get_system_cpu())
                self.assertIsNone(self.mgr._last_valid_cpu_percent)

                clock.advance(0.05)
                self.assertIsNone(self.mgr._get_system_cpu())
                self.assertIsNone(self.mgr._last_valid_cpu_percent)

    def test_08_later_valid_advancement_recovers_after_stale_cache(self):
        """After cache expiration, a subsequent valid counter advance recovers normal sampling."""
        clock = FakeClock(800.0)
        fake_gst = FakeGetSystemTimes([
            (1000, 1000, 500),
            (1800, 1800, 700),  # 20.0%
            (1800, 1800, 700),  # stale at +1.5s -> None
            (2300, 2600, 900),  # advance from preserved (1800,1800,700): total=1000, idle=500 -> 50.0%
        ])

        with patch("ctypes.windll.kernel32.GetSystemTimes", side_effect=fake_gst):
            with patch("time.monotonic", side_effect=clock):
                self.mgr._get_system_cpu()
                clock.advance(0.05)
                self.assertEqual(self.mgr._get_system_cpu(), 20.0)

                clock.advance(1.5)
                self.assertIsNone(self.mgr._get_system_cpu())

                clock.advance(0.05)
                self.assertEqual(self.mgr._get_system_cpu(), 50.0)

    def test_09_rapid_admission_checks_no_spurious_rejection_and_respects_thresholds(self):
        """Rapid consecutive admission calls succeed when fresh sample is valid and reject when CPU exceeds limit."""
        clock = FakeClock(900.0)
        fake_gst = FakeGetSystemTimes([
            (1000, 1000, 500),
            (1800, 1800, 700),  # 20.0% -> admitted
            (1800, 1800, 700),  # rapid zero-delta -> reuses 20.0% -> admitted
            (1800, 1800, 700),  # stale after 1.2s -> rejected
            (1900, 2600, 900),  # 90.0% (> 80%) -> rejected for high CPU
            (1900, 2600, 900),  # rapid zero-delta -> reuses 90.0% -> still rejected!
        ])

        with patch.object(self.mgr, "_get_ram_info", return_value={
            "total_gb": 16.0, "avail_gb": 6.0, "used_gb": 10.0, "load_percent": 62.5
        }):
            with patch("ctypes.windll.kernel32.GetSystemTimes", side_effect=fake_gst):
                with patch("time.monotonic", side_effect=clock):
                    self.mgr._get_system_cpu()
                    clock.advance(0.05)
                    self.assertEqual(self.mgr.check_inference_admission(), (True, None))

                    clock.advance(0.002)
                    self.assertEqual(self.mgr.check_inference_admission(), (True, None))

                    clock.advance(1.2)
                    admitted_stale, reason_stale = self.mgr.check_inference_admission()
                    self.assertFalse(admitted_stale)
                    self.assertIn("unavailable", reason_stale.lower())

                    clock.advance(0.05)
                    admitted_hi, reason_hi = self.mgr.check_inference_admission()
                    self.assertFalse(admitted_hi)
                    self.assertIn("CPU utilization too high", reason_hi)

                    clock.advance(0.002)
                    admitted_hi2, reason_hi2 = self.mgr.check_inference_admission()
                    self.assertFalse(admitted_hi2)
                    self.assertIn("CPU utilization too high", reason_hi2)

    def test_10_concurrent_sampling_does_not_corrupt_state(self):
        """Concurrent threads calling sample_metrics/check_inference_admission do not corrupt CPU state."""
        clock = FakeClock(1000.0)
        # Alternating valid advances and zero-delta samples across concurrent threads
        seq = [(1000, 1000, 500)]
        idle, kernel, user = 1000, 1000, 500
        for step in range(80):
            if step % 3 == 0:
                idle += 700
                kernel += 800
                user += 200
            seq.append((idle, kernel, user))
        fake_gst = FakeGetSystemTimes(seq)

        with patch.object(self.mgr, "_get_ram_info", return_value={
            "total_gb": 16.0, "avail_gb": 6.0, "used_gb": 10.0, "load_percent": 62.5
        }):
            with patch("ctypes.windll.kernel32.GetSystemTimes", side_effect=fake_gst):
                with patch("time.monotonic", side_effect=clock):
                    self.mgr._get_system_cpu()
                    clock.advance(0.02)
                    self.mgr._get_system_cpu()

                    def worker():
                        res = self.mgr.sample_metrics()
                        return res["cpu_percent"], res["telemetry_available"]

                    with concurrent.futures.ThreadPoolExecutor(max_workers=8) as pool:
                        outputs = list(pool.map(lambda _: worker(), range(40)))

                    for cpu_val, avail in outputs:
                        self.assertTrue(avail)
                        self.assertEqual(cpu_val, 30.0)

    def test_11_transient_100_percent_tick_spike_confirms_real_load(self):
        """A spurious 100.0% sub-tick spike re-samples cleanly, while sustained 100.0% still rejects."""
        clock = FakeClock(1100.0)
        fake_gst = FakeGetSystemTimes([
            (1000, 1000, 500),
            (1000, 2000, 500),   # spurious 100.0% tick (idle_delta=0, total_sys=1000)
            (1800, 2800, 700),   # sustained follow-up: 20.0% -> admitted!
            (1800, 3800, 700),   # sustained 100.0% tick
            (1800, 4800, 700),   # confirmed 100.0% -> rejected!
        ])

        with patch.object(self.mgr, "_get_ram_info", return_value={
            "total_gb": 16.0, "avail_gb": 6.0, "used_gb": 10.0, "load_percent": 62.5
        }):
            with patch("ctypes.windll.kernel32.GetSystemTimes", side_effect=fake_gst):
                with patch("time.monotonic", side_effect=clock):
                    with patch("app.services.resource_mgr.time.sleep", return_value=None):
                        self.mgr._get_system_cpu()
                        clock.advance(0.05)
                        self.assertEqual(self.mgr.check_inference_admission(), (True, None))

                        clock.advance(0.05)
                        admitted, reason = self.mgr.check_inference_admission()
                        self.assertFalse(admitted)
                        self.assertIn("CPU utilization too high", reason)


if __name__ == "__main__":
    unittest.main()
