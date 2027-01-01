use crate::error::{RelayError, Result};
use crate::models::{
    Account, AccountWithStats, AttachmentMeta, Draft, EmailRule, Folder, FolderRole, InboxSummary,
    MailboxStats, MessageDetail, MessageFilter, MessageSummary, ProviderKind, RuleMatchMode,
    SaveDraftInput, SearchRequest,
};
use crate::providers::folder_sort_rank;
use chrono::Utc;
use rusqlite::{params, params_from_iter, types::Value, Connection, OptionalExtension};
use std::path::Path;
use std::str::FromStr;
use std::sync::{Arc, Mutex};
use uuid::Uuid;

#[derive(Clone)]
pub struct Database {
    conn: Arc<Mutex<Connection>>,
}

#[derive(Debug, Clone)]
pub struct UpsertMessageInput {
    pub account_id: String,
    pub folder_id: String,
    pub uid: u32,
    pub message_id_header: Option<String>,
    pub thread_id: String,
    pub in_reply_to: Option<String>,
    pub references_header: Option<String>,
    pub subject: String,
    pub from_name: String,
    pub from_email: String,
    pub to_addrs: Vec<String>,
    pub cc_addrs: Vec<String>,
    pub reply_to: Option<String>,
    pub date_ts: i64,
    pub date_iso: String,
    pub snippet: String,
    pub body_text: String,
    pub body_html: Option<String>,
    pub is_read: bool,
    pub is_starred: bool,
    pub is_answered: bool,
    pub size_bytes: u64,
    pub attachments: Vec<AttachmentMetaInput>,
}

#[derive(Debug, Clone)]
pub struct AttachmentMetaInput {
    pub part_index: usize,
    pub filename: String,
    pub content_type: String,
    pub size_bytes: u64,
    pub content_id: Option<String>,
    pub is_inline: bool,
}

impl Database {
    pub fn open(path: &Path) -> Result<Self> {
        let conn = Connection::open(path)?;
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             PRAGMA foreign_keys = ON;
             PRAGMA busy_timeout = 5000;",
        )?;
        let db = Self {
            conn: Arc::new(Mutex::new(conn)),
        };
        db.migrate()?;
        Ok(db)
    }

    pub fn open_in_memory() -> Result<Self> {
        let conn = Connection::open_in_memory()?;
        conn.execute_batch(
            "PRAGMA foreign_keys = ON;
             PRAGMA busy_timeout = 5000;",
        )?;
        let db = Self {
            conn: Arc::new(Mutex::new(conn)),
        };
        db.migrate()?;
        Ok(db)
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Connection> {
        self.conn.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn migrate(&self) -> Result<()> {
        let conn = self.lock();
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS accounts (
                id TEXT PRIMARY KEY,
                email TEXT NOT NULL UNIQUE,
                display_name TEXT NOT NULL,
                provider TEXT NOT NULL,
                auth_method TEXT NOT NULL,
                imap_host TEXT NOT NULL,
                imap_port INTEGER NOT NULL,
                smtp_host TEXT NOT NULL,
                smtp_port INTEGER NOT NULL,
                smtp_use_ssl INTEGER NOT NULL DEFAULT 1,
                auto_saves_sent INTEGER NOT NULL DEFAULT 1,
                oauth_client_id TEXT,
                last_synced_at TEXT,
                last_sync_error TEXT,
                created_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS folders (
                id TEXT PRIMARY KEY,
                account_id TEXT NOT NULL,
                remote_name TEXT NOT NULL,
                display_name TEXT NOT NULL,
                role TEXT NOT NULL,
                delimiter TEXT NOT NULL DEFAULT '/',
                uid_validity INTEGER,
                last_synced_uid INTEGER NOT NULL DEFAULT 0,
                unread_count INTEGER NOT NULL DEFAULT 0,
                UNIQUE(account_id, remote_name),
                FOREIGN KEY(account_id) REFERENCES accounts(id) ON DELETE CASCADE
            );

            CREATE TABLE IF NOT EXISTS messages (
                id TEXT PRIMARY KEY,
                account_id TEXT NOT NULL,
                folder_id TEXT NOT NULL,
                uid INTEGER NOT NULL,
                message_id_header TEXT,
                thread_id TEXT NOT NULL,
                in_reply_to TEXT,
                references_header TEXT,
                subject TEXT NOT NULL DEFAULT '',
                from_name TEXT NOT NULL DEFAULT '',
                from_email TEXT NOT NULL DEFAULT '',
                to_addrs TEXT NOT NULL DEFAULT '[]',
                cc_addrs TEXT NOT NULL DEFAULT '[]',
                reply_to TEXT,
                date_ts INTEGER NOT NULL DEFAULT 0,
                date_iso TEXT NOT NULL DEFAULT '',
                snippet TEXT NOT NULL DEFAULT '',
                body_text TEXT NOT NULL DEFAULT '',
                body_html TEXT,
                is_read INTEGER NOT NULL DEFAULT 0,
                is_starred INTEGER NOT NULL DEFAULT 0,
                is_answered INTEGER NOT NULL DEFAULT 0,
                has_attachments INTEGER NOT NULL DEFAULT 0,
                size_bytes INTEGER NOT NULL DEFAULT 0,
                UNIQUE(folder_id, uid),
                FOREIGN KEY(account_id) REFERENCES accounts(id) ON DELETE CASCADE,
                FOREIGN KEY(folder_id) REFERENCES folders(id) ON DELETE CASCADE
            );

            CREATE TABLE IF NOT EXISTS attachments (
                id TEXT PRIMARY KEY,
                message_id TEXT NOT NULL,
                part_index INTEGER NOT NULL,
                filename TEXT NOT NULL,
                content_type TEXT NOT NULL,
                size_bytes INTEGER NOT NULL DEFAULT 0,
                content_id TEXT,
                is_inline INTEGER NOT NULL DEFAULT 0,
                FOREIGN KEY(message_id) REFERENCES messages(id) ON DELETE CASCADE
            );

            CREATE TABLE IF NOT EXISTS drafts (
                id TEXT PRIMARY KEY,
                account_id TEXT NOT NULL,
                to_addrs TEXT NOT NULL DEFAULT '[]',
                cc_addrs TEXT NOT NULL DEFAULT '[]',
                bcc_addrs TEXT NOT NULL DEFAULT '[]',
                subject TEXT NOT NULL DEFAULT '',
                body_text TEXT NOT NULL DEFAULT '',
                in_reply_to TEXT,
                references_header TEXT,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL,
                FOREIGN KEY(account_id) REFERENCES accounts(id) ON DELETE CASCADE
            );

            CREATE TABLE IF NOT EXISTS rules (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                account_id TEXT,
                enabled INTEGER NOT NULL DEFAULT 1,
                priority INTEGER NOT NULL DEFAULT 100,
                stop_processing INTEGER NOT NULL DEFAULT 0,
                match_mode TEXT NOT NULL DEFAULT 'all',
                conditions_json TEXT NOT NULL,
                actions_json TEXT NOT NULL,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL,
                FOREIGN KEY(account_id) REFERENCES accounts(id) ON DELETE CASCADE
            );

            CREATE INDEX IF NOT EXISTS idx_rules_priority ON rules(priority ASC, created_at ASC);

            CREATE INDEX IF NOT EXISTS idx_messages_account_date ON messages(account_id, date_ts DESC);
            CREATE INDEX IF NOT EXISTS idx_messages_folder_date ON messages(folder_id, date_ts DESC);
            CREATE INDEX IF NOT EXISTS idx_messages_thread ON messages(thread_id, date_ts ASC);
            CREATE INDEX IF NOT EXISTS idx_messages_unread ON messages(is_read, date_ts DESC);
            CREATE INDEX IF NOT EXISTS idx_messages_starred ON messages(is_starred, date_ts DESC);
            CREATE INDEX IF NOT EXISTS idx_messages_header ON messages(account_id, message_id_header);
            CREATE INDEX IF NOT EXISTS idx_attachments_message ON attachments(message_id);

            CREATE VIRTUAL TABLE IF NOT EXISTS messages_fts USING fts5(
                subject,
                from_name,
                from_email,
                to_addrs,
                body_text,
                content='messages',
                content_rowid='rowid',
                tokenize='unicode61 remove_diacritics 2'
            );

            CREATE TRIGGER IF NOT EXISTS messages_ai AFTER INSERT ON messages BEGIN
                INSERT INTO messages_fts(rowid, subject, from_name, from_email, to_addrs, body_text)
                VALUES (new.rowid, new.subject, new.from_name, new.from_email, new.to_addrs, new.body_text);
            END;

            CREATE TRIGGER IF NOT EXISTS messages_ad AFTER DELETE ON messages BEGIN
                INSERT INTO messages_fts(messages_fts, rowid, subject, from_name, from_email, to_addrs, body_text)
                VALUES ('delete', old.rowid, old.subject, old.from_name, old.from_email, old.to_addrs, old.body_text);
            END;

            CREATE TRIGGER IF NOT EXISTS messages_au AFTER UPDATE ON messages BEGIN
                INSERT INTO messages_fts(messages_fts, rowid, subject, from_name, from_email, to_addrs, body_text)
                VALUES ('delete', old.rowid, old.subject, old.from_name, old.from_email, old.to_addrs, old.body_text);
                INSERT INTO messages_fts(rowid, subject, from_name, from_email, to_addrs, body_text)
                VALUES (new.rowid, new.subject, new.from_name, new.from_email, new.to_addrs, new.body_text);
            END;",
        )?;
        Ok(())
    }

    // ---------------------------------------------------------------------
    // Accounts
    // ---------------------------------------------------------------------

    pub fn insert_account(&self, account: &Account) -> Result<()> {
        let conn = self.lock();
        conn.execute(
            "INSERT INTO accounts (
                id, email, display_name, provider, auth_method,
                imap_host, imap_port, smtp_host, smtp_port, smtp_use_ssl,
                auto_saves_sent, oauth_client_id, last_synced_at, last_sync_error, created_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)",
            params![
                account.id,
                account.email,
                account.display_name,
                account.provider.to_string(),
                account.auth_method.to_string(),
                account.imap_host,
                account.imap_port as i64,
                account.smtp_host,
                account.smtp_port as i64,
                if account.smtp_use_ssl { 1 } else { 0 },
                if account.auto_saves_sent { 1 } else { 0 },
                account.oauth_client_id,
                account.last_synced_at,
                account.last_sync_error,
                account.created_at,
            ],
        )?;
        Ok(())
    }

    pub fn list_accounts(&self) -> Result<Vec<Account>> {
        let conn = self.lock();
        let mut stmt = conn.prepare(
            "SELECT id, email, display_name, provider, auth_method,
                    imap_host, imap_port, smtp_host, smtp_port, smtp_use_ssl,
                    auto_saves_sent, oauth_client_id, last_synced_at, last_sync_error, created_at
             FROM accounts
             ORDER BY created_at ASC",
        )?;
        let rows = stmt.query_map([], row_to_account)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn get_account(&self, id: &str) -> Result<Option<Account>> {
        let conn = self.lock();
        let account = conn
            .query_row(
                "SELECT id, email, display_name, provider, auth_method,
                        imap_host, imap_port, smtp_host, smtp_port, smtp_use_ssl,
                        auto_saves_sent, oauth_client_id, last_synced_at, last_sync_error, created_at
                 FROM accounts WHERE id = ?1",
                params![id],
                row_to_account,
            )
            .optional()?;
        Ok(account)
    }

    pub fn get_account_by_email_or_id(&self, selector: &str) -> Result<Option<Account>> {
        let conn = self.lock();
        let trimmed = selector.trim();
        let account = conn
            .query_row(
                "SELECT id, email, display_name, provider, auth_method,
                        imap_host, imap_port, smtp_host, smtp_port, smtp_use_ssl,
                        auto_saves_sent, oauth_client_id, last_synced_at, last_sync_error, created_at
                 FROM accounts
                 WHERE id = ?1 OR lower(email) = lower(?1)
                 LIMIT 1",
                params![trimmed],
                row_to_account,
            )
            .optional()?;
        Ok(account)
    }

    pub fn update_account_sync_status(
        &self,
        account_id: &str,
        synced_at: Option<&str>,
        error: Option<&str>,
    ) -> Result<()> {
        let conn = self.lock();
        if let Some(ts) = synced_at {
            conn.execute(
                "UPDATE accounts SET last_synced_at = ?1, last_sync_error = ?2 WHERE id = ?3",
                params![ts, error, account_id],
            )?;
        } else {
            conn.execute(
                "UPDATE accounts SET last_sync_error = ?1 WHERE id = ?2",
                params![error, account_id],
            )?;
        }
        Ok(())
    }

    pub fn delete_account(&self, account_id: &str) -> Result<bool> {
        let conn = self.lock();
        let changed = conn.execute("DELETE FROM accounts WHERE id = ?1", params![account_id])?;
        Ok(changed > 0)
    }

    pub fn list_accounts_with_stats(&self) -> Result<Vec<AccountWithStats>> {
        let accounts = self.list_accounts()?;
        let conn = self.lock();
        let mut out = Vec::with_capacity(accounts.len());
        for account in accounts {
            let unread_count: u64 = conn.query_row(
                "SELECT COUNT(*) FROM messages m
                 JOIN folders f ON f.id = m.folder_id
                 WHERE m.account_id = ?1 AND f.role = 'inbox' AND m.is_read = 0",
                params![account.id],
                |r| r.get::<_, i64>(0),
            )? as u64;
            let total_messages: u64 = conn.query_row(
                "SELECT COUNT(*) FROM messages WHERE account_id = ?1",
                params![account.id],
                |r| r.get::<_, i64>(0),
            )? as u64;
            let folder_count: u64 = conn.query_row(
                "SELECT COUNT(*) FROM folders WHERE account_id = ?1",
                params![account.id],
                |r| r.get::<_, i64>(0),
            )? as u64;
            out.push(AccountWithStats {
                account,
                unread_count,
                total_messages,
                folder_count,
            });
        }
        Ok(out)
    }

    // ---------------------------------------------------------------------
    // Folders
    // ---------------------------------------------------------------------

    pub fn upsert_folder(
        &self,
        account_id: &str,
        remote_name: &str,
        display_name: &str,
        role: FolderRole,
        delimiter: &str,
    ) -> Result<Folder> {
        let conn = self.lock();
        let existing_id: Option<String> = conn
            .query_row(
                "SELECT id FROM folders WHERE account_id = ?1 AND remote_name = ?2",
                params![account_id, remote_name],
                |r| r.get(0),
            )
            .optional()?;

        let id = existing_id.unwrap_or_else(|| Uuid::new_v4().to_string());
        conn.execute(
            "INSERT INTO folders (id, account_id, remote_name, display_name, role, delimiter)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(account_id, remote_name) DO UPDATE SET
                display_name = excluded.display_name,
                role = excluded.role,
                delimiter = excluded.delimiter",
            params![id, account_id, remote_name, display_name, role.to_string(), delimiter],
        )?;

        let folder = conn.query_row(
            "SELECT id, account_id, remote_name, display_name, role, delimiter, uid_validity, last_synced_uid, unread_count
             FROM folders WHERE id = ?1",
            params![id],
            row_to_folder,
        )?;
        Ok(folder)
    }

    pub fn list_folders(&self, account_id: Option<&str>) -> Result<Vec<Folder>> {
        let conn = self.lock();
        let mut folders = Vec::new();
        if let Some(aid) = account_id {
            let mut stmt = conn.prepare(
                "SELECT id, account_id, remote_name, display_name, role, delimiter, uid_validity, last_synced_uid, unread_count
                 FROM folders WHERE account_id = ?1",
            )?;
            for row in stmt.query_map(params![aid], row_to_folder)? {
                folders.push(row?);
            }
        } else {
            let mut stmt = conn.prepare(
                "SELECT id, account_id, remote_name, display_name, role, delimiter, uid_validity, last_synced_uid, unread_count
                 FROM folders",
            )?;
            for row in stmt.query_map([], row_to_folder)? {
                folders.push(row?);
            }
        }
        folders.sort_by(|a, b| {
            folder_sort_rank(a.role)
                .cmp(&folder_sort_rank(b.role))
                .then_with(|| a.display_name.to_lowercase().cmp(&b.display_name.to_lowercase()))
        });
        Ok(folders)
    }

    pub fn get_folder(&self, folder_id: &str) -> Result<Option<Folder>> {
        let conn = self.lock();
        let folder = conn
            .query_row(
                "SELECT id, account_id, remote_name, display_name, role, delimiter, uid_validity, last_synced_uid, unread_count
                 FROM folders WHERE id = ?1",
                params![folder_id],
                row_to_folder,
            )
            .optional()?;
        Ok(folder)
    }

    pub fn find_folder_by_role(
        &self,
        account_id: &str,
        role: FolderRole,
    ) -> Result<Option<Folder>> {
        let conn = self.lock();
        let folder = conn
            .query_row(
                "SELECT id, account_id, remote_name, display_name, role, delimiter, uid_validity, last_synced_uid, unread_count
                 FROM folders WHERE account_id = ?1 AND role = ?2
                 LIMIT 1",
                params![account_id, role.to_string()],
                row_to_folder,
            )
            .optional()?;
        Ok(folder)
    }

    pub fn find_folder_by_selector(
        &self,
        account_id: &str,
        selector: &str,
    ) -> Result<Option<Folder>> {
        let conn = self.lock();
        let trimmed = selector.trim();
        let folder = conn
            .query_row(
                "SELECT id, account_id, remote_name, display_name, role, delimiter, uid_validity, last_synced_uid, unread_count
                 FROM folders
                 WHERE account_id = ?1
                   AND (id = ?2 OR lower(remote_name) = lower(?2) OR lower(display_name) = lower(?2) OR lower(role) = lower(?2))
                 LIMIT 1",
                params![account_id, trimmed],
                row_to_folder,
            )
            .optional()?;
        Ok(folder)
    }

    pub fn update_folder_sync_cursor(
        &self,
        folder_id: &str,
        uid_validity: Option<u32>,
        last_synced_uid: u32,
    ) -> Result<()> {
        let conn = self.lock();
        conn.execute(
            "UPDATE folders SET uid_validity = ?1, last_synced_uid = ?2 WHERE id = ?3",
            params![uid_validity.map(|v| v as i64), last_synced_uid as i64, folder_id],
        )?;
        Ok(())
    }

    /// Record which UID numbering the cached UIDs belong to, leaving the sync cursor alone.
    pub fn set_folder_uid_validity(&self, folder_id: &str, uid_validity: u32) -> Result<()> {
        let conn = self.lock();
        conn.execute(
            "UPDATE folders SET uid_validity = ?1 WHERE id = ?2",
            params![uid_validity as i64, folder_id],
        )?;
        Ok(())
    }

    pub fn recompute_folder_unread_count(&self, folder_id: &str) -> Result<u64> {
        let conn = self.lock();
        let count: i64 = conn.query_row(
            "SELECT COUNT(*) FROM messages WHERE folder_id = ?1 AND is_read = 0",
            params![folder_id],
            |r| r.get(0),
        )?;
        conn.execute(
            "UPDATE folders SET unread_count = ?1 WHERE id = ?2",
            params![count, folder_id],
        )?;
        Ok(count as u64)
    }

    pub fn rename_folder_local(
        &self,
        folder_id: &str,
        new_remote_name: &str,
        new_display_name: &str,
        new_role: FolderRole,
    ) -> Result<Folder> {
        let conn = self.lock();
        conn.execute(
            "UPDATE folders SET remote_name = ?1, display_name = ?2, role = ?3 WHERE id = ?4",
            params![new_remote_name, new_display_name, new_role.to_string(), folder_id],
        )?;
        let folder = conn.query_row(
            "SELECT id, account_id, remote_name, display_name, role, delimiter, uid_validity, last_synced_uid, unread_count
             FROM folders WHERE id = ?1",
            params![folder_id],
            row_to_folder,
        )?;
        Ok(folder)
    }

    pub fn delete_folder_local(&self, folder_id: &str) -> Result<bool> {
        let conn = self.lock();
        let changed = conn.execute("DELETE FROM folders WHERE id = ?1", params![folder_id])?;
        Ok(changed > 0)
    }

    pub fn delete_empty_folder_by_remote_name(
        &self,
        account_id: &str,
        remote_name: &str,
    ) -> Result<bool> {
        let conn = self.lock();
        let changed = conn.execute(
            "DELETE FROM folders
             WHERE account_id = ?1
               AND remote_name = ?2
               AND role = 'custom'
               AND NOT EXISTS (SELECT 1 FROM messages WHERE folder_id = folders.id)",
            params![account_id, remote_name],
        )?;
        Ok(changed > 0)
    }

    pub fn prune_missing_empty_custom_folders(
        &self,
        account_id: &str,
        valid_remote_names: &[String],
    ) -> Result<usize> {
        if valid_remote_names.is_empty() {
            return Ok(0);
        }
        let valid: std::collections::HashSet<&str> =
            valid_remote_names.iter().map(String::as_str).collect();
        let conn = self.lock();
        let mut stmt = conn.prepare(
            "SELECT id, remote_name FROM folders
             WHERE account_id = ?1
               AND role = 'custom'
               AND NOT EXISTS (SELECT 1 FROM messages WHERE folder_id = folders.id)",
        )?;
        let rows = stmt.query_map(params![account_id], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })?;
        let mut to_delete = Vec::new();
        for row in rows {
            let (id, remote_name) = row?;
            if !valid.contains(remote_name.as_str()) {
                to_delete.push(id);
            }
        }
        drop(stmt);
        let mut deleted = 0usize;
        for id in to_delete {
            deleted += conn.execute("DELETE FROM folders WHERE id = ?1", params![id])?;
        }
        Ok(deleted)
    }

    pub fn clear_folder_messages(&self, folder_id: &str) -> Result<()> {
        let conn = self.lock();
        conn.execute("DELETE FROM messages WHERE folder_id = ?1", params![folder_id])?;
        conn.execute(
            "UPDATE folders SET last_synced_uid = 0, unread_count = 0 WHERE id = ?1",
            params![folder_id],
        )?;
        Ok(())
    }

    pub fn retain_folder_uids(&self, folder_id: &str, valid_uids: &[u32]) -> Result<usize> {
        let conn = self.lock();
        if valid_uids.is_empty() {
            return Ok(conn.execute("DELETE FROM messages WHERE folder_id = ?1", params![folder_id])?);
        }
        let valid: std::collections::HashSet<i64> = valid_uids.iter().map(|&u| u as i64).collect();
        let mut stmt = conn.prepare("SELECT id, uid FROM messages WHERE folder_id = ?1")?;
        let rows = stmt.query_map(params![folder_id], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
        })?;
        let mut to_delete = Vec::new();
        for row in rows {
            let (id, uid) = row?;
            if !valid.contains(&uid) {
                to_delete.push(id);
            }
        }
        drop(stmt);
        let mut deleted = 0usize;
        for id in to_delete {
            deleted += conn.execute("DELETE FROM messages WHERE id = ?1", params![id])?;
        }
        Ok(deleted)
    }

    // ---------------------------------------------------------------------
    // Messages
    // ---------------------------------------------------------------------

    pub fn upsert_message_with_attachments(&self, input: &UpsertMessageInput) -> Result<String> {
        let mut conn = self.lock();
        let tx = conn.transaction()?;

        let existing_id: Option<String> = tx
            .query_row(
                "SELECT id FROM messages WHERE folder_id = ?1 AND uid = ?2",
                params![input.folder_id, input.uid as i64],
                |r| r.get(0),
            )
            .optional()?;

        let message_id = existing_id.unwrap_or_else(|| Uuid::new_v4().to_string());
        let to_json = serde_json::to_string(&input.to_addrs)?;
        let cc_json = serde_json::to_string(&input.cc_addrs)?;
        let has_attachments = input
            .attachments
            .iter()
            .any(|a| !a.is_inline)
            || !input.attachments.is_empty();

        tx.execute(
            "INSERT INTO messages (
                id, account_id, folder_id, uid, message_id_header, thread_id,
                in_reply_to, references_header, subject, from_name, from_email,
                to_addrs, cc_addrs, reply_to, date_ts, date_iso, snippet,
                body_text, body_html, is_read, is_starred, is_answered,
                has_attachments, size_bytes
            ) VALUES (
                ?1, ?2, ?3, ?4, ?5, ?6,
                ?7, ?8, ?9, ?10, ?11,
                ?12, ?13, ?14, ?15, ?16, ?17,
                ?18, ?19, ?20, ?21, ?22,
                ?23, ?24
            )
            ON CONFLICT(folder_id, uid) DO UPDATE SET
                message_id_header = excluded.message_id_header,
                thread_id = excluded.thread_id,
                in_reply_to = excluded.in_reply_to,
                references_header = excluded.references_header,
                subject = excluded.subject,
                from_name = excluded.from_name,
                from_email = excluded.from_email,
                to_addrs = excluded.to_addrs,
                cc_addrs = excluded.cc_addrs,
                reply_to = excluded.reply_to,
                date_ts = excluded.date_ts,
                date_iso = excluded.date_iso,
                snippet = excluded.snippet,
                body_text = excluded.body_text,
                body_html = excluded.body_html,
                is_read = excluded.is_read,
                is_starred = excluded.is_starred,
                is_answered = excluded.is_answered,
                has_attachments = excluded.has_attachments,
                size_bytes = excluded.size_bytes",
            params![
                message_id,
                input.account_id,
                input.folder_id,
                input.uid as i64,
                input.message_id_header,
                input.thread_id,
                input.in_reply_to,
                input.references_header,
                input.subject,
                input.from_name,
                input.from_email,
                to_json,
                cc_json,
                input.reply_to,
                input.date_ts,
                input.date_iso,
                input.snippet,
                input.body_text,
                input.body_html,
                if input.is_read { 1 } else { 0 },
                if input.is_starred { 1 } else { 0 },
                if input.is_answered { 1 } else { 0 },
                if has_attachments { 1 } else { 0 },
                input.size_bytes as i64,
            ],
        )?;

        tx.execute(
            "DELETE FROM attachments WHERE message_id = ?1",
            params![message_id],
        )?;
        for att in &input.attachments {
            tx.execute(
                "INSERT INTO attachments (id, message_id, part_index, filename, content_type, size_bytes, content_id, is_inline)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    Uuid::new_v4().to_string(),
                    message_id,
                    att.part_index as i64,
                    att.filename,
                    att.content_type,
                    att.size_bytes as i64,
                    att.content_id,
                    if att.is_inline { 1 } else { 0 },
                ],
            )?;
        }

        tx.commit()?;
        Ok(message_id)
    }

    /// Local id of the message with this server UID, if it is cached.
    pub fn find_message_by_uid(&self, folder_id: &str, uid: u32) -> Result<Option<String>> {
        let conn = self.lock();
        Ok(conn
            .query_row(
                "SELECT id FROM messages WHERE folder_id = ?1 AND uid = ?2",
                params![folder_id, uid as i64],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// Local id of a cached message with this Message-ID in any folder except All Mail.
    pub fn find_message_outside_all_mail(
        &self,
        account_id: &str,
        message_id_header: &str,
    ) -> Result<Option<String>> {
        let conn = self.lock();
        Ok(conn
            .query_row(
                "SELECT m.id FROM messages m JOIN folders f ON f.id = m.folder_id
                 WHERE m.account_id = ?1 AND m.message_id_header = ?2 AND f.role != 'all_mail'
                 LIMIT 1",
                params![account_id, message_id_header],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// Lowest known server UID cached for a folder.
    pub fn min_uid_in_folder(&self, folder_id: &str) -> Result<Option<u32>> {
        let conn = self.lock();
        let min: Option<i64> = conn.query_row(
            "SELECT MIN(uid) FROM messages WHERE folder_id = ?1 AND uid > 0",
            params![folder_id],
            |r| r.get(0),
        )?;
        Ok(min.and_then(|u| u32::try_from(u).ok()))
    }

    /// Give a locally moved message its real server UID, keeping its local id.
    /// Does nothing if the UID is already cached or no matching placeholder exists.
    pub fn adopt_pending_uid(
        &self,
        folder_id: &str,
        message_id_header: &str,
        uid: u32,
    ) -> Result<bool> {
        let conn = self.lock();
        let changed = conn.execute(
            "UPDATE OR IGNORE messages SET uid = ?3
             WHERE id = (SELECT id FROM messages
                         WHERE folder_id = ?1 AND message_id_header = ?2 AND uid < 0
                         ORDER BY uid DESC LIMIT 1)",
            params![folder_id, message_id_header, uid as i64],
        )?;
        Ok(changed > 0)
    }

    pub fn recent_uids_in_folder(&self, folder_id: &str, limit: usize) -> Result<Vec<u32>> {
        let conn = self.lock();
        let mut stmt = conn.prepare(
            "SELECT uid FROM messages WHERE folder_id = ?1 AND uid > 0 ORDER BY date_ts DESC LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![folder_id, limit as i64], |r| r.get::<_, i64>(0))?;
        let mut uids = Vec::new();
        for row in rows {
            uids.push(row? as u32);
        }
        Ok(uids)
    }

    pub fn update_flags_by_uid(
        &self,
        folder_id: &str,
        uid: u32,
        is_read: bool,
        is_starred: bool,
        is_answered: bool,
    ) -> Result<bool> {
        let conn = self.lock();
        let changed = conn.execute(
            "UPDATE messages
             SET is_read = ?1, is_starred = ?2, is_answered = ?3
             WHERE folder_id = ?4 AND uid = ?5
               AND (is_read != ?1 OR is_starred != ?2 OR is_answered != ?3)",
            params![
                if is_read { 1 } else { 0 },
                if is_starred { 1 } else { 0 },
                if is_answered { 1 } else { 0 },
                folder_id,
                uid as i64,
            ],
        )?;
        Ok(changed > 0)
    }

    pub fn list_messages(&self, filter: &MessageFilter) -> Result<Vec<MessageSummary>> {
        let conn = self.lock();
        let mut sql = String::from(
            "SELECT m.id, m.account_id, a.email, a.provider, m.folder_id, f.display_name, f.role,
                    m.uid, m.message_id_header, m.thread_id, m.subject, m.from_name, m.from_email,
                    m.to_addrs, m.date_ts, m.date_iso, m.snippet, m.is_read, m.is_starred,
                    m.is_answered, m.has_attachments, m.size_bytes
             FROM messages m
             JOIN accounts a ON a.id = m.account_id
             JOIN folders f ON f.id = m.folder_id
             WHERE 1=1",
        );
        let mut args: Vec<Value> = Vec::new();

        if let Some(ref account_id) = filter.account_id {
            sql.push_str(" AND m.account_id = ?");
            args.push(Value::Text(account_id.clone()));
        }
        if let Some(ref folder_id) = filter.folder_id {
            sql.push_str(" AND m.folder_id = ?");
            args.push(Value::Text(folder_id.clone()));
        } else if let Some(role) = filter.folder_role {
            sql.push_str(" AND f.role = ?");
            args.push(Value::Text(role.to_string()));
        } else if let Some(ref fname) = filter.folder_name {
            sql.push_str(" AND (lower(f.remote_name) = lower(?) OR lower(f.display_name) = lower(?) OR lower(f.role) = lower(?))");
            args.push(Value::Text(fname.clone()));
            args.push(Value::Text(fname.clone()));
            args.push(Value::Text(fname.clone()));
        }
        if filter.unread_only {
            sql.push_str(" AND m.is_read = 0");
        }
        if filter.starred_only {
            sql.push_str(" AND m.is_starred = 1");
        }
        if let Some(ref from_q) = filter.from {
            let trimmed = from_q.trim();
            if !trimmed.is_empty() {
                sql.push_str(" AND (lower(m.from_email) LIKE ? OR lower(m.from_name) LIKE ?)");
                let pattern = format!("%{}%", trimmed.to_lowercase());
                args.push(Value::Text(pattern.clone()));
                args.push(Value::Text(pattern));
            }
        }
        if let Some(ref since) = filter.since {
            if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(since) {
                sql.push_str(" AND m.date_ts >= ?");
                args.push(Value::Integer(dt.timestamp()));
            } else if let Ok(naive) = chrono::NaiveDate::parse_from_str(since.trim(), "%Y-%m-%d") {
                if let Some(ndt) = naive.and_hms_opt(0, 0, 0) {
                    sql.push_str(" AND m.date_ts >= ?");
                    args.push(Value::Integer(ndt.and_utc().timestamp()));
                }
            }
        }

        let limit = filter.limit.unwrap_or(50).min(500);
        let offset = filter.offset.unwrap_or(0);
        sql.push_str(" ORDER BY m.date_ts DESC LIMIT ? OFFSET ?");
        args.push(Value::Integer(limit as i64));
        args.push(Value::Integer(offset as i64));

        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(params_from_iter(args), row_to_message_summary)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn search_messages(&self, req: &SearchRequest) -> Result<Vec<MessageSummary>> {
        let trimmed = req.query.trim();
        if trimmed.is_empty() {
            return self.list_messages(&MessageFilter {
                account_id: req.account_id.clone(),
                folder_id: req.folder_id.clone(),
                folder_role: req.folder_role,
                folder_name: req.folder_name.clone(),
                unread_only: req.unread_only,
                starred_only: req.starred_only,
                limit: req.limit,
                offset: req.offset,
                ..Default::default()
            });
        }

        let mut out = self.search_local(trimmed, req)?;
        if !req.include_ids.is_empty() && req.offset.unwrap_or(0) == 0 {
            let seen: std::collections::HashSet<String> =
                out.iter().map(|m| m.id.clone()).collect();
            let extra: Vec<String> = req
                .include_ids
                .iter()
                .filter(|id| !seen.contains(*id))
                .cloned()
                .collect();
            out.extend(self.messages_by_ids(&extra, req)?);
            out.sort_by_key(|m| std::cmp::Reverse(m.date_ts));
            out.truncate(search_limit(req));
        }
        Ok(out)
    }

    fn messages_by_ids(&self, ids: &[String], req: &SearchRequest) -> Result<Vec<MessageSummary>> {
        let conn = self.lock();
        let mut out = Vec::new();
        for chunk in ids.chunks(500) {
            let mut sql = format!(
                "{SUMMARY_SELECT} FROM messages m
                 JOIN accounts a ON a.id = m.account_id
                 JOIN folders f ON f.id = m.folder_id
                 WHERE m.id IN ({})",
                vec!["?"; chunk.len()].join(",")
            );
            let mut args: Vec<Value> = chunk.iter().cloned().map(Value::Text).collect();
            push_search_filters(&mut sql, &mut args, req);
            let mut stmt = conn.prepare(&sql)?;
            let rows = stmt.query_map(params_from_iter(args), row_to_message_summary)?;
            for row in rows {
                out.push(row?);
            }
        }
        Ok(out)
    }

    fn search_local(&self, trimmed: &str, req: &SearchRequest) -> Result<Vec<MessageSummary>> {
        let fts_query = build_fts_query(trimmed);
        let conn = self.lock();
        let limit = search_limit(req);
        let offset = req.offset.unwrap_or(0);

        if !fts_query.is_empty() {
            let mut sql = format!(
                "{SUMMARY_SELECT} FROM messages_fts fts
                 JOIN messages m ON m.rowid = fts.rowid
                 JOIN accounts a ON a.id = m.account_id
                 JOIN folders f ON f.id = m.folder_id
                 WHERE messages_fts MATCH ?"
            );
            let mut args: Vec<Value> = vec![Value::Text(fts_query)];
            push_search_filters(&mut sql, &mut args, req);
            sql.push_str(" ORDER BY bm25(messages_fts), m.date_ts DESC LIMIT ? OFFSET ?");
            args.push(Value::Integer(limit as i64));
            args.push(Value::Integer(offset as i64));

            if let Ok(mut stmt) = conn.prepare(&sql) {
                if let Ok(rows) = stmt.query_map(params_from_iter(args), row_to_message_summary) {
                    let mut out = Vec::new();
                    let mut ok = true;
                    for row in rows {
                        match row {
                            Ok(item) => out.push(item),
                            Err(_) => {
                                ok = false;
                                break;
                            }
                        }
                    }
                    if ok && !out.is_empty() {
                        return Ok(out);
                    }
                }
            }
        }

        // Graceful LIKE fallback (also handles partial substrings and edge-case punctuation).
        let like_pattern = format!("%{}%", trimmed.to_lowercase());
        let mut sql = format!(
            "{SUMMARY_SELECT} FROM messages m
             JOIN accounts a ON a.id = m.account_id
             JOIN folders f ON f.id = m.folder_id
             WHERE (
                 lower(m.subject) LIKE ? OR
                 lower(m.from_name) LIKE ? OR
                 lower(m.from_email) LIKE ? OR
                 lower(m.to_addrs) LIKE ? OR
                 lower(m.body_text) LIKE ?
             )"
        );
        let mut args: Vec<Value> = vec![Value::Text(like_pattern); 5];
        push_search_filters(&mut sql, &mut args, req);
        sql.push_str(" ORDER BY m.date_ts DESC LIMIT ? OFFSET ?");
        args.push(Value::Integer(limit as i64));
        args.push(Value::Integer(offset as i64));

        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(params_from_iter(args), row_to_message_summary)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn get_message_detail(&self, message_id: &str) -> Result<Option<MessageDetail>> {
        let conn = self.lock();
        let detail = conn
            .query_row(
                "SELECT m.id, m.account_id, a.email, a.provider, m.folder_id, f.display_name, f.role,
                        m.uid, m.message_id_header, m.thread_id, m.subject, m.from_name, m.from_email,
                        m.to_addrs, m.date_ts, m.date_iso, m.snippet, m.is_read, m.is_starred,
                        m.is_answered, m.has_attachments, m.size_bytes,
                        m.cc_addrs, m.reply_to, m.in_reply_to, m.references_header,
                        m.body_text, m.body_html
                 FROM messages m
                 JOIN accounts a ON a.id = m.account_id
                 JOIN folders f ON f.id = m.folder_id
                 WHERE m.id = ?1",
                params![message_id],
                |row| {
                    let summary = row_to_message_summary(row)?;
                    let cc_json: String = row.get(22)?;
                    let cc_addrs: Vec<String> = serde_json::from_str(&cc_json).unwrap_or_default();
                    Ok(MessageDetail {
                        summary,
                        cc_addrs,
                        reply_to: row.get(23)?,
                        in_reply_to: row.get(24)?,
                        references_header: row.get(25)?,
                        body_text: row.get(26)?,
                        body_html: row.get(27)?,
                        attachments: Vec::new(),
                    })
                },
            )
            .optional()?;

        if let Some(mut msg) = detail {
            let mut stmt = conn.prepare(
                "SELECT id, message_id, part_index, filename, content_type, size_bytes, content_id, is_inline
                 FROM attachments WHERE message_id = ?1 ORDER BY part_index ASC",
            )?;
            let rows = stmt.query_map(params![msg.summary.id], |r| {
                Ok(AttachmentMeta {
                    id: r.get(0)?,
                    message_id: r.get(1)?,
                    part_index: r.get::<_, i64>(2)? as usize,
                    filename: r.get(3)?,
                    content_type: r.get(4)?,
                    size_bytes: r.get::<_, i64>(5)? as u64,
                    content_id: r.get(6)?,
                    is_inline: r.get::<_, i64>(7)? != 0,
                })
            })?;
            for row in rows {
                msg.attachments.push(row?);
            }
            return Ok(Some(msg));
        }

        Ok(None)
    }

    pub fn get_thread_messages(&self, message_id: &str) -> Result<Vec<MessageDetail>> {
        let seed = self
            .get_message_detail(message_id)?
            .ok_or_else(|| RelayError::NotFound(format!("Message '{message_id}' not found")))?;
        let ids: Vec<String> = {
            let conn = self.lock();
            let mut stmt = conn.prepare(&format!(
                "SELECT m.id FROM messages m JOIN folders f ON f.id = m.folder_id
                 WHERE m.thread_id = ?1 AND m.account_id = ?2
                   AND (m.id = ?3 OR (1=1 {HIDE_ALL_MAIL_COPIES}))
                 ORDER BY m.date_ts ASC"
            ))?;
            let rows = stmt.query_map(
                params![seed.summary.thread_id, seed.summary.account_id, message_id],
                |r| r.get::<_, String>(0),
            )?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row?);
            }
            out
        };

        let mut details = Vec::with_capacity(ids.len());
        for id in ids {
            if let Some(detail) = self.get_message_detail(&id)? {
                details.push(detail);
            }
        }
        Ok(details)
    }

    pub fn update_message_flags(
        &self,
        message_id: &str,
        is_read: Option<bool>,
        is_starred: Option<bool>,
    ) -> Result<Option<String>> {
        let folder_id: Option<String> = {
            let conn = self.lock();
            let row: Option<(String, i64, i64)> = conn
                .query_row(
                    "SELECT folder_id, is_read, is_starred FROM messages WHERE id = ?1",
                    params![message_id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .optional()?;
            if let Some((fid, cur_read, cur_star)) = row {
                let next_read = is_read.map(|b| if b { 1 } else { 0 }).unwrap_or(cur_read);
                let next_star = is_starred.map(|b| if b { 1 } else { 0 }).unwrap_or(cur_star);
                conn.execute(
                    "UPDATE messages SET is_read = ?1, is_starred = ?2 WHERE id = ?3",
                    params![next_read, next_star, message_id],
                )?;
                Some(fid)
            } else {
                None
            }
        };
        if let Some(ref fid) = folder_id {
            self.recompute_folder_unread_count(fid)?;
        }
        Ok(folder_id)
    }

    pub fn delete_message_local(&self, message_id: &str) -> Result<Option<String>> {
        let folder_id: Option<String> = {
            let conn = self.lock();
            let fid: Option<String> = conn
                .query_row(
                    "SELECT folder_id FROM messages WHERE id = ?1",
                    params![message_id],
                    |r| r.get(0),
                )
                .optional()?;
            if fid.is_some() {
                conn.execute("DELETE FROM messages WHERE id = ?1", params![message_id])?;
            }
            fid
        };
        if let Some(ref fid) = folder_id {
            self.recompute_folder_unread_count(fid)?;
        }
        Ok(folder_id)
    }

    pub fn move_message_local(&self, message_id: &str, dest_folder_id: &str) -> Result<()> {
        let source_folder_id: Option<String> = {
            let conn = self.lock();
            let fid: Option<String> = conn
                .query_row(
                    "SELECT folder_id FROM messages WHERE id = ?1",
                    params![message_id],
                    |r| r.get(0),
                )
                .optional()?;
            if fid.as_deref() == Some(dest_folder_id) {
                return Ok(());
            }
            if fid.is_some() {
                // The server assigns the destination UID, so never guess one: a guess can belong to a
                // different email. A negative placeholder keeps the instant UI move and reads back as
                // UID 0 ("unknown") until a sync or Message-ID lookup supplies the real one.
                let next_uid: i64 = conn.query_row(
                    "SELECT MIN(COALESCE(MIN(uid), 0), 0) - 1 FROM messages WHERE folder_id = ?1",
                    params![dest_folder_id],
                    |r| r.get(0),
                )?;
                conn.execute(
                    "UPDATE messages SET folder_id = ?1, uid = ?2 WHERE id = ?3",
                    params![dest_folder_id, next_uid, message_id],
                )?;
            }
            fid
        };
        if let Some(ref sfid) = source_folder_id {
            self.recompute_folder_unread_count(sfid)?;
        }
        self.recompute_folder_unread_count(dest_folder_id)?;
        Ok(())
    }

    // ---------------------------------------------------------------------
    // Drafts
    // ---------------------------------------------------------------------

    pub fn list_drafts(&self, account_id: Option<&str>) -> Result<Vec<Draft>> {
        let conn = self.lock();
        let mut out = Vec::new();
        if let Some(aid) = account_id {
            let mut stmt = conn.prepare(
                "SELECT id, account_id, to_addrs, cc_addrs, bcc_addrs, subject, body_text,
                        in_reply_to, references_header, created_at, updated_at
                 FROM drafts WHERE account_id = ?1 ORDER BY updated_at DESC",
            )?;
            for row in stmt.query_map(params![aid], row_to_draft)? {
                out.push(row?);
            }
        } else {
            let mut stmt = conn.prepare(
                "SELECT id, account_id, to_addrs, cc_addrs, bcc_addrs, subject, body_text,
                        in_reply_to, references_header, created_at, updated_at
                 FROM drafts ORDER BY updated_at DESC",
            )?;
            for row in stmt.query_map([], row_to_draft)? {
                out.push(row?);
            }
        }
        Ok(out)
    }

    pub fn get_draft(&self, draft_id: &str) -> Result<Option<Draft>> {
        let conn = self.lock();
        let draft = conn
            .query_row(
                "SELECT id, account_id, to_addrs, cc_addrs, bcc_addrs, subject, body_text,
                        in_reply_to, references_header, created_at, updated_at
                 FROM drafts WHERE id = ?1",
                params![draft_id],
                row_to_draft,
            )
            .optional()?;
        Ok(draft)
    }

    pub fn save_draft(&self, input: &SaveDraftInput) -> Result<Draft> {
        let now = Utc::now().to_rfc3339();
        let id = input
            .id
            .clone()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| Uuid::new_v4().to_string());
        let to_json = serde_json::to_string(&input.to_addrs)?;
        let cc_json = serde_json::to_string(&input.cc_addrs)?;
        let bcc_json = serde_json::to_string(&input.bcc_addrs)?;

        let conn = self.lock();
        conn.execute(
            "INSERT INTO drafts (
                id, account_id, to_addrs, cc_addrs, bcc_addrs, subject,
                body_text, in_reply_to, references_header, created_at, updated_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?10)
            ON CONFLICT(id) DO UPDATE SET
                account_id = excluded.account_id,
                to_addrs = excluded.to_addrs,
                cc_addrs = excluded.cc_addrs,
                bcc_addrs = excluded.bcc_addrs,
                subject = excluded.subject,
                body_text = excluded.body_text,
                in_reply_to = excluded.in_reply_to,
                references_header = excluded.references_header,
                updated_at = excluded.updated_at",
            params![
                id,
                input.account_id,
                to_json,
                cc_json,
                bcc_json,
                input.subject,
                input.body_text,
                input.in_reply_to,
                input.references_header,
                now,
            ],
        )?;
        let draft = conn.query_row(
            "SELECT id, account_id, to_addrs, cc_addrs, bcc_addrs, subject, body_text,
                    in_reply_to, references_header, created_at, updated_at
             FROM drafts WHERE id = ?1",
            params![id],
            row_to_draft,
        )?;
        Ok(draft)
    }

    pub fn delete_draft(&self, draft_id: &str) -> Result<bool> {
        let conn = self.lock();
        let changed = conn.execute("DELETE FROM drafts WHERE id = ?1", params![draft_id])?;
        Ok(changed > 0)
    }

    // ---------------------------------------------------------------------
    // Rules
    // ---------------------------------------------------------------------

    pub fn insert_rule(&self, rule: &EmailRule) -> Result<EmailRule> {
        let conn = self.lock();
        let conditions_json = serde_json::to_string(&rule.conditions)?;
        let actions_json = serde_json::to_string(&rule.actions)?;
        conn.execute(
            "INSERT INTO rules (
                id, name, account_id, enabled, priority, stop_processing,
                match_mode, conditions_json, actions_json, created_at, updated_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            params![
                rule.id,
                rule.name,
                rule.account_id,
                if rule.enabled { 1 } else { 0 },
                rule.priority,
                if rule.stop_processing { 1 } else { 0 },
                rule.match_mode.to_string(),
                conditions_json,
                actions_json,
                rule.created_at,
                rule.updated_at,
            ],
        )?;
        Ok(rule.clone())
    }

    pub fn list_rules(
        &self,
        account_id: Option<&str>,
        include_global: bool,
    ) -> Result<Vec<EmailRule>> {
        let conn = self.lock();
        let mut out = Vec::new();
        if let Some(aid) = account_id {
            if include_global {
                let mut stmt = conn.prepare(
                    "SELECT id, name, account_id, enabled, priority, stop_processing,
                            match_mode, conditions_json, actions_json, created_at, updated_at
                     FROM rules
                     WHERE account_id = ?1 OR account_id IS NULL
                     ORDER BY priority ASC, created_at ASC",
                )?;
                for row in stmt.query_map(params![aid], row_to_rule)? {
                    out.push(row?);
                }
            } else {
                let mut stmt = conn.prepare(
                    "SELECT id, name, account_id, enabled, priority, stop_processing,
                            match_mode, conditions_json, actions_json, created_at, updated_at
                     FROM rules
                     WHERE account_id = ?1
                     ORDER BY priority ASC, created_at ASC",
                )?;
                for row in stmt.query_map(params![aid], row_to_rule)? {
                    out.push(row?);
                }
            }
        } else {
            let mut stmt = conn.prepare(
                "SELECT id, name, account_id, enabled, priority, stop_processing,
                        match_mode, conditions_json, actions_json, created_at, updated_at
                 FROM rules
                 ORDER BY priority ASC, created_at ASC",
            )?;
            for row in stmt.query_map([], row_to_rule)? {
                out.push(row?);
            }
        }
        Ok(out)
    }

    pub fn get_rule(&self, rule_id: &str) -> Result<Option<EmailRule>> {
        let conn = self.lock();
        let rule = conn
            .query_row(
                "SELECT id, name, account_id, enabled, priority, stop_processing,
                        match_mode, conditions_json, actions_json, created_at, updated_at
                 FROM rules WHERE id = ?1",
                params![rule_id],
                row_to_rule,
            )
            .optional()?;
        Ok(rule)
    }

    pub fn update_rule(&self, rule: &EmailRule) -> Result<EmailRule> {
        let conn = self.lock();
        let conditions_json = serde_json::to_string(&rule.conditions)?;
        let actions_json = serde_json::to_string(&rule.actions)?;
        conn.execute(
            "UPDATE rules SET
                name = ?1,
                account_id = ?2,
                enabled = ?3,
                priority = ?4,
                stop_processing = ?5,
                match_mode = ?6,
                conditions_json = ?7,
                actions_json = ?8,
                updated_at = ?9
             WHERE id = ?10",
            params![
                rule.name,
                rule.account_id,
                if rule.enabled { 1 } else { 0 },
                rule.priority,
                if rule.stop_processing { 1 } else { 0 },
                rule.match_mode.to_string(),
                conditions_json,
                actions_json,
                rule.updated_at,
                rule.id,
            ],
        )?;
        Ok(rule.clone())
    }

    pub fn delete_rule(&self, rule_id: &str) -> Result<bool> {
        let conn = self.lock();
        let changed = conn.execute("DELETE FROM rules WHERE id = ?1", params![rule_id])?;
        Ok(changed > 0)
    }

    // ---------------------------------------------------------------------
    // Stats & summary
    // ---------------------------------------------------------------------

    pub fn get_stats(&self) -> Result<MailboxStats> {
        let conn = self.lock();
        let total_accounts =
            conn.query_row("SELECT COUNT(*) FROM accounts", [], |r| r.get::<_, i64>(0))? as u64;
        let total_folders =
            conn.query_row("SELECT COUNT(*) FROM folders", [], |r| r.get::<_, i64>(0))? as u64;
        let total_messages =
            conn.query_row("SELECT COUNT(*) FROM messages", [], |r| r.get::<_, i64>(0))? as u64;
        let unread_messages = conn.query_row(
            "SELECT COUNT(*) FROM messages WHERE is_read = 0",
            [],
            |r| r.get::<_, i64>(0),
        )? as u64;
        let unread_inbox = conn.query_row(
            "SELECT COUNT(*) FROM messages m
             JOIN folders f ON f.id = m.folder_id
             WHERE f.role = 'inbox' AND m.is_read = 0",
            [],
            |r| r.get::<_, i64>(0),
        )? as u64;
        let starred_messages = conn.query_row(
            "SELECT COUNT(*) FROM messages WHERE is_starred = 1",
            [],
            |r| r.get::<_, i64>(0),
        )? as u64;
        let total_drafts =
            conn.query_row("SELECT COUNT(*) FROM drafts", [], |r| r.get::<_, i64>(0))? as u64;
        Ok(MailboxStats {
            total_accounts,
            total_folders,
            total_messages,
            unread_messages,
            unread_inbox,
            starred_messages,
            total_drafts,
        })
    }

    pub fn get_inbox_summary(&self, recent_limit: usize) -> Result<InboxSummary> {
        let stats = self.get_stats()?;
        let accounts = self.list_accounts_with_stats()?;
        let recent_unread = self.list_messages(&MessageFilter {
            folder_role: Some(FolderRole::Inbox),
            unread_only: true,
            limit: Some(recent_limit),
            ..Default::default()
        })?;
        Ok(InboxSummary {
            stats,
            accounts,
            recent_unread,
            generated_at: Utc::now().to_rfc3339(),
        })
    }
}

const SUMMARY_SELECT: &str =
    "SELECT m.id, m.account_id, a.email, a.provider, m.folder_id, f.display_name, f.role,
            m.uid, m.message_id_header, m.thread_id, m.subject, m.from_name, m.from_email,
            m.to_addrs, m.date_ts, m.date_iso, m.snippet, m.is_read, m.is_starred,
            m.is_answered, m.has_attachments, m.size_bytes";

/// Gmail's All Mail repeats mail from other folders; this hides the repeats.
const HIDE_ALL_MAIL_COPIES: &str = " AND NOT (f.role = 'all_mail' AND EXISTS (
    SELECT 1 FROM messages o JOIN folders fo ON fo.id = o.folder_id
    WHERE o.account_id = m.account_id AND o.message_id_header = m.message_id_header
      AND fo.role != 'all_mail'))";

fn search_limit(req: &SearchRequest) -> usize {
    req.limit.unwrap_or(25).min(500)
}

fn push_search_filters(sql: &mut String, args: &mut Vec<Value>, req: &SearchRequest) {
    if let Some(ref account_id) = req.account_id {
        sql.push_str(" AND m.account_id = ?");
        args.push(Value::Text(account_id.clone()));
    }
    if let Some(ref folder_id) = req.folder_id {
        sql.push_str(" AND m.folder_id = ?");
        args.push(Value::Text(folder_id.clone()));
    } else if let Some(role) = req.folder_role {
        sql.push_str(" AND f.role = ?");
        args.push(Value::Text(role.to_string()));
    } else if let Some(ref name) = req.folder_name {
        sql.push_str(" AND (lower(f.remote_name) = lower(?) OR lower(f.display_name) = lower(?))");
        args.push(Value::Text(name.clone()));
        args.push(Value::Text(name.clone()));
    } else {
        sql.push_str(HIDE_ALL_MAIL_COPIES);
    }
    if req.unread_only {
        sql.push_str(" AND m.is_read = 0");
    }
    if req.starred_only {
        sql.push_str(" AND m.is_starred = 1");
    }
}

/// Converts arbitrary user/agent search input into a safe SQLite FTS5 MATCH expression.
/// Quotes tokens containing punctuation (like `alice@gmail.com` or `INV-2026`) so FTS5
/// never raises syntax errors on email addresses, hyphens, colons, or unmatched quotes.
pub fn build_fts_query(raw: &str) -> String {
    let mut terms = Vec::new();
    for token in raw.split_whitespace() {
        let cleaned = token.replace('"', "");
        if cleaned.is_empty() {
            continue;
        }
        let is_plain_word = cleaned
            .chars()
            .all(|c| c.is_alphanumeric() || c == '_');
        if is_plain_word {
            let upper = cleaned.to_ascii_uppercase();
            if upper == "AND" || upper == "OR" || upper == "NOT" {
                continue;
            }
            terms.push(format!("\"{cleaned}\"*"));
        } else {
            terms.push(format!("\"{cleaned}\""));
        }
    }
    terms.join(" AND ")
}

fn row_to_account(row: &rusqlite::Row<'_>) -> rusqlite::Result<Account> {
    let provider_str: String = row.get(3)?;
    let auth_str: String = row.get(4)?;
    Ok(Account {
        id: row.get(0)?,
        email: row.get(1)?,
        display_name: row.get(2)?,
        provider: ProviderKind::from_str(&provider_str).unwrap_or(ProviderKind::Custom),
        auth_method: crate::models::AuthMethod::from_str(&auth_str)
            .unwrap_or(crate::models::AuthMethod::AppPassword),
        imap_host: row.get(5)?,
        imap_port: row.get::<_, i64>(6)? as u16,
        smtp_host: row.get(7)?,
        smtp_port: row.get::<_, i64>(8)? as u16,
        smtp_use_ssl: row.get::<_, i64>(9)? != 0,
        auto_saves_sent: row.get::<_, i64>(10)? != 0,
        oauth_client_id: row.get(11)?,
        last_synced_at: row.get(12)?,
        last_sync_error: row.get(13)?,
        created_at: row.get(14)?,
    })
}

fn row_to_folder(row: &rusqlite::Row<'_>) -> rusqlite::Result<Folder> {
    let role_str: String = row.get(4)?;
    Ok(Folder {
        id: row.get(0)?,
        account_id: row.get(1)?,
        remote_name: row.get(2)?,
        display_name: row.get(3)?,
        role: FolderRole::from_str(&role_str).unwrap_or(FolderRole::Custom),
        delimiter: row.get(5)?,
        uid_validity: row.get::<_, Option<i64>>(6)?.map(|v| v as u32),
        last_synced_uid: row.get::<_, i64>(7)? as u32,
        unread_count: row.get::<_, i64>(8)? as u64,
    })
}

fn row_to_message_summary(row: &rusqlite::Row<'_>) -> rusqlite::Result<MessageSummary> {
    let provider_str: String = row.get(3)?;
    let role_str: String = row.get(6)?;
    let to_json: String = row.get(13)?;
    let to_addrs: Vec<String> = serde_json::from_str(&to_json).unwrap_or_default();
    Ok(MessageSummary {
        id: row.get(0)?,
        account_id: row.get(1)?,
        account_email: row.get(2)?,
        account_provider: ProviderKind::from_str(&provider_str).unwrap_or(ProviderKind::Custom),
        folder_id: row.get(4)?,
        folder_name: row.get(5)?,
        folder_role: FolderRole::from_str(&role_str).unwrap_or(FolderRole::Custom),
        // Negative UIDs mark locally moved messages whose server UID is not known yet.
        uid: u32::try_from(row.get::<_, i64>(7)?).unwrap_or(0),
        message_id_header: row.get(8)?,
        thread_id: row.get(9)?,
        subject: row.get(10)?,
        from_name: row.get(11)?,
        from_email: row.get(12)?,
        to_addrs,
        date_ts: row.get(14)?,
        date_iso: row.get(15)?,
        snippet: row.get(16)?,
        is_read: row.get::<_, i64>(17)? != 0,
        is_starred: row.get::<_, i64>(18)? != 0,
        is_answered: row.get::<_, i64>(19)? != 0,
        has_attachments: row.get::<_, i64>(20)? != 0,
        size_bytes: row.get::<_, i64>(21)? as u64,
    })
}

fn row_to_draft(row: &rusqlite::Row<'_>) -> rusqlite::Result<Draft> {
    let to_json: String = row.get(2)?;
    let cc_json: String = row.get(3)?;
    let bcc_json: String = row.get(4)?;
    Ok(Draft {
        id: row.get(0)?,
        account_id: row.get(1)?,
        to_addrs: serde_json::from_str(&to_json).unwrap_or_default(),
        cc_addrs: serde_json::from_str(&cc_json).unwrap_or_default(),
        bcc_addrs: serde_json::from_str(&bcc_json).unwrap_or_default(),
        subject: row.get(5)?,
        body_text: row.get(6)?,
        in_reply_to: row.get(7)?,
        references_header: row.get(8)?,
        created_at: row.get(9)?,
        updated_at: row.get(10)?,
    })
}

fn row_to_rule(row: &rusqlite::Row<'_>) -> rusqlite::Result<EmailRule> {
    let match_mode_str: String = row.get(6)?;
    let conditions_json: String = row.get(7)?;
    let actions_json: String = row.get(8)?;
    Ok(EmailRule {
        id: row.get(0)?,
        name: row.get(1)?,
        account_id: row.get(2)?,
        enabled: row.get::<_, i64>(3)? != 0,
        priority: row.get(4)?,
        stop_processing: row.get::<_, i64>(5)? != 0,
        match_mode: RuleMatchMode::from_str(&match_mode_str).unwrap_or(RuleMatchMode::All),
        conditions: serde_json::from_str(&conditions_json).unwrap_or_default(),
        actions: serde_json::from_str(&actions_json).unwrap_or_default(),
        created_at: row.get(9)?,
        updated_at: row.get(10)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::AuthMethod;

    fn sample_account() -> Account {
        Account {
            id: "acc-1".to_string(),
            email: "me@gmail.com".to_string(),
            display_name: "Personal Gmail".to_string(),
            provider: ProviderKind::Gmail,
            auth_method: AuthMethod::AppPassword,
            imap_host: "imap.gmail.com".to_string(),
            imap_port: 993,
            smtp_host: "smtp.gmail.com".to_string(),
            smtp_port: 465,
            smtp_use_ssl: true,
            auto_saves_sent: true,
            oauth_client_id: None,
            last_synced_at: None,
            last_sync_error: None,
            created_at: "2026-12-19T12:00:00Z".to_string(),
        }
    }

    #[test]
    fn crud_fts5_threads_and_drafts() {
        let db = Database::open_in_memory().unwrap();
        let acc = sample_account();
        db.insert_account(&acc).unwrap();
        let inbox = db
            .upsert_folder(&acc.id, "INBOX", "Inbox", FolderRole::Inbox, "/")
            .unwrap();

        let msg1 = db
            .upsert_message_with_attachments(&UpsertMessageInput {
                account_id: acc.id.clone(),
                folder_id: inbox.id.clone(),
                uid: 1,
                message_id_header: Some("<m1@example.com>".to_string()),
                thread_id: "thread-inv".to_string(),
                in_reply_to: None,
                references_header: None,
                subject: "Invoice INV-2026 from Café".to_string(),
                from_name: "Alice Billing".to_string(),
                from_email: "alice@example.com".to_string(),
                to_addrs: vec!["me@gmail.com".to_string()],
                cc_addrs: vec![],
                reply_to: None,
                date_ts: 1_700_000_000,
                date_iso: "2023-11-14T22:13:20Z".to_string(),
                snippet: "Please find your invoice attached.".to_string(),
                body_text: "Please find Invoice INV-2026 for your espresso order.".to_string(),
                body_html: None,
                is_read: false,
                is_starred: false,
                is_answered: false,
                size_bytes: 512,
                attachments: vec![AttachmentMetaInput {
                    part_index: 1,
                    filename: "invoice.pdf".to_string(),
                    content_type: "application/pdf".to_string(),
                    size_bytes: 2048,
                    content_id: None,
                    is_inline: false,
                }],
            })
            .unwrap();

        db.upsert_message_with_attachments(&UpsertMessageInput {
            account_id: acc.id.clone(),
            folder_id: inbox.id.clone(),
            uid: 2,
            message_id_header: Some("<m2@example.com>".to_string()),
            thread_id: "thread-inv".to_string(),
            in_reply_to: Some("<m1@example.com>".to_string()),
            references_header: Some("<m1@example.com>".to_string()),
            subject: "Re: Invoice INV-2026 from Café".to_string(),
            from_name: "Alice Billing".to_string(),
            from_email: "alice@example.com".to_string(),
            to_addrs: vec!["me@gmail.com".to_string()],
            cc_addrs: vec![],
            reply_to: None,
            date_ts: 1_700_000_100,
            date_iso: "2023-11-14T22:15:00Z".to_string(),
            snippet: "Payment received, thanks!".to_string(),
            body_text: "Payment received, thanks!".to_string(),
            body_html: None,
            is_read: true,
            is_starred: true,
            is_answered: false,
            size_bytes: 256,
            attachments: vec![],
        })
        .unwrap();

        db.recompute_folder_unread_count(&inbox.id).unwrap();
        let stats = db.get_stats().unwrap();
        assert_eq!(stats.total_messages, 2);
        assert_eq!(stats.unread_inbox, 1);
        assert_eq!(stats.starred_messages, 1);

        // Search email address punctuation
        let res_email = db
            .search_messages(&SearchRequest {
                query: "alice@example.com".to_string(),
                account_id: None,
                folder_role: None,
                unread_only: false,
                limit: Some(10),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(res_email.len(), 2);

        // Search hyphenated term
        let res_inv = db
            .search_messages(&SearchRequest {
                query: "INV-2026".to_string(),
                account_id: None,
                folder_role: None,
                unread_only: true,
                limit: Some(10),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(res_inv.len(), 1);
        assert_eq!(res_inv[0].id, msg1);

        // Diacritic folding
        let res_cafe = db
            .search_messages(&SearchRequest {
                query: "cafe".to_string(),
                account_id: None,
                folder_role: None,
                unread_only: false,
                limit: Some(10),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(res_cafe.len(), 2);

        // Special characters don't throw FTS syntax errors
        let _ = db
            .search_messages(&SearchRequest {
                query: "\"unclosed (parens): AND OR NOT".to_string(),
                account_id: None,
                folder_role: None,
                unread_only: false,
                limit: Some(10),
                ..Default::default()
            })
            .unwrap();

        // Thread grouping
        let thread = db.get_thread_messages(&msg1).unwrap();
        assert_eq!(thread.len(), 2);

        // Detail & attachment metadata
        let detail = db.get_message_detail(&msg1).unwrap().unwrap();
        assert_eq!(detail.attachments.len(), 1);
        assert_eq!(detail.attachments[0].filename, "invoice.pdf");

        // Mark read updates unread count
        db.update_message_flags(&msg1, Some(true), None).unwrap();
        assert_eq!(db.get_stats().unwrap().unread_inbox, 0);

        // Draft CRUD
        let draft = db
            .save_draft(&SaveDraftInput {
                id: None,
                account_id: acc.id.clone(),
                to_addrs: vec!["bob@example.com".to_string()],
                cc_addrs: vec![],
                bcc_addrs: vec![],
                subject: "Draft hello".to_string(),
                body_text: "Hi Bob".to_string(),
                in_reply_to: None,
                references_header: None,
            })
            .unwrap();
        assert_eq!(db.list_drafts(None).unwrap().len(), 1);
        assert!(db.delete_draft(&draft.id).unwrap());
        assert_eq!(db.list_drafts(None).unwrap().len(), 0);
    }

    #[test]
    fn folder_rename_delete_and_rules_crud() {
        use crate::models::{RuleActions, RuleConditions};

        let db = Database::open_in_memory().unwrap();
        let acc = sample_account();
        db.insert_account(&acc).unwrap();

        let custom = db
            .upsert_folder(&acc.id, "Receipts", "Receipts", FolderRole::Custom, "/")
            .unwrap();
        let renamed = db
            .rename_folder_local(&custom.id, "Finance/Receipts", "Finance/Receipts", FolderRole::Custom)
            .unwrap();
        assert_eq!(renamed.remote_name, "Finance/Receipts");
        assert!(db.delete_folder_local(&custom.id).unwrap());
        assert!(db.get_folder(&custom.id).unwrap().is_none());

        let r1 = EmailRule {
            id: "r-low".to_string(),
            name: "Second".to_string(),
            account_id: Some(acc.id.clone()),
            enabled: true,
            priority: 200,
            stop_processing: false,
            match_mode: RuleMatchMode::All,
            conditions: RuleConditions {
                from_contains: Some("news@".to_string()),
                ..Default::default()
            },
            actions: RuleActions {
                archive: true,
                ..Default::default()
            },
            created_at: "2026-12-19T00:00:00Z".to_string(),
            updated_at: "2026-12-19T00:00:00Z".to_string(),
        };
        let r2 = EmailRule {
            id: "r-global".to_string(),
            name: "First Global".to_string(),
            account_id: None,
            enabled: true,
            priority: 50,
            stop_processing: true,
            match_mode: RuleMatchMode::Any,
            conditions: RuleConditions {
                subject_contains: Some("urgent".to_string()),
                ..Default::default()
            },
            actions: RuleActions {
                mark_starred: true,
                ..Default::default()
            },
            created_at: "2026-12-19T00:00:00Z".to_string(),
            updated_at: "2026-12-19T00:00:00Z".to_string(),
        };
        db.insert_rule(&r1).unwrap();
        db.insert_rule(&r2).unwrap();

        let listed = db.list_rules(Some(&acc.id), true).unwrap();
        assert_eq!(listed.len(), 2);
        assert_eq!(listed[0].id, "r-global");
        assert_eq!(listed[1].id, "r-low");

        let only_acc = db.list_rules(Some(&acc.id), false).unwrap();
        assert_eq!(only_acc.len(), 1);
        assert_eq!(only_acc[0].id, "r-low");

        let mut updated = db.get_rule("r-low").unwrap().unwrap();
        updated.enabled = false;
        updated.name = "Second Disabled".to_string();
        db.update_rule(&updated).unwrap();
        assert!(!db.get_rule("r-low").unwrap().unwrap().enabled);

        assert!(db.delete_rule("r-low").unwrap());
        assert!(db.get_rule("r-low").unwrap().is_none());
    }

    #[test]
    fn prunes_only_missing_empty_custom_folders() {
        let db = Database::open_in_memory().unwrap();
        let acc = sample_account();
        db.insert_account(&acc).unwrap();

        let inbox = db
            .upsert_folder(&acc.id, "INBOX", "Inbox", FolderRole::Inbox, "/")
            .unwrap();
        let ghost = db
            .upsert_folder(&acc.id, "Tech & AI", "Tech & AI", FolderRole::Custom, "/")
            .unwrap();
        let valid_custom = db
            .upsert_folder(&acc.id, "Tech &- AI", "Tech & AI", FolderRole::Custom, "/")
            .unwrap();
        let non_empty_stale = db
            .upsert_folder(&acc.id, "StaleWithMsg", "StaleWithMsg", FolderRole::Custom, "/")
            .unwrap();

        db.upsert_message_with_attachments(&UpsertMessageInput {
            account_id: acc.id.clone(),
            folder_id: non_empty_stale.id.clone(),
            uid: 1,
            message_id_header: None,
            thread_id: "t1".to_string(),
            subject: "Keep me".to_string(),
            from_name: "Alice".to_string(),
            from_email: "alice@example.com".to_string(),
            to_addrs: vec!["me@yahoo.com".to_string()],
            cc_addrs: vec![],
            reply_to: None,
            in_reply_to: None,
            references_header: None,
            date_ts: 100,
            date_iso: "2026-12-19T00:00:00Z".to_string(),
            snippet: "keep".to_string(),
            body_text: "keep".to_string(),
            body_html: None,
            is_read: false,
            is_starred: false,
            is_answered: false,
            size_bytes: 10,
            attachments: vec![],
        })
        .unwrap();

        let pruned = db
            .prune_missing_empty_custom_folders(&acc.id, &["Tech &- AI".to_string()])
            .unwrap();
        assert_eq!(pruned, 1);
        assert!(db.get_folder(&ghost.id).unwrap().is_none());
        assert!(db.get_folder(&inbox.id).unwrap().is_some());
        assert!(db.get_folder(&valid_custom.id).unwrap().is_some());
        assert!(db.get_folder(&non_empty_stale.id).unwrap().is_some());

        assert!(!db
            .delete_empty_folder_by_remote_name(&acc.id, "StaleWithMsg")
            .unwrap());
        assert!(db
            .delete_empty_folder_by_remote_name(&acc.id, "Tech &- AI")
            .unwrap());
    }

    #[test]
    fn retains_only_authoritative_folder_uids() {
        let db = Database::open_in_memory().unwrap();
        let acc = sample_account();
        db.insert_account(&acc).unwrap();
        let folder = db
            .upsert_folder(&acc.id, "News &- Entertainment", "News & Entertainment", FolderRole::Custom, "/")
            .unwrap();

        let make_msg = |uid: u32, subject: &str| UpsertMessageInput {
            account_id: acc.id.clone(),
            folder_id: folder.id.clone(),
            uid,
            message_id_header: None,
            thread_id: format!("t-{uid}"),
            subject: subject.to_string(),
            from_name: "Sender".to_string(),
            from_email: "sender@example.com".to_string(),
            to_addrs: vec!["me@yahoo.com".to_string()],
            cc_addrs: vec![],
            reply_to: None,
            in_reply_to: None,
            references_header: None,
            date_ts: uid as i64,
            date_iso: "2026-12-19T00:00:00Z".to_string(),
            snippet: subject.to_string(),
            body_text: subject.to_string(),
            body_html: None,
            is_read: false,
            is_starred: false,
            is_answered: false,
            size_bytes: 10,
            attachments: vec![],
        };

        db.upsert_message_with_attachments(&make_msg(1, "real-1")).unwrap();
        db.upsert_message_with_attachments(&make_msg(2, "phantom-2")).unwrap();
        db.upsert_message_with_attachments(&make_msg(5, "real-5")).unwrap();

        let deleted = db.retain_folder_uids(&folder.id, &[1, 5, 9]).unwrap();
        assert_eq!(deleted, 1);
        let remaining = db.recent_uids_in_folder(&folder.id, 10).unwrap();
        assert_eq!(remaining, vec![5, 1]);

        let cleared = db.retain_folder_uids(&folder.id, &[]).unwrap();
        assert_eq!(cleared, 2);
        assert!(db.recent_uids_in_folder(&folder.id, 10).unwrap().is_empty());
    }
}
