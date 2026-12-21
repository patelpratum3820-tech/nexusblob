"""Migration 0016: Metadata-Only Read-Only Email Notifier & Config (Batch 11)."""
import sqlite3

VERSION = 16
DESCRIPTION = "Add metadata-only email_notifications and email_notifier_config tables"


def upgrade(cursor: sqlite3.Cursor) -> None:
    # Non-secret configuration only; passwords belong strictly in Windows Credential Manager.
    cursor.execute("""
    CREATE TABLE IF NOT EXISTS email_notifier_config (
        id INTEGER PRIMARY KEY CHECK(id = 1),
        enabled INTEGER NOT NULL DEFAULT 0 CHECK(enabled IN (0, 1)),
        provider_preset TEXT NOT NULL DEFAULT 'gmail_app_password',
        imap_host TEXT NOT NULL DEFAULT 'imap.gmail.com',
        imap_port INTEGER NOT NULL DEFAULT 993,
        username TEXT NOT NULL DEFAULT '',
        webmail_base_url TEXT NOT NULL DEFAULT 'https://mail.google.com/mail/u/0/#search/',
        company_domains_json TEXT NOT NULL DEFAULT '[]',
        payment_keywords_json TEXT NOT NULL DEFAULT '[]',
        last_sync_at TIMESTAMP,
        last_error TEXT NOT NULL DEFAULT '',
        updated_at TIMESTAMP DEFAULT CURRENT_TIMESTAMP
    );
    """)

    cursor.execute("""
    INSERT OR IGNORE INTO email_notifier_config
        (id, enabled, provider_preset, imap_host, imap_port, webmail_base_url)
    VALUES
        (1, 0, 'gmail_app_password', 'imap.gmail.com', 993, 'https://mail.google.com/mail/u/0/#search/');
    """)

    # Stores ONLY sender, subject, category, safe link, and timestamp (never email body or secrets).
    cursor.execute("""
    CREATE TABLE IF NOT EXISTS email_notifications (
        id TEXT PRIMARY KEY,
        dedupe_key TEXT NOT NULL UNIQUE,
        sender TEXT NOT NULL,
        subject TEXT NOT NULL,
        category TEXT NOT NULL CHECK(category IN ('payment', 'company', 'other')),
        message_link TEXT NOT NULL,
        input_source TEXT NOT NULL DEFAULT 'email_untrusted' CHECK(input_source = 'email_untrusted'),
        notified INTEGER NOT NULL DEFAULT 0 CHECK(notified IN (0, 1)),
        seen INTEGER NOT NULL DEFAULT 0 CHECK(seen IN (0, 1)),
        received_at TEXT NOT NULL DEFAULT '',
        created_at TIMESTAMP DEFAULT CURRENT_TIMESTAMP
    );
    """)

    cursor.execute(
        "CREATE INDEX IF NOT EXISTS idx_email_notifications_created "
        "ON email_notifications(created_at DESC);"
    )
    cursor.execute(
        "CREATE INDEX IF NOT EXISTS idx_email_notifications_category_seen "
        "ON email_notifications(category, seen);"
    )
