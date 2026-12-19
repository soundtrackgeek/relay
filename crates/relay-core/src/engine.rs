use crate::config::RelayPaths;
use crate::db::Database;
use crate::error::{RelayError, Result};
use crate::imap_client;
use crate::mime::extract_attachment_bytes;
use crate::models::{
    Account, AccountSyncResult, AccountWithStats, AgyStatus, AppSettings, AttachmentData,
    AuthMethod, Draft, Folder, FolderRole, InboxSummary, MailboxStats, MessageDetail,
    MessageFilter, MessageSummary, NewAccountInput, ProviderKind, SaveDraftInput, SearchRequest,
    SendEmailInput, SendEmailResult, SyncReport,
};
use crate::oauth;
use crate::providers::preset_for;
use crate::secrets::{
    oauth_client_secret_key, oauth_refresh_key, password_key, KeyringSecretStore, SecretStore,
};
use crate::smtp_client;
use chrono::Utc;
use std::path::PathBuf;
use std::sync::Arc;
use uuid::Uuid;

#[derive(Clone)]
pub struct RelayEngine {
    pub paths: RelayPaths,
    pub db: Database,
    pub secrets: Arc<dyn SecretStore>,
}

impl RelayEngine {
    pub fn open(override_dir: Option<PathBuf>) -> Result<Self> {
        let paths = RelayPaths::resolve(override_dir)?;
        let db = Database::open(&paths.db_path())?;
        let secrets = Arc::new(KeyringSecretStore);
        Ok(Self { paths, db, secrets })
    }

    pub fn open_in_memory(temp_dir: PathBuf) -> Result<Self> {
        let paths = RelayPaths::resolve(Some(temp_dir))?;
        let db = Database::open_in_memory()?;
        let secrets = Arc::new(crate::secrets::MemorySecretStore::default());
        Ok(Self { paths, db, secrets })
    }

    // ---------------------------------------------------------------------
    // Settings
    // ---------------------------------------------------------------------

    pub fn get_settings(&self) -> Result<AppSettings> {
        self.paths.load_settings()
    }

    pub fn update_settings(&self, settings: &AppSettings) -> Result<AppSettings> {
        self.paths.save_settings(settings)?;
        Ok(settings.clone())
    }

    // ---------------------------------------------------------------------
    // Accounts & secrets
    // ---------------------------------------------------------------------

    pub fn list_accounts(&self) -> Result<Vec<AccountWithStats>> {
        self.db.list_accounts_with_stats()
    }

    pub fn resolve_account(&self, selector: &str) -> Result<Account> {
        self.db
            .get_account_by_email_or_id(selector)?
            .ok_or_else(|| RelayError::NotFound(format!("Account '{selector}' not found")))
    }

    pub async fn add_account(&self, input: NewAccountInput) -> Result<Account> {
        let email = input.email.trim().to_string();
        if email.is_empty() || !email.contains('@') {
            return Err(RelayError::InvalidInput(
                "Please provide a valid email address.".to_string(),
            ));
        }

        let preset = preset_for(input.provider);
        let imap_host = input
            .imap_host
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| preset.imap_host.to_string());
        let smtp_host = input
            .smtp_host
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| preset.smtp_host.to_string());

        if imap_host.trim().is_empty() || smtp_host.trim().is_empty() {
            return Err(RelayError::InvalidInput(
                "IMAP and SMTP hostnames are required for custom providers.".to_string(),
            ));
        }

        let account = Account {
            id: Uuid::new_v4().to_string(),
            email: email.clone(),
            display_name: input
                .display_name
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| email.clone()),
            provider: input.provider,
            auth_method: input.auth_method,
            imap_host: imap_host.trim().to_string(),
            imap_port: input.imap_port.unwrap_or(preset.imap_port),
            smtp_host: smtp_host.trim().to_string(),
            smtp_port: input.smtp_port.unwrap_or(preset.smtp_port),
            smtp_use_ssl: input.smtp_use_ssl.unwrap_or(preset.smtp_use_ssl),
            auto_saves_sent: preset.auto_saves_sent,
            oauth_client_id: input.oauth_client_id.filter(|s| !s.trim().is_empty()),
            last_synced_at: None,
            last_sync_error: None,
            created_at: Utc::now().to_rfc3339(),
        };

        // Store credentials in OS keyring first.
        match account.auth_method {
            AuthMethod::AppPassword => {
                let pw = input
                    .password
                    .map(|p| p.trim().to_string())
                    .filter(|p| !p.is_empty())
                    .ok_or_else(|| {
                        RelayError::InvalidInput("App Password is required.".to_string())
                    })?;
                // Normalize spaces in 16-char Google/Yahoo app passwords.
                let cleaned_pw = if matches!(account.provider, ProviderKind::Gmail | ProviderKind::Yahoo) {
                    pw.replace(' ', "")
                } else {
                    pw
                };
                self.secrets.set_secret(&password_key(&account.id), &cleaned_pw)?;
            }
            AuthMethod::OAuth2 => {
                let refresh = input
                    .oauth_refresh_token
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| {
                        RelayError::InvalidInput("OAuth2 refresh token is required.".to_string())
                    })?;
                self.secrets
                    .set_secret(&oauth_refresh_key(&account.id), &refresh)?;
                if let Some(cs) = input
                    .oauth_client_secret
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                {
                    self.secrets
                        .set_secret(&oauth_client_secret_key(&account.id), &cs)?;
                }
            }
        }

        // Verify IMAP connectivity before committing account row.
        let secret = self.resolve_auth_secret(&account).await?;
        let acc_clone = account.clone();
        let test_res = tokio::task::spawn_blocking(move || {
            imap_client::test_imap_connection(&acc_clone, &secret)
        })
        .await
        .map_err(|e| RelayError::Other(e.to_string()))?;

        if let Err(err) = test_res {
            let _ = self.cleanup_account_secrets(&account.id);
            return Err(err);
        }

        if let Err(err) = self.db.insert_account(&account) {
            let _ = self.cleanup_account_secrets(&account.id);
            return Err(err);
        }

        Ok(account)
    }

    pub async fn test_connection_input(&self, input: &NewAccountInput) -> Result<usize> {
        let preset = preset_for(input.provider);
        let temp_account = Account {
            id: "test".to_string(),
            email: input.email.trim().to_string(),
            display_name: input.email.trim().to_string(),
            provider: input.provider,
            auth_method: input.auth_method,
            imap_host: input
                .imap_host
                .clone()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| preset.imap_host.to_string()),
            imap_port: input.imap_port.unwrap_or(preset.imap_port),
            smtp_host: input
                .smtp_host
                .clone()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| preset.smtp_host.to_string()),
            smtp_port: input.smtp_port.unwrap_or(preset.smtp_port),
            smtp_use_ssl: input.smtp_use_ssl.unwrap_or(preset.smtp_use_ssl),
            auto_saves_sent: preset.auto_saves_sent,
            oauth_client_id: input.oauth_client_id.clone(),
            last_synced_at: None,
            last_sync_error: None,
            created_at: Utc::now().to_rfc3339(),
        };

        let secret = match input.auth_method {
            AuthMethod::AppPassword => {
                let raw = input
                    .password
                    .clone()
                    .unwrap_or_default()
                    .trim()
                    .to_string();
                if raw.is_empty() {
                    return Err(RelayError::InvalidInput(
                        "App Password is required to test connection.".to_string(),
                    ));
                }
                if matches!(input.provider, ProviderKind::Gmail | ProviderKind::Yahoo) {
                    raw.replace(' ', "")
                } else {
                    raw
                }
            }
            AuthMethod::OAuth2 => {
                let cid = input
                    .oauth_client_id
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                    .ok_or_else(|| {
                        RelayError::InvalidInput("OAuth Client ID is required.".to_string())
                    })?;
                let refresh = input
                    .oauth_refresh_token
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                    .ok_or_else(|| {
                        RelayError::InvalidInput("OAuth refresh token is required.".to_string())
                    })?;
                oauth::refresh_gmail_access_token(
                    cid,
                    input.oauth_client_secret.as_deref(),
                    refresh,
                )
                .await?
            }
        };

        tokio::task::spawn_blocking(move || imap_client::test_imap_connection(&temp_account, &secret))
            .await
            .map_err(|e| RelayError::Other(e.to_string()))?
    }

    pub async fn test_account_connection(&self, account_selector: &str) -> Result<usize> {
        let account = self.resolve_account(account_selector)?;
        let secret = self.resolve_auth_secret(&account).await?;
        tokio::task::spawn_blocking(move || imap_client::test_imap_connection(&account, &secret))
            .await
            .map_err(|e| RelayError::Other(e.to_string()))?
    }

    pub fn remove_account(&self, account_selector: &str) -> Result<bool> {
        let account = self.resolve_account(account_selector)?;
        self.cleanup_account_secrets(&account.id)?;
        self.db.delete_account(&account.id)
    }

    fn cleanup_account_secrets(&self, account_id: &str) -> Result<()> {
        let _ = self.secrets.delete_secret(&password_key(account_id));
        let _ = self.secrets.delete_secret(&oauth_refresh_key(account_id));
        let _ = self
            .secrets
            .delete_secret(&oauth_client_secret_key(account_id));
        Ok(())
    }

    pub async fn resolve_auth_secret(&self, account: &Account) -> Result<String> {
        match account.auth_method {
            AuthMethod::AppPassword => self
                .secrets
                .get_secret(&password_key(&account.id))?
                .ok_or_else(|| {
                    RelayError::Auth(format!(
                        "No stored password found in OS keyring for {}",
                        account.email
                    ))
                }),
            AuthMethod::OAuth2 => {
                let client_id = account.oauth_client_id.as_deref().ok_or_else(|| {
                    RelayError::Auth(format!(
                        "Account {} is missing OAuth2 client ID.",
                        account.email
                    ))
                })?;
                let refresh = self
                    .secrets
                    .get_secret(&oauth_refresh_key(&account.id))?
                    .ok_or_else(|| {
                        RelayError::Auth(format!(
                            "No OAuth2 refresh token found for {}",
                            account.email
                        ))
                    })?;
                let client_secret = self
                    .secrets
                    .get_secret(&oauth_client_secret_key(&account.id))?;
                oauth::refresh_gmail_access_token(client_id, client_secret.as_deref(), &refresh)
                    .await
            }
        }
    }

    // ---------------------------------------------------------------------
    // Folders & Sync
    // ---------------------------------------------------------------------

    pub fn list_folders(&self, account_selector: Option<&str>) -> Result<Vec<Folder>> {
        let aid = if let Some(sel) = account_selector {
            Some(self.resolve_account(sel)?.id)
        } else {
            None
        };
        self.db.list_folders(aid.as_deref())
    }

    pub async fn sync_all(&self, limit_override: Option<usize>) -> Result<SyncReport> {
        let accounts = self.db.list_accounts()?;
        let mut results = Vec::with_capacity(accounts.len());
        let mut total_new = 0usize;

        for account in accounts {
            let res = self.sync_account(&account.id, None, limit_override).await;
            total_new += res.new_messages;
            results.push(res);
        }

        Ok(SyncReport {
            accounts: results,
            total_new_messages: total_new,
            synced_at: Utc::now().to_rfc3339(),
        })
    }

    pub async fn sync_account(
        &self,
        account_selector: &str,
        folder_selector: Option<&str>,
        limit_override: Option<usize>,
    ) -> AccountSyncResult {
        let account = match self.resolve_account(account_selector) {
            Ok(a) => a,
            Err(e) => {
                return AccountSyncResult {
                    account_id: account_selector.to_string(),
                    email: account_selector.to_string(),
                    folders_synced: 0,
                    new_messages: 0,
                    flags_updated: 0,
                    error: Some(e.to_string()),
                }
            }
        };

        let settings = self.get_settings().unwrap_or_default();
        let initial_limit = limit_override.unwrap_or(settings.initial_sync_limit);

        let result: Result<(usize, usize, usize)> = async {
            let secret = self.resolve_auth_secret(&account).await?;
            let acc_for_folders = account.clone();
            let secret_for_folders = secret.clone();
            let remote_folders = tokio::task::spawn_blocking(move || {
                imap_client::fetch_folders(&acc_for_folders, &secret_for_folders)
            })
            .await
            .map_err(|e| RelayError::Other(e.to_string()))??;

            let mut local_folders = Vec::with_capacity(remote_folders.len());
            for rf in remote_folders {
                let folder = self.db.upsert_folder(
                    &account.id,
                    &rf.remote_name,
                    &rf.display_name,
                    rf.role,
                    &rf.delimiter,
                )?;
                local_folders.push(folder);
            }

            // Pick target folders: specific folder if requested, otherwise core folders to stay fast & light.
            let targets: Vec<Folder> = if let Some(sel) = folder_selector {
                let trimmed = sel.trim().to_ascii_lowercase();
                local_folders
                    .into_iter()
                    .filter(|f| {
                        f.id == sel
                            || f.remote_name.to_ascii_lowercase() == trimmed
                            || f.display_name.to_ascii_lowercase() == trimmed
                            || f.role.to_string() == trimmed
                    })
                    .collect()
            } else {
                local_folders
                    .into_iter()
                    .filter(|f| {
                        matches!(
                            f.role,
                            FolderRole::Inbox
                                | FolderRole::Sent
                                | FolderRole::Drafts
                                | FolderRole::Archive
                                | FolderRole::Trash
                                | FolderRole::Spam
                        )
                    })
                    .collect()
            };

            if targets.is_empty() {
                return Ok((0, 0, 0));
            }

            let db_clone = self.db.clone();
            let acc_clone = account.clone();
            tokio::task::spawn_blocking(move || {
                imap_client::sync_multiple_folders_blocking(
                    &acc_clone,
                    &secret,
                    &targets,
                    &db_clone,
                    initial_limit,
                )
            })
            .await
            .map_err(|e| RelayError::Other(e.to_string()))?
        }
        .await;

        let now = Utc::now().to_rfc3339();
        match result {
            Ok((folders_synced, new_messages, flags_updated)) => {
                let _ = self
                    .db
                    .update_account_sync_status(&account.id, Some(&now), None);
                AccountSyncResult {
                    account_id: account.id,
                    email: account.email,
                    folders_synced,
                    new_messages,
                    flags_updated,
                    error: None,
                }
            }
            Err(err) => {
                let err_msg = err.to_string();
                let _ = self
                    .db
                    .update_account_sync_status(&account.id, None, Some(&err_msg));
                AccountSyncResult {
                    account_id: account.id,
                    email: account.email,
                    folders_synced: 0,
                    new_messages: 0,
                    flags_updated: 0,
                    error: Some(err_msg),
                }
            }
        }
    }

    // ---------------------------------------------------------------------
    // Messages & Search
    // ---------------------------------------------------------------------

    pub fn list_messages(&self, mut filter: MessageFilter) -> Result<Vec<MessageSummary>> {
        if let Some(ref sel) = filter.account_id {
            filter.account_id = Some(self.resolve_account(sel)?.id);
        }
        self.db.list_messages(&filter)
    }

    pub fn search_messages(&self, mut req: SearchRequest) -> Result<Vec<MessageSummary>> {
        if let Some(ref sel) = req.account_id {
            req.account_id = Some(self.resolve_account(sel)?.id);
        }
        self.db.search_messages(&req)
    }

    pub fn get_message(&self, message_id: &str) -> Result<MessageDetail> {
        self.db
            .get_message_detail(message_id)?
            .ok_or_else(|| RelayError::NotFound(format!("Message '{message_id}' not found")))
    }

    pub fn get_thread(&self, message_id: &str) -> Result<Vec<MessageDetail>> {
        self.db.get_thread_messages(message_id)
    }

    pub fn get_stats(&self) -> Result<MailboxStats> {
        self.db.get_stats()
    }

    pub fn get_inbox_summary(&self, recent_limit: usize) -> Result<InboxSummary> {
        self.db.get_inbox_summary(recent_limit)
    }

    pub async fn mark_message(
        &self,
        message_id: &str,
        is_read: Option<bool>,
        is_starred: Option<bool>,
    ) -> Result<()> {
        let msg = self.get_message(message_id)?;
        let account = self
            .db
            .get_account(&msg.summary.account_id)?
            .ok_or_else(|| RelayError::NotFound("Account not found".to_string()))?;
        let folder = self
            .db
            .get_folder(&msg.summary.folder_id)?
            .ok_or_else(|| RelayError::NotFound("Folder not found".to_string()))?;

        // Update local DB immediately for instant UI responsiveness.
        self.db
            .update_message_flags(message_id, is_read, is_starred)?;

        // Sync flag change to IMAP server.
        let secret = self.resolve_auth_secret(&account).await?;
        let uid = msg.summary.uid;
        let remote_folder = folder.remote_name;
        tokio::task::spawn_blocking(move || {
            imap_client::set_message_flags_remote(
                &account,
                &secret,
                &remote_folder,
                uid,
                is_read,
                is_starred,
            )
        })
        .await
        .map_err(|e| RelayError::Other(e.to_string()))??;
        Ok(())
    }

    pub async fn archive_message(&self, message_id: &str) -> Result<()> {
        let msg = self.get_message(message_id)?;
        let account = self
            .db
            .get_account(&msg.summary.account_id)?
            .ok_or_else(|| RelayError::NotFound("Account not found".to_string()))?;
        let folder = self
            .db
            .get_folder(&msg.summary.folder_id)?
            .ok_or_else(|| RelayError::NotFound("Folder not found".to_string()))?;
        let archive_folder = self
            .db
            .find_folder_by_role(&account.id, FolderRole::Archive)?;
        let secret = self.resolve_auth_secret(&account).await?;

        let dest_remote = archive_folder.as_ref().map(|f| f.remote_name.clone());
        let src_remote = folder.remote_name.clone();
        let uid = msg.summary.uid;

        tokio::task::spawn_blocking(move || {
            imap_client::archive_message_remote(
                &account,
                &secret,
                &src_remote,
                dest_remote.as_deref(),
                uid,
            )
        })
        .await
        .map_err(|e| RelayError::Other(e.to_string()))??;

        if let Some(af) = archive_folder {
            self.db.move_message_local(message_id, &af.id)?;
        } else {
            self.db.delete_message_local(message_id)?;
        }
        Ok(())
    }

    pub async fn move_message(&self, message_id: &str, dest_selector: &str) -> Result<()> {
        let msg = self.get_message(message_id)?;
        let account = self
            .db
            .get_account(&msg.summary.account_id)?
            .ok_or_else(|| RelayError::NotFound("Account not found".to_string()))?;
        let src_folder = self
            .db
            .get_folder(&msg.summary.folder_id)?
            .ok_or_else(|| RelayError::NotFound("Source folder not found".to_string()))?;
        let dest_folder = self
            .db
            .find_folder_by_selector(&account.id, dest_selector)?
            .ok_or_else(|| {
                RelayError::NotFound(format!("Destination folder '{dest_selector}' not found"))
            })?;

        let secret = self.resolve_auth_secret(&account).await?;
        let src_remote = src_folder.remote_name.clone();
        let dest_remote = dest_folder.remote_name.clone();
        let uid = msg.summary.uid;

        tokio::task::spawn_blocking(move || {
            imap_client::move_message_remote(&account, &secret, &src_remote, &dest_remote, uid)
        })
        .await
        .map_err(|e| RelayError::Other(e.to_string()))??;

        self.db.move_message_local(message_id, &dest_folder.id)?;
        Ok(())
    }

    pub async fn delete_message(&self, message_id: &str, permanent: bool) -> Result<()> {
        let msg = self.get_message(message_id)?;
        let account = self
            .db
            .get_account(&msg.summary.account_id)?
            .ok_or_else(|| RelayError::NotFound("Account not found".to_string()))?;
        let src_folder = self
            .db
            .get_folder(&msg.summary.folder_id)?
            .ok_or_else(|| RelayError::NotFound("Folder not found".to_string()))?;
        let trash_folder = self.db.find_folder_by_role(&account.id, FolderRole::Trash)?;
        let secret = self.resolve_auth_secret(&account).await?;

        let src_remote = src_folder.remote_name.clone();
        let trash_remote = trash_folder.as_ref().map(|f| f.remote_name.clone());
        let uid = msg.summary.uid;

        tokio::task::spawn_blocking(move || {
            imap_client::delete_message_remote(
                &account,
                &secret,
                &src_remote,
                trash_remote.as_deref(),
                uid,
                permanent,
            )
        })
        .await
        .map_err(|e| RelayError::Other(e.to_string()))??;

        if !permanent && src_folder.role != FolderRole::Trash {
            if let Some(tf) = trash_folder {
                self.db.move_message_local(message_id, &tf.id)?;
                return Ok(());
            }
        }
        self.db.delete_message_local(message_id)?;
        Ok(())
    }

    pub async fn download_attachment(
        &self,
        message_id: &str,
        part_index: usize,
    ) -> Result<AttachmentData> {
        let msg = self.get_message(message_id)?;
        let account = self
            .db
            .get_account(&msg.summary.account_id)?
            .ok_or_else(|| RelayError::NotFound("Account not found".to_string()))?;
        let folder = self
            .db
            .get_folder(&msg.summary.folder_id)?
            .ok_or_else(|| RelayError::NotFound("Folder not found".to_string()))?;
        let secret = self.resolve_auth_secret(&account).await?;
        let remote_folder = folder.remote_name;
        let uid = msg.summary.uid;

        let raw = tokio::task::spawn_blocking(move || {
            imap_client::fetch_raw_message_remote(&account, &secret, &remote_folder, uid)
        })
        .await
        .map_err(|e| RelayError::Other(e.to_string()))??;

        extract_attachment_bytes(&raw, part_index)
            .ok_or_else(|| RelayError::NotFound("Attachment part not found in message".to_string()))
    }

    // ---------------------------------------------------------------------
    // Drafts & Sending
    // ---------------------------------------------------------------------

    pub fn list_drafts(&self, account_selector: Option<&str>) -> Result<Vec<Draft>> {
        let aid = if let Some(sel) = account_selector {
            Some(self.resolve_account(sel)?.id)
        } else {
            None
        };
        self.db.list_drafts(aid.as_deref())
    }

    pub fn save_draft(&self, mut input: SaveDraftInput) -> Result<Draft> {
        input.account_id = self.resolve_account(&input.account_id)?.id;
        self.db.save_draft(&input)
    }

    pub fn delete_draft(&self, draft_id: &str) -> Result<bool> {
        self.db.delete_draft(draft_id)
    }

    pub async fn send_email(&self, input: SendEmailInput) -> Result<SendEmailResult> {
        let account = self.resolve_account(&input.account_id)?;
        if input.to_addrs.is_empty() {
            return Err(RelayError::InvalidInput(
                "At least one recipient is required.".to_string(),
            ));
        }

        if input.dry_run {
            return Ok(SendEmailResult {
                sent: false,
                dry_run: true,
                account_email: account.email,
                to_addrs: input.to_addrs,
                subject: input.subject,
                message: "Dry run validated. Email was NOT sent.".to_string(),
            });
        }

        let secret = self.resolve_auth_secret(&account).await?;
        let raw_bytes = smtp_client::send_smtp_email(&account, &secret, &input).await?;

        // For custom IMAP providers that don't auto-save Sent, append to Sent folder.
        if !account.auto_saves_sent {
            if let Ok(Some(sent_folder)) =
                self.db.find_folder_by_role(&account.id, FolderRole::Sent)
            {
                let acc_clone = account.clone();
                let secret_clone = secret.clone();
                let sent_name = sent_folder.remote_name.clone();
                let _ = tokio::task::spawn_blocking(move || {
                    imap_client::append_to_sent_remote(&acc_clone, &secret_clone, &sent_name, &raw_bytes)
                })
                .await;
            }
        }

        if let Some(ref draft_id) = input.draft_id {
            let _ = self.db.delete_draft(draft_id);
        }

        Ok(SendEmailResult {
            sent: true,
            dry_run: false,
            account_email: account.email,
            to_addrs: input.to_addrs,
            subject: input.subject,
            message: "Email sent successfully.".to_string(),
        })
    }

    // ---------------------------------------------------------------------
    // Antigravity (`agy`) integration
    // ---------------------------------------------------------------------

    pub fn get_agy_status(&self) -> Result<AgyStatus> {
        let settings = self.get_settings().unwrap_or_default();
        Ok(crate::agy::detect_agy(settings.agy_path.as_deref()))
    }

    pub fn register_agy_mcp(&self, relay_cli_override: Option<PathBuf>) -> Result<String> {
        let settings = self.get_settings().unwrap_or_default();
        let agy_path = crate::agy::find_agy_path(settings.agy_path.as_deref());
        let cli_path = relay_cli_override
            .or_else(crate::agy::find_relay_cli_path)
            .ok_or_else(|| {
                RelayError::NotFound(
                    "Could not locate relay-cli executable. Build relay-cli first.".to_string(),
                )
            })?;
        crate::agy::register_relay_mcp_in_agy(agy_path.as_deref(), &cli_path)
    }

    pub async fn ask_agy(&self, prompt: &str, model: Option<String>) -> Result<String> {
        let settings = self.get_settings().unwrap_or_default();
        let chosen_model = model
            .filter(|m| !m.trim().is_empty())
            .or(settings.agy_default_model);
        let agy_path = settings.agy_path;
        let prompt_owned = prompt.to_string();

        tokio::task::spawn_blocking(move || {
            crate::agy::ask_agy(&prompt_owned, chosen_model.as_deref(), agy_path.as_deref())
        })
        .await
        .map_err(|e| RelayError::Other(e.to_string()))?
    }
}
