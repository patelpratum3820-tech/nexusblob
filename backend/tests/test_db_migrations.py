"""
Batch 4B Tests: SQLite PRAGMA user_version Migrations, Pre-Migration Backups & Chat History + FTS5.

Verifies:
1. Numbered migrations execute in order, once, updating PRAGMA user_version.
2. Re-running init_db()/run_migrations() is idempotent and skips redundant backups.
3. Upgrading a copy of live v0 nexus.db creates a pre-migration backup and preserves 100% of rows & settings.
4. Failed DDL/SQL inside a migration rolls back atomically without advancing PRAGMA user_version.
5. Backup & restore recovery reproduces identical records and passes PRAGMA integrity_check/foreign_key_check.
6. conversations, messages (CHECK + FK cascade), and messages_fts triggers stay synchronized on INSERT/UPDATE/DELETE.
7. prune_resource_logs enforces bounded retention.
"""
import os
import shutil
import sqlite3
import sys
import tempfile
import unittest
from contextlib import closing
from pathlib import Path

sys.path.insert(0, os.path.abspath(os.path.join(os.path.dirname(__file__), "..")))

from tests.isolation import IsolatedNexusDB, production_db_path
from app.db.database import (
    backup_active_db,
    get_db_cursor,
    get_db_path,
    get_setting,
    init_db,
    prune_resource_logs,
    verify_db_integrity,
)
from app.db.migrator import MigrationStep, discover_migrations, restore_db_backup, run_migrations


class TestDatabaseMigrations(unittest.TestCase):
    def test_01_fresh_db_migrations_and_idempotency(self):
        """Fresh DB applies numbered migrations in order once and skips on repeat run."""
        steps = discover_migrations()
        self.assertEqual([s.version for s in steps], [1, 2, 3, 4, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17])

        with IsolatedNexusDB() as iso:
            self.assertEqual(iso.db_path, get_db_path())
            integrity = verify_db_integrity()
            self.assertTrue(integrity["integrity_ok"])
            self.assertEqual(integrity["foreign_key_violations"], [])
            self.assertEqual(integrity["user_version"], 17)

            repeat = init_db()
            self.assertEqual(repeat["initial_version"], 17)
            self.assertEqual(repeat["final_version"], 17)
            self.assertEqual(repeat["applied_versions"], [])
            self.assertIsNone(repeat["backup_path"])

    def test_02_upgrade_copy_of_production_nexus_db_preserves_all_data(self):
        """Migrating a copy of real v0 nexus.db backs up first and preserves every row and setting."""
        prod = production_db_path()
        if not prod.exists():
            self.skipTest("Production nexus.db not present")

        with tempfile.TemporaryDirectory(prefix="nexus_mig_copy_", ignore_cleanup_errors=True) as tmpdir:
            copy_db = Path(tmpdir) / "copy_nexus.db"
            shutil.copy2(prod, copy_db)

            with closing(sqlite3.connect(str(copy_db))) as conn:
                before_counts = {
                    tbl: conn.execute(f"SELECT COUNT(*) FROM {tbl}").fetchone()[0]
                    for tbl in ("projects", "discovery_sessions", "discovery_answers", "memories", "system_settings")
                }
                before_settings = dict(conn.execute("SELECT key, value FROM system_settings").fetchall())
                before_ver = conn.execute("PRAGMA user_version;").fetchone()[0]
            self.assertIn(before_ver, (0, 2, 3, 4, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17))

            res = run_migrations(copy_db, auto_backup=True)
            self.assertEqual(res["initial_version"], before_ver)
            self.assertEqual(res["final_version"], 17)
            if before_ver == 0:
                self.assertEqual(res["applied_versions"], [1, 2, 3, 4, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17])
                self.assertIsNotNone(res["backup_path"])
                self.assertTrue(Path(res["backup_path"]).exists())
            else:
                # Also verify v0 -> v17 upgrade + pre-migration backup on a simulated v0 copy
                with closing(sqlite3.connect(str(copy_db))) as conn:
                    conn.execute("DROP TABLE IF EXISTS conversation_branches;")
                    conn.execute("DROP TABLE IF EXISTS email_notifications;")
                    conn.execute("DROP TABLE IF EXISTS email_notifier_config;")
                    conn.execute("DROP TABLE IF EXISTS remote_audit_log;")
                    conn.execute("DROP TABLE IF EXISTS remote_approvals;")
                    conn.execute("DROP TABLE IF EXISTS remote_pairing_codes;")
                    conn.execute("DROP TABLE IF EXISTS remote_devices;")
                    conn.execute("DROP TABLE IF EXISTS installed_skills;")
                    conn.execute("DROP TABLE IF EXISTS saved_routines;")
                    conn.execute("DROP TABLE IF EXISTS file_content_fts;")
                    conn.execute("DROP TABLE IF EXISTS file_content_index;")
                    conn.execute("DROP TABLE IF EXISTS enabled_folders;")
                    conn.execute("DROP TABLE IF EXISTS activity_timeline;")
                    conn.execute("DROP TABLE IF EXISTS action_undo_log;")
                    conn.execute("DROP TABLE IF EXISTS action_allowlist;")
                    conn.execute("DROP TABLE IF EXISTS memory_embeddings;")
                    conn.execute("DROP TABLE IF EXISTS memories_fts;")
                    conn.execute("DROP TABLE IF EXISTS action_logs;")
                    conn.execute("DROP TABLE IF EXISTS file_move_logs;")
                    conn.execute("DROP TABLE IF EXISTS operator_actions;")
                    conn.execute("DROP TABLE IF EXISTS research_requests;")
                    conn.execute("DROP TABLE IF EXISTS notes_items;")
                    conn.execute("DROP TABLE IF EXISTS messages_fts;")
                    conn.execute("DROP TABLE IF EXISTS messages;")
                    conn.execute("DROP TABLE IF EXISTS conversations;")
                    conn.execute("PRAGMA user_version = 0;")
                    conn.commit()
                v0_res = run_migrations(copy_db, auto_backup=True)
                self.assertEqual(v0_res["initial_version"], 0)
                self.assertEqual(v0_res["final_version"], 17)
                self.assertEqual(v0_res["applied_versions"], [1, 2, 3, 4, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17])
                self.assertIsNotNone(v0_res["backup_path"])
                self.assertTrue(Path(v0_res["backup_path"]).exists())

            with closing(sqlite3.connect(str(copy_db))) as conn:
                after_counts = {
                    tbl: conn.execute(f"SELECT COUNT(*) FROM {tbl}").fetchone()[0]
                    for tbl in ("projects", "discovery_sessions", "discovery_answers", "memories", "system_settings")
                }
                settings = dict(conn.execute("SELECT key, value FROM system_settings").fetchall())

            self.assertEqual(before_counts, after_counts)
            self.assertEqual(before_settings, settings)
            self.assertIn("max_cpu_percent", settings)
            self.assertIn("min_ram_limit_gb", settings)

            from app.db.migrator import verify_db_integrity as verify_path
            health = verify_path(copy_db)
            self.assertTrue(health["integrity_ok"])
            self.assertEqual(health["foreign_key_violations"], [])
            self.assertEqual(health["user_version"], 17)

    def test_03_failed_migration_rolls_back_atomically(self):
        """A failing migration must roll back DDL changes and preserve previous user_version."""
        with IsolatedNexusDB() as iso:
            def _broken_upgrade(cursor: sqlite3.Cursor) -> None:
                cursor.execute("CREATE TABLE should_rollback_table (id INTEGER PRIMARY KEY);")
                cursor.execute("INVALID SQL SYNTAX THAT FAILS;")

            steps = discover_migrations() + [
                MigrationStep(version=18, name="0018_broken", description="broken test", upgrade=_broken_upgrade)
            ]

            with self.assertRaises(sqlite3.OperationalError):
                run_migrations(iso.db_path, migrations=steps, auto_backup=True)

            health = verify_db_integrity()
            self.assertEqual(health["user_version"], 17)
            self.assertTrue(health["integrity_ok"])

            with get_db_cursor() as cursor:
                cursor.execute(
                    "SELECT name FROM sqlite_master WHERE type='table' AND name='should_rollback_table';"
                )
                self.assertIsNone(cursor.fetchone())

            backups = list((iso.db_path.parent / "backups").glob("nexus_v17_pre_migration_*.db"))
            self.assertGreaterEqual(len(backups), 1)

    def test_04_backup_and_restore_recovery(self):
        """WAL-consistent backup and restore recovers original data after simulated corruption/loss."""
        with IsolatedNexusDB() as iso:
            with get_db_cursor() as cursor:
                cursor.execute(
                    "INSERT INTO projects (id, name, description) VALUES ('proj_rec', 'Recovery Test', 'Keep me');"
                )

            backup_file = backup_active_db(tag="recovery_check")
            self.assertIsNotNone(backup_file)
            self.assertTrue(backup_file.exists())

            # Simulate accidental destructive write on active DB
            with get_db_cursor() as cursor:
                cursor.execute("DELETE FROM projects WHERE id = 'proj_rec';")
                cursor.execute("SELECT COUNT(*) FROM projects WHERE id = 'proj_rec';")
                self.assertEqual(cursor.fetchone()[0], 0)

            restore_db_backup(backup_file, iso.db_path)

            with get_db_cursor() as cursor:
                cursor.execute("SELECT name FROM projects WHERE id = 'proj_rec';")
                row = cursor.fetchone()
                self.assertIsNotNone(row)
                self.assertEqual(row["name"], "Recovery Test")

            self.assertTrue(verify_db_integrity()["integrity_ok"])

    def test_05_chat_history_fk_constraints_and_fts5_trigger_sync(self):
        """conversations/messages constraints and FTS5 triggers stay synced on insert/update/delete."""
        with IsolatedNexusDB():
            with get_db_cursor() as cursor:
                cursor.execute(
                    "INSERT INTO projects (id, name) VALUES ('proj_chat', 'Chat Proj');"
                )
                cursor.execute(
                    "INSERT INTO conversations (id, title, project_id, model_name) "
                    "VALUES ('conv_1', 'Architecture Q&A', 'proj_chat', 'gemma3:1b');"
                )
                cursor.execute(
                    "INSERT INTO messages (conversation_id, role, content, model_name, provider, tokens_per_second, eval_count) "
                    "VALUES ('conv_1', 'user', 'Explain sqlite_wal_checkpoint details', 'gemma3:1b', 'ollama', NULL, NULL);"
                )
                cursor.execute(
                    "INSERT INTO messages (conversation_id, role, content, model_name, provider, tokens_per_second, eval_count) "
                    "VALUES ('conv_1', 'assistant', 'WAL mode supports concurrent readers', 'gemma3:1b', 'ollama', 29.5, 42);"
                )

            # Invalid role violates CHECK constraint
            with self.assertRaises(sqlite3.IntegrityError):
                with get_db_cursor() as cursor:
                    cursor.execute(
                        "INSERT INTO messages (conversation_id, role, content) VALUES ('conv_1', 'bad_role', 'nope');"
                    )

            # Orphan conversation_id violates FK constraint
            with self.assertRaises(sqlite3.IntegrityError):
                with get_db_cursor() as cursor:
                    cursor.execute(
                        "INSERT INTO messages (conversation_id, role, content) VALUES ('missing_conv', 'user', 'nope');"
                    )

            # FTS5 query matches inserted message
            with get_db_cursor() as cursor:
                cursor.execute(
                    "SELECT conversation_id FROM messages_fts WHERE messages_fts MATCH 'sqlite_wal_checkpoint';"
                )
                rows = cursor.fetchall()
                self.assertEqual([r["conversation_id"] for r in rows], ["conv_1"])

                # Update message -> FTS5 updates automatically
                cursor.execute(
                    "UPDATE messages SET content = 'Explain fts5_tokenizer behavior' "
                    "WHERE conversation_id = 'conv_1' AND role = 'user';"
                )
                cursor.execute("SELECT rowid FROM messages_fts WHERE messages_fts MATCH 'sqlite_wal_checkpoint';")
                self.assertEqual(cursor.fetchall(), [])
                cursor.execute("SELECT conversation_id FROM messages_fts WHERE messages_fts MATCH 'fts5_tokenizer';")
                self.assertEqual([r["conversation_id"] for r in cursor.fetchall()], ["conv_1"])

                # Delete conversation -> ON DELETE CASCADE deletes messages and clears FTS5
                cursor.execute("DELETE FROM conversations WHERE id = 'conv_1';")
                cursor.execute("SELECT COUNT(*) FROM messages WHERE conversation_id = 'conv_1';")
                self.assertEqual(cursor.fetchone()[0], 0)
                cursor.execute("SELECT rowid FROM messages_fts WHERE messages_fts MATCH 'fts5_tokenizer';")
                self.assertEqual(cursor.fetchall(), [])

    def test_06_prune_resource_logs_bounded_retention(self):
        """prune_resource_logs keeps only the N most recent entries."""
        with IsolatedNexusDB():
            with get_db_cursor() as cursor:
                for i in range(50):
                    cursor.execute(
                        "INSERT INTO resource_logs (cpu_percent, ram_used_gb, ram_total_gb, active_workers, event_type) "
                        "VALUES (?, 8.0, 16.0, 0, 'test_sample');",
                        (float(i),),
                    )
            deleted = prune_resource_logs(max_rows=10)
            self.assertEqual(deleted, 40)

            with get_db_cursor() as cursor:
                cursor.execute("SELECT COUNT(*) AS cnt, MIN(cpu_percent) AS min_cpu FROM resource_logs;")
                row = cursor.fetchone()
                self.assertEqual(row["cnt"], 10)
                self.assertEqual(row["min_cpu"], 40.0)


if __name__ == "__main__":
    unittest.main()
