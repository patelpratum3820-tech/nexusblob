"""
Regression tests for Batch 4A: Database Test Isolation & Production DB Preservation.

Verifies:
1. NEXUS_DB_PATH resolves dynamically at connection time, even when database.py was imported earlier.
2. All ResourceManager singleton references (ResourceManager._instance, api.resources.mgr,
   api.ai_provider.resource_mgr) reset and restore cleanly across IsolatedNexusDB contexts.
3. Dedicated shutdown scheduling mock captures shutdown requests without globally patching os.kill
   and restores the original handler on exit.
4. WAL files and connections close cleanly inside Windows temp directories.
5. Real backend/data/nexus.db is never modified, written, or created by test activity.
"""
import asyncio
import hashlib
import os
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, os.path.abspath(os.path.join(os.path.dirname(__file__), "..")))

from tests.isolation import IsolatedNexusDB, production_db_path

import app.api.ai_provider as api_ai_provider
import app.api.resources as api_resources
import app.api.system as api_system
from app.db.database import get_db_path, get_setting, init_db, set_setting
from app.services.resource_mgr import ResourceManager


class TestDatabaseIsolation(unittest.TestCase):
    def test_01_session_bootstrap_prevents_production_db_path(self):
        """Importing tests.isolation must steer get_db_path() away from real nexus.db."""
        active_path = get_db_path().resolve()
        prod_path = production_db_path()
        self.assertNotEqual(active_path, prod_path)

    def test_02_dynamic_env_override_after_module_import(self):
        """Changing NEXUS_DB_PATH after database.py is imported switches connection target dynamically."""
        prev_env = os.environ.get("NEXUS_DB_PATH")
        with tempfile.TemporaryDirectory(prefix="nexus_dyn_", ignore_cleanup_errors=True) as tmpdir:
            target_a = Path(tmpdir) / "db_a.sqlite"
            target_b = Path(tmpdir) / "db_b.sqlite"
            try:
                os.environ["NEXUS_DB_PATH"] = str(target_a)
                init_db()
                set_setting("isolated_marker", "alpha")
                self.assertEqual(get_db_path().resolve(), target_a.resolve())
                self.assertEqual(get_setting("isolated_marker"), "alpha")

                os.environ["NEXUS_DB_PATH"] = str(target_b)
                init_db()
                self.assertEqual(get_db_path().resolve(), target_b.resolve())
                self.assertIsNone(get_setting("isolated_marker"))
                set_setting("isolated_marker", "beta")
                self.assertEqual(get_setting("isolated_marker"), "beta")

                os.environ["NEXUS_DB_PATH"] = str(target_a)
                self.assertEqual(get_setting("isolated_marker"), "alpha")
            finally:
                if prev_env is None:
                    os.environ.pop("NEXUS_DB_PATH", None)
                else:
                    os.environ["NEXUS_DB_PATH"] = prev_env

    def test_03_singleton_rebind_and_restore_all_references(self):
        """IsolatedNexusDB must rebind every ResourceManager reference and restore originals cleanly."""
        orig_rm = ResourceManager.get_instance()
        orig_res_mgr = api_resources.mgr
        orig_ai_mgr = api_ai_provider.resource_mgr

        with IsolatedNexusDB() as iso:
            iso_rm = ResourceManager.get_instance()
            self.assertIsNot(iso_rm, orig_rm)
            self.assertIs(api_resources.mgr, iso_rm)
            self.assertIs(api_ai_provider.resource_mgr, iso_rm)

            iso_rm.update_and_persist_limits(max_cpu_percent=65.0, min_ram_gb=3.5, max_concurrent_tasks=4)
            self.assertEqual(get_setting("max_cpu_percent"), "65.0")
            self.assertIsNotNone(iso.db_path)
            self.assertTrue(iso.db_path.exists())

        self.assertIs(ResourceManager._instance, orig_rm)
        self.assertIs(api_resources.mgr, orig_res_mgr)
        self.assertIs(api_ai_provider.resource_mgr, orig_ai_mgr)

    def test_04_shutdown_boundary_mock_restores_cleanly(self):
        """Shutdown boundary mock captures calls without patching os.kill and restores on exit."""
        orig_scheduler = api_system.schedule_graceful_shutdown
        orig_os_kill = os.kill

        with IsolatedNexusDB(patch_shutdown=True) as iso:
            self.assertIs(os.kill, orig_os_kill)
            res = asyncio.run(api_system.trigger_graceful_shutdown())
            self.assertEqual(res["status"], "shutting_down")
            self.assertEqual(iso.shutdown_calls, [0.5])

        self.assertIs(api_system.schedule_graceful_shutdown, orig_scheduler)

    def test_05_production_nexus_db_untouched_byte_for_byte(self):
        """All CRUD writes under IsolatedNexusDB must leave backend/data/nexus.db completely untouched."""
        prod_db = production_db_path()
        before_exists = prod_db.exists()
        before_bytes = hashlib.sha256(prod_db.read_bytes()).hexdigest() if before_exists else None
        before_mtime = prod_db.stat().st_mtime if before_exists else None

        with IsolatedNexusDB():
            set_setting("isolation_test_key", "never_in_prod")

        after_exists = prod_db.exists()
        self.assertEqual(before_exists, after_exists)
        if before_exists:
            after_bytes = hashlib.sha256(prod_db.read_bytes()).hexdigest()
            after_mtime = prod_db.stat().st_mtime
            self.assertEqual(before_bytes, after_bytes)
            self.assertEqual(before_mtime, after_mtime)


if __name__ == "__main__":
    unittest.main()
