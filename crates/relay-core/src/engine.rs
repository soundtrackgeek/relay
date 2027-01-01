use crate::config::RelayPaths;
use crate::db::Database;
use crate::error::{RelayError, Result};
use crate::imap_client;
use crate::mime::extract_attachment_bytes;
use crate::models::{
    Account, AccountSyncResult, AccountWithStats, AgyChatReply, AgyStatus, AgyStreamEvent,
    AppSettings, AttachmentData, AuthMethod, CreateRuleInput, Draft, EmailRule, Folder,
    FolderRole, InboxSummary, MailboxStats, MessageDetail, MessageFilter, MessageSummary,
    NewAccountInput, ProviderKind, RuleMatchPreview, RunRulesReport, SaveDraftInput,
    SearchRequest, SendEmailInput, SendEmailResult, ServerSearchResult, SyncReport, UpdateRuleInput,
};
use crate::oauth;
use crate::providers::{classify_folder_role, clean_display_name, preset_for};
use crate::rules;
use crate::secrets::{
    oauth_client_secret_key, oauth_refresh_key, password_key, KeyringSecretStore, SecretStore,
};
use crate::smtp_client;
use chrono::Utc;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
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

    pub async fn create_folder(&self, account_selector: &str, name: &str) -> Result<Folder> {
        let clean_name = validate_folder_name(name)?;
        let wire_name = imap_client::encode_mutf7(&clean_name);
        let account = self.resolve_account(account_selector)?;

        // Return existing folder if already cached locally with a valid mUTF-7 remote name.
        if let Some(existing) = self
            .db
            .find_folder_by_selector(&account.id, &wire_name)?
            .or(self.db.find_folder_by_selector(&account.id, &clean_name)?)
        {
            if imap_client::is_valid_mutf7(&existing.remote_name)
                && (existing.remote_name.eq_ignore_ascii_case(&wire_name)
                    || existing.display_name.eq_ignore_ascii_case(&clean_name))
            {
                return Ok(existing);
            }
        }

        let secret = self.resolve_auth_secret(&account).await?;
        let acc_clone = account.clone();
        let name_clone = wire_name.clone();
        tokio::task::spawn_blocking(move || {
            imap_client::create_folder_remote(&acc_clone, &secret, &name_clone)
        })
        .await
        .map_err(|e| RelayError::Other(e.to_string()))??;

        if wire_name != clean_name {
            let _ = self
                .db
                .delete_empty_folder_by_remote_name(&account.id, &clean_name);
        }

        let role = classify_folder_role(&clean_name, &[]);
        let display_name = clean_display_name(&clean_name);
        self.db
            .upsert_folder(&account.id, &wire_name, &display_name, role, "/")
    }

    pub async fn rename_folder(
        &self,
        account_selector: &str,
        folder_selector: &str,
        new_name: &str,
    ) -> Result<Folder> {
        let clean_new = validate_folder_name(new_name)?;
        let wire_new = imap_client::encode_mutf7(&clean_new);
        let account = self.resolve_account(account_selector)?;
        let folder = self
            .db
            .find_folder_by_selector(&account.id, folder_selector)?
            .ok_or_else(|| {
                RelayError::NotFound(format!(
                    "Folder '{folder_selector}' not found in account {}",
                    account.email
                ))
            })?;

        if folder.role != FolderRole::Custom {
            return Err(RelayError::InvalidInput(format!(
                "Cannot rename system folder '{}' ({}). Only custom folders/labels can be renamed.",
                folder.display_name, folder.role
            )));
        }

        let secret = self.resolve_auth_secret(&account).await?;
        let old_remote = folder.remote_name.clone();
        let new_remote = wire_new.clone();
        let acc_clone = account.clone();
        tokio::task::spawn_blocking(move || {
            imap_client::rename_folder_remote(&acc_clone, &secret, &old_remote, &new_remote)
        })
        .await
        .map_err(|e| RelayError::Other(e.to_string()))??;

        let new_role = classify_folder_role(&clean_new, &[]);
        let new_display = clean_display_name(&clean_new);
        self.db
            .rename_folder_local(&folder.id, &wire_new, &new_display, new_role)
    }

    pub async fn delete_folder(
        &self,
        account_selector: &str,
        folder_selector: &str,
    ) -> Result<bool> {
        let account = self.resolve_account(account_selector)?;
        let folder = self
            .db
            .find_folder_by_selector(&account.id, folder_selector)?
            .ok_or_else(|| {
                RelayError::NotFound(format!(
                    "Folder '{folder_selector}' not found in account {}",
                    account.email
                ))
            })?;

        if folder.role != FolderRole::Custom {
            return Err(RelayError::InvalidInput(format!(
                "Cannot delete system folder '{}' ({}). Only custom folders/labels can be deleted.",
                folder.display_name, folder.role
            )));
        }

        let secret = self.resolve_auth_secret(&account).await?;
        let remote_name = folder.remote_name.clone();
        let acc_clone = account.clone();
        tokio::task::spawn_blocking(move || {
            imap_client::delete_folder_remote(&acc_clone, &secret, &remote_name)
        })
        .await
        .map_err(|e| RelayError::Other(e.to_string()))??;

        self.db.delete_folder_local(&folder.id)
    }

    // ---------------------------------------------------------------------
    // Rules (automated email filters)
    // ---------------------------------------------------------------------

    pub fn list_rules(&self, account_selector: Option<&str>) -> Result<Vec<EmailRule>> {
        if let Some(sel) = account_selector {
            let acc = self.resolve_account(sel)?;
            self.db.list_rules(Some(&acc.id), true)
        } else {
            self.db.list_rules(None, true)
        }
    }

    pub fn create_rule(&self, mut input: CreateRuleInput) -> Result<EmailRule> {
        input.name = input.name.trim().to_string();
        rules::validate_rule(&input.name, &input.conditions, &input.actions)?;

        let account_id = if let Some(ref sel) = input.account_id {
            let trimmed = sel.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(self.resolve_account(trimmed)?.id)
            }
        } else {
            None
        };

        let now = Utc::now().to_rfc3339();
        let rule = EmailRule {
            id: Uuid::new_v4().to_string(),
            name: input.name,
            account_id,
            enabled: input.enabled,
            priority: input.priority,
            stop_processing: input.stop_processing,
            match_mode: input.match_mode,
            conditions: input.conditions,
            actions: input.actions,
            created_at: now.clone(),
            updated_at: now,
        };
        self.db.insert_rule(&rule)
    }

    pub fn update_rule(&self, rule_id: &str, input: UpdateRuleInput) -> Result<EmailRule> {
        let mut rule = self
            .db
            .get_rule(rule_id)?
            .ok_or_else(|| RelayError::NotFound(format!("Rule '{rule_id}' not found")))?;

        if let Some(name) = input.name {
            rule.name = name.trim().to_string();
        }
        if let Some(acc_opt) = input.account_id {
            rule.account_id = match acc_opt {
                Some(sel) if !sel.trim().is_empty() => Some(self.resolve_account(sel.trim())?.id),
                _ => None,
            };
        }
        if let Some(enabled) = input.enabled {
            rule.enabled = enabled;
        }
        if let Some(priority) = input.priority {
            rule.priority = priority;
        }
        if let Some(stop) = input.stop_processing {
            rule.stop_processing = stop;
        }
        if let Some(mode) = input.match_mode {
            rule.match_mode = mode;
        }
        if let Some(conditions) = input.conditions {
            rule.conditions = conditions;
        }
        if let Some(actions) = input.actions {
            rule.actions = actions;
        }

        rules::validate_rule(&rule.name, &rule.conditions, &rule.actions)?;
        rule.updated_at = Utc::now().to_rfc3339();
        self.db.update_rule(&rule)
    }

    pub fn delete_rule(&self, rule_id: &str) -> Result<bool> {
        self.db.delete_rule(rule_id)
    }

    pub async fn run_rules(
        &self,
        rule_id: Option<&str>,
        account_selector: Option<&str>,
        dry_run: bool,
        limit: Option<usize>,
    ) -> Result<RunRulesReport> {
        let resolved_account_id = if let Some(sel) = account_selector {
            Some(self.resolve_account(sel)?.id)
        } else {
            None
        };

        let rules_to_run: Vec<EmailRule> = if let Some(rid) = rule_id {
            let rule = self
                .db
                .get_rule(rid)?
                .ok_or_else(|| RelayError::NotFound(format!("Rule '{rid}' not found")))?;
            vec![rule]
        } else {
            self.db
                .list_rules(resolved_account_id.as_deref(), true)?
                .into_iter()
                .filter(|r| r.enabled)
                .collect()
        };

        if rules_to_run.is_empty() {
            return Ok(RunRulesReport {
                dry_run,
                rules_evaluated: 0,
                messages_scanned: 0,
                matches: vec![],
                applied_count: 0,
                error_count: 0,
            });
        }

        let scan_limit = limit.unwrap_or(200).min(1000);
        let filter = MessageFilter {
            account_id: resolved_account_id,
            limit: Some(scan_limit),
            ..Default::default()
        };
        let summaries = self.db.list_messages(&filter)?;
        let mut details = Vec::with_capacity(summaries.len());
        for s in summaries {
            if let Some(d) = self.db.get_message_detail(&s.id)? {
                details.push(d);
            }
        }

        Ok(self
            .apply_rules_to_messages(&rules_to_run, &details, dry_run)
            .await)
    }

    async fn apply_rules_to_messages(
        &self,
        rules_list: &[EmailRule],
        messages: &[MessageDetail],
        dry_run: bool,
    ) -> RunRulesReport {
        struct PlannedRuleOp {
            match_index: usize,
            account_id: String,
            message_id: String,
            source_folder_id: String,
            uid: u32,
            mark_read: bool,
            mark_starred: bool,
            move_to_folder: Option<String>,
            archive: bool,
            move_to_trash: bool,
        }

        let mut matches = Vec::new();
        let mut applied_count = 0usize;
        let mut error_count = 0usize;
        let mut planned_ops: Vec<PlannedRuleOp> = Vec::new();

        // Phase 1: evaluate all rules against messages in memory.
        for msg in messages {
            for rule in rules_list {
                if !rules::rule_matches_message(rule, msg) {
                    continue;
                }

                let planned = rules::describe_actions(&rule.actions);
                let move_dest = rule
                    .actions
                    .move_to_folder
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string);
                let moved_or_deleted =
                    rule.actions.move_to_trash || move_dest.is_some() || rule.actions.archive;

                let match_index = matches.len();
                matches.push(RuleMatchPreview {
                    rule_id: rule.id.clone(),
                    rule_name: rule.name.clone(),
                    message_id: msg.summary.id.clone(),
                    account_email: msg.summary.account_email.clone(),
                    subject: msg.summary.subject.clone(),
                    from_email: msg.summary.from_email.clone(),
                    actions_planned: planned,
                    applied: false,
                    error: None,
                });

                if !dry_run {
                    planned_ops.push(PlannedRuleOp {
                        match_index,
                        account_id: msg.summary.account_id.clone(),
                        message_id: msg.summary.id.clone(),
                        source_folder_id: msg.summary.folder_id.clone(),
                        uid: msg.summary.uid,
                        mark_read: rule.actions.mark_read && !msg.summary.is_read,
                        mark_starred: rule.actions.mark_starred && !msg.summary.is_starred,
                        move_to_folder: move_dest,
                        archive: rule.actions.archive,
                        move_to_trash: rule.actions.move_to_trash,
                    });
                }

                if moved_or_deleted || rule.stop_processing {
                    break;
                }
            }
        }

        if dry_run || planned_ops.is_empty() {
            return RunRulesReport {
                dry_run,
                rules_evaluated: rules_list.len(),
                messages_scanned: messages.len(),
                matches,
                applied_count,
                error_count,
            };
        }

        // Phase 2: group operations by account and execute each account in one batched IMAP session.
        let mut by_account: std::collections::BTreeMap<String, Vec<PlannedRuleOp>> =
            std::collections::BTreeMap::new();
        for op in planned_ops {
            by_account.entry(op.account_id.clone()).or_default().push(op);
        }

        for (account_id, ops) in by_account {
            let account = match self.db.get_account(&account_id) {
                Ok(Some(a)) => a,
                Ok(None) => {
                    for op in ops {
                        matches[op.match_index].error = Some("Account not found".to_string());
                        error_count += 1;
                    }
                    continue;
                }
                Err(e) => {
                    let msg = e.to_string();
                    for op in ops {
                        matches[op.match_index].error = Some(msg.clone());
                        error_count += 1;
                    }
                    continue;
                }
            };

            let secret = match self.resolve_auth_secret(&account).await {
                Ok(s) => s,
                Err(e) => {
                    let msg = e.to_string();
                    for op in ops {
                        matches[op.match_index].error = Some(msg.clone());
                        error_count += 1;
                    }
                    continue;
                }
            };

            let archive_folder = self
                .db
                .find_folder_by_role(&account.id, FolderRole::Archive)
                .ok()
                .flatten();
            let trash_folder = self
                .db
                .find_folder_by_role(&account.id, FolderRole::Trash)
                .ok()
                .flatten();

            let mut folders_to_create: Vec<String> = Vec::new();
            let mut folders_to_create_lower: std::collections::HashSet<String> =
                std::collections::HashSet::new();
            let mut batch_items: Vec<imap_client::BatchRuleItem> = Vec::new();
            let mut dispatched_ops: Vec<(PlannedRuleOp, imap_client::BatchDisposition)> = Vec::new();

            for op in ops {
                let src_folder = match self.db.get_folder(&op.source_folder_id) {
                    Ok(Some(f)) => f,
                    Ok(None) => {
                        matches[op.match_index].error = Some("Source folder not found".to_string());
                        error_count += 1;
                        continue;
                    }
                    Err(e) => {
                        matches[op.match_index].error = Some(e.to_string());
                        error_count += 1;
                        continue;
                    }
                };

                if op.uid == 0 {
                    matches[op.match_index].error = Some(uid_pending_error().to_string());
                    error_count += 1;
                    continue;
                }

                let disposition = if op.move_to_trash {
                    imap_client::BatchDisposition::MoveToTrash {
                        trash_remote: trash_folder.as_ref().map(|f| f.remote_name.clone()),
                    }
                } else if let Some(ref dest_raw) = op.move_to_folder {
                    let valid_name = match validate_folder_name(dest_raw) {
                        Ok(n) => n,
                        Err(e) => {
                            matches[op.match_index].error = Some(e.to_string());
                            error_count += 1;
                            continue;
                        }
                    };
                    let wire_dest = imap_client::encode_mutf7(&valid_name);
                    let existing_res = self
                        .db
                        .find_folder_by_selector(&account.id, &wire_dest)
                        .and_then(|opt| match opt {
                            Some(f) => Ok(Some(f)),
                            None => self.db.find_folder_by_selector(&account.id, &valid_name),
                        });
                    match existing_res {
                        Ok(Some(existing)) if imap_client::is_valid_mutf7(&existing.remote_name) => {
                            if existing.id == src_folder.id {
                                imap_client::BatchDisposition::None
                            } else {
                                imap_client::BatchDisposition::MoveToFolder {
                                    dest_remote: existing.remote_name,
                                }
                            }
                        }
                        Ok(_) => {
                            let lower = wire_dest.to_ascii_lowercase();
                            if folders_to_create_lower.insert(lower) {
                                folders_to_create.push(wire_dest.clone());
                            }
                            imap_client::BatchDisposition::MoveToFolder {
                                dest_remote: wire_dest,
                            }
                        }
                        Err(e) => {
                            matches[op.match_index].error = Some(e.to_string());
                            error_count += 1;
                            continue;
                        }
                    }
                } else if op.archive {
                    imap_client::BatchDisposition::Archive {
                        archive_remote: archive_folder.as_ref().map(|f| f.remote_name.clone()),
                    }
                } else {
                    imap_client::BatchDisposition::None
                };

                // Skip redundant IMAP work for pure no-ops (e.g., already read & already in target folder).
                if !op.mark_read
                    && !op.mark_starred
                    && disposition == imap_client::BatchDisposition::None
                {
                    matches[op.match_index].applied = true;
                    applied_count += 1;
                    continue;
                }

                batch_items.push(imap_client::BatchRuleItem {
                    item_index: op.match_index,
                    source_remote_folder: src_folder.remote_name,
                    uid: op.uid,
                    mark_read: op.mark_read,
                    mark_starred: op.mark_starred,
                    disposition: disposition.clone(),
                });
                dispatched_ops.push((op, disposition));
            }

            if batch_items.is_empty() && folders_to_create.is_empty() {
                continue;
            }

            let acc_clone = account.clone();
            let secret_clone = secret.clone();
            let create_clone = folders_to_create.clone();
            let items_clone = batch_items;

            let batch_res = tokio::task::spawn_blocking(move || {
                imap_client::apply_rule_batch_remote(
                    &acc_clone,
                    &secret_clone,
                    &create_clone,
                    &items_clone,
                )
            })
            .await
            .map_err(|e| RelayError::Other(e.to_string()))
            .and_then(|r| r);

            match batch_res {
                Ok(res) => {
                    for folder_name in &res.created_folders {
                        let decoded = imap_client::decode_mutf7(folder_name);
                        if &decoded != folder_name {
                            let _ = self
                                .db
                                .delete_empty_folder_by_remote_name(&account.id, &decoded);
                        }
                        let _ = self.db.upsert_folder(
                            &account.id,
                            folder_name,
                            &clean_display_name(&decoded),
                            FolderRole::Custom,
                            "/",
                        );
                    }

                    for (op, disposition) in dispatched_ops {
                        if let Some(err) = res.item_errors.get(&op.match_index) {
                            matches[op.match_index].error = Some(err.clone());
                            error_count += 1;
                            continue;
                        }

                        if op.mark_read || op.mark_starred {
                            let _ = self.db.update_message_flags(
                                &op.message_id,
                                op.mark_read.then_some(true),
                                op.mark_starred.then_some(true),
                            );
                        }

                        match disposition {
                            imap_client::BatchDisposition::None => {}
                            imap_client::BatchDisposition::MoveToFolder { dest_remote } => {
                                if let Ok(Some(folder)) =
                                    self.db.find_folder_by_selector(&account.id, &dest_remote)
                                {
                                    let _ = self.db.move_message_local(&op.message_id, &folder.id);
                                }
                            }
                            imap_client::BatchDisposition::Archive { .. } => {
                                let left_gmail_inbox = self
                                    .db
                                    .get_folder(&op.source_folder_id)
                                    .ok()
                                    .flatten()
                                    .is_some_and(|f| {
                                        imap_client::archives_by_leaving_inbox(
                                            &account,
                                            &f.remote_name,
                                        )
                                    });
                                if left_gmail_inbox {
                                    let _ = self.db.delete_message_local(&op.message_id);
                                } else if let Some(ref af) = archive_folder {
                                    let _ = self.db.move_message_local(&op.message_id, &af.id);
                                }
                            }
                            imap_client::BatchDisposition::MoveToTrash { .. } => {
                                if let Some(ref tf) = trash_folder {
                                    let _ = self.db.move_message_local(&op.message_id, &tf.id);
                                }
                            }
                        }

                        matches[op.match_index].applied = true;
                        applied_count += 1;
                    }
                }
                Err(e) => {
                    let msg = e.to_string();
                    for (op, _) in dispatched_ops {
                        matches[op.match_index].error = Some(msg.clone());
                        error_count += 1;
                    }
                }
            }
        }

        RunRulesReport {
            dry_run,
            rules_evaluated: rules_list.len(),
            messages_scanned: messages.len(),
            matches,
            applied_count,
            error_count,
        }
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
                    rules_applied: 0,
                    error: Some(e.to_string()),
                }
            }
        };

        let settings = self.get_settings().unwrap_or_default();
        let initial_limit = limit_override.unwrap_or(settings.initial_sync_limit);

        let result: Result<(usize, usize, usize, Vec<String>)> = async {
            let secret = self.resolve_auth_secret(&account).await?;
            let acc_for_folders = account.clone();
            let secret_for_folders = secret.clone();
            let remote_folders = tokio::task::spawn_blocking(move || {
                imap_client::fetch_folders(&acc_for_folders, &secret_for_folders)
            })
            .await
            .map_err(|e| RelayError::Other(e.to_string()))??;

            let valid_names: Vec<String> = remote_folders
                .iter()
                .map(|rf| rf.remote_name.clone())
                .collect();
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
            if folder_selector.is_none() && !valid_names.is_empty() {
                let _ = self
                    .db
                    .prune_missing_empty_custom_folders(&account.id, &valid_names);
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
                return Ok((0, 0, 0, Vec::new()));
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
            Ok((folders_synced, new_messages, flags_updated, new_message_ids)) => {
                let mut rules_applied = 0usize;
                if !new_message_ids.is_empty() {
                    if let Ok(enabled_rules) = self.db.list_rules(Some(&account.id), true) {
                        let active: Vec<EmailRule> =
                            enabled_rules.into_iter().filter(|r| r.enabled).collect();
                        if !active.is_empty() {
                            let mut details = Vec::with_capacity(new_message_ids.len());
                            for mid in &new_message_ids {
                                if let Ok(Some(d)) = self.db.get_message_detail(mid) {
                                    details.push(d);
                                }
                            }
                            if !details.is_empty() {
                                let report =
                                    self.apply_rules_to_messages(&active, &details, false).await;
                                rules_applied = report.applied_count;
                            }
                        }
                    }
                }
                let _ = self
                    .db
                    .update_account_sync_status(&account.id, Some(&now), None);
                AccountSyncResult {
                    account_id: account.id,
                    email: account.email,
                    folders_synced,
                    new_messages,
                    flags_updated,
                    rules_applied,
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
                    rules_applied: 0,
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

    /// Search the mail servers, in parallel across accounts, and cache what they find.
    /// `on_hits` receives local message ids as folders complete; pass the collected ids back
    /// through `SearchRequest::include_ids` to list them.
    pub async fn search_server(
        &self,
        req: SearchRequest,
        cancelled: Arc<AtomicBool>,
        on_hits: impl Fn(&[String]) + Clone + Send + 'static,
    ) -> Result<Vec<ServerSearchResult>> {
        let accounts = match req.account_id {
            Some(ref sel) => vec![self.resolve_account(sel)?],
            None => self.db.list_accounts()?,
        };
        let mut tasks = Vec::with_capacity(accounts.len());
        for account in accounts {
            let engine = self.clone();
            let req = req.clone();
            let cancelled = cancelled.clone();
            let on_hits = on_hits.clone();
            let email = account.email.clone();
            let task = tokio::spawn(async move {
                let folders = folders_to_search(engine.db.list_folders(Some(&account.id))?, &req);
                if folders.is_empty() {
                    return Ok(ServerSearchResult {
                        account_email: account.email,
                        ..Default::default()
                    });
                }
                let secret = engine.resolve_auth_secret(&account).await?;
                tokio::task::spawn_blocking(move || {
                    imap_client::search_folders_blocking(
                        &account, &secret, &folders, &engine.db, &req, &cancelled, &on_hits,
                    )
                })
                .await
                .map_err(|e| RelayError::Other(e.to_string()))?
            });
            tasks.push((email, task));
        }

        let mut results = Vec::with_capacity(tasks.len());
        for (account_email, task) in tasks {
            let outcome: Result<ServerSearchResult> = task
                .await
                .unwrap_or_else(|e| Err(RelayError::Other(e.to_string())));
            // One unreachable account must not hide the others' results.
            results.push(outcome.unwrap_or_else(|e| ServerSearchResult {
                account_email,
                errors: vec![e.to_string()],
                ..Default::default()
            }));
        }
        Ok(results)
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

    /// The message's server UID. A message Relay just moved has none yet, so look it up by
    /// Message-ID rather than risk acting on a different email.
    async fn resolve_remote_uid(
        &self,
        msg: &MessageSummary,
        account: &Account,
        folder: &Folder,
        secret: &str,
    ) -> Result<u32> {
        if msg.uid != 0 {
            return Ok(msg.uid);
        }
        let header = msg
            .message_id_header
            .clone()
            .ok_or_else(uid_pending_error)?;
        let account = account.clone();
        let secret = secret.to_string();
        let remote_folder = folder.remote_name.clone();
        let lookup_header = header.clone();
        let uid = tokio::task::spawn_blocking(move || {
            imap_client::find_uid_by_message_id_remote(
                &account,
                &secret,
                &remote_folder,
                &lookup_header,
            )
        })
        .await
        .map_err(|e| RelayError::Other(e.to_string()))??
        .ok_or_else(uid_pending_error)?;
        self.db.adopt_pending_uid(&folder.id, &header, uid)?;
        Ok(uid)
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
        let uid = self
            .resolve_remote_uid(&msg.summary, &account, &folder, &secret)
            .await?;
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
        if folder.role == FolderRole::AllMail {
            // Mail Relay only knows from All Mail is in no other folder, so it is already archived.
            return Ok(());
        }
        let archive_folder = self
            .db
            .find_folder_by_role(&account.id, FolderRole::Archive)?;
        let left_gmail_inbox =
            imap_client::archives_by_leaving_inbox(&account, &folder.remote_name);
        if !left_gmail_inbox {
            match archive_folder {
                None => return Err(imap_client::no_archive_folder_error()),
                Some(ref af) if af.id == folder.id => return Ok(()),
                Some(_) => {}
            }
        }
        let secret = self.resolve_auth_secret(&account).await?;

        let dest_remote = archive_folder.as_ref().map(|f| f.remote_name.clone());
        let src_remote = folder.remote_name.clone();
        let uid = self
            .resolve_remote_uid(&msg.summary, &account, &folder, &secret)
            .await?;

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

        match archive_folder {
            Some(af) if !left_gmail_inbox => self.db.move_message_local(message_id, &af.id)?,
            // Gmail now only has it in All Mail, which Relay syncs on demand.
            _ => {
                self.db.delete_message_local(message_id)?;
            }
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
        if dest_folder.id == src_folder.id {
            return Ok(());
        }

        let secret = self.resolve_auth_secret(&account).await?;
        let src_remote = src_folder.remote_name.clone();
        let dest_remote = dest_folder.remote_name.clone();
        let uid = self
            .resolve_remote_uid(&msg.summary, &account, &src_folder, &secret)
            .await?;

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
        if !permanent {
            if src_folder.role == FolderRole::Trash {
                return Err(imap_client::already_in_trash_error());
            }
            if trash_folder.is_none() {
                return Err(imap_client::no_trash_folder_error());
            }
        }
        let secret = self.resolve_auth_secret(&account).await?;

        let src_remote = src_folder.remote_name.clone();
        let trash_remote = trash_folder.as_ref().map(|f| f.remote_name.clone());
        let uid = self
            .resolve_remote_uid(&msg.summary, &account, &src_folder, &secret)
            .await?;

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

        match trash_folder {
            Some(tf) if !permanent => self.db.move_message_local(message_id, &tf.id)?,
            _ => {
                self.db.delete_message_local(message_id)?;
            }
        }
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
        let uid = self
            .resolve_remote_uid(&msg.summary, &account, &folder, &secret)
            .await?;
        let remote_folder = folder.remote_name;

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

    pub async fn ask_agy_streaming<F>(
        &self,
        prompt: &str,
        model: Option<String>,
        conversation_id: Option<String>,
        request_id: &str,
        cancel: Option<crate::agy::AgyCancelHandle>,
        on_event: F,
    ) -> Result<AgyChatReply>
    where
        F: FnMut(AgyStreamEvent) + Send + 'static,
    {
        let settings = self.get_settings().unwrap_or_default();
        let chosen_model = model
            .filter(|m| !m.trim().is_empty())
            .or(settings.agy_default_model);
        let agy_path = settings.agy_path;
        let prompt_owned = prompt.to_string();
        let conv_owned = conversation_id.filter(|c| !c.trim().is_empty());
        let req_owned = request_id.to_string();

        tokio::task::spawn_blocking(move || {
            crate::agy::ask_agy_streaming(
                &prompt_owned,
                chosen_model.as_deref(),
                conv_owned.as_deref(),
                agy_path.as_deref(),
                &req_owned,
                cancel,
                on_event,
            )
        })
        .await
        .map_err(|e| RelayError::Other(e.to_string()))?
    }
}

/// Folders a server search has to visit, most useful first.
fn folders_to_search(mut folders: Vec<Folder>, req: &SearchRequest) -> Vec<Folder> {
    if let Some(ref id) = req.folder_id {
        folders.retain(|f| f.id == *id);
    } else if let Some(role) = req.folder_role {
        folders.retain(|f| f.role == role);
    } else if let Some(ref name) = req.folder_name {
        let name = name.to_lowercase();
        folders.retain(|f| {
            f.remote_name.to_lowercase() == name || f.display_name.to_lowercase() == name
        });
    } else if folders.iter().any(|f| f.role == FolderRole::AllMail) {
        // Gmail's All Mail holds everything except Spam and Trash. Inbox goes first so that inbox
        // mail is cached as such and can still be archived.
        folders.retain(|f| {
            matches!(
                f.role,
                FolderRole::Inbox | FolderRole::AllMail | FolderRole::Spam | FolderRole::Trash
            )
        });
    }
    folders.sort_by_key(|f| match f.role {
        FolderRole::Inbox => 0,
        FolderRole::AllMail | FolderRole::Archive => 1,
        FolderRole::Custom => 3,
        _ => 2,
    });
    folders
}

fn uid_pending_error() -> RelayError {
    RelayError::Imap(
        "This message was just moved and the server has not confirmed its new location yet. Sync and try again."
            .to_string(),
    )
}

fn validate_folder_name(name: &str) -> Result<String> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err(RelayError::InvalidInput(
            "Folder/label name cannot be empty.".to_string(),
        ));
    }
    if trimmed.contains('\r')
        || trimmed.contains('\n')
        || trimmed.contains('*')
        || trimmed.contains('%')
    {
        return Err(RelayError::InvalidInput(
            "Folder/label name cannot contain line breaks, '*', or '%'.".to_string(),
        ));
    }
    Ok(trimmed.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::UpsertMessageInput;

    fn setup(provider: ProviderKind) -> (RelayEngine, PathBuf) {
        let dir = std::env::temp_dir().join(format!("relay-engine-{}", Uuid::new_v4()));
        let engine = RelayEngine::open_in_memory(dir.clone()).unwrap();
        engine
            .db
            .insert_account(&Account {
                id: "acc-1".to_string(),
                email: "me@example.com".to_string(),
                display_name: "Me".to_string(),
                provider,
                auth_method: AuthMethod::AppPassword,
                imap_host: "localhost".to_string(),
                imap_port: 1,
                smtp_host: "localhost".to_string(),
                smtp_port: 1,
                smtp_use_ssl: true,
                auto_saves_sent: true,
                oauth_client_id: None,
                last_synced_at: None,
                last_sync_error: None,
                created_at: "2026-12-26T00:00:00Z".to_string(),
            })
            .unwrap();
        (engine, dir)
    }

    fn add_message(engine: &RelayEngine, folder_name: &str, role: FolderRole) -> String {
        let folder = engine
            .db
            .upsert_folder("acc-1", folder_name, folder_name, role, "/")
            .unwrap();
        engine
            .db
            .upsert_message_with_attachments(&UpsertMessageInput {
                account_id: "acc-1".to_string(),
                folder_id: folder.id,
                uid: 7,
                message_id_header: None,
                thread_id: "t".to_string(),
                subject: "s".to_string(),
                from_name: String::new(),
                from_email: String::new(),
                to_addrs: vec![],
                cc_addrs: vec![],
                reply_to: None,
                in_reply_to: None,
                references_header: None,
                date_ts: 1,
                date_iso: String::new(),
                snippet: String::new(),
                body_text: String::new(),
                body_html: None,
                is_read: false,
                is_starred: false,
                is_answered: false,
                size_bytes: 0,
                attachments: vec![],
            })
            .unwrap()
    }

    #[test]
    fn server_search_picks_the_folders_it_needs() {
        let (engine, dir) = setup(ProviderKind::Gmail);
        for (name, role) in [
            ("Work", FolderRole::Custom),
            ("Spam", FolderRole::Spam),
            ("Sent", FolderRole::Sent),
            ("INBOX", FolderRole::Inbox),
        ] {
            engine.db.upsert_folder("acc-1", name, name, role, "/").unwrap();
        }
        let names = |req: &SearchRequest| -> Vec<String> {
            folders_to_search(engine.db.list_folders(None).unwrap(), req)
                .into_iter()
                .map(|f| f.remote_name)
                .collect()
        };
        let everywhere = SearchRequest::default();
        let found = names(&everywhere);
        assert_eq!(found.len(), 4);
        assert_eq!((found[0].as_str(), found[3].as_str()), ("INBOX", "Work"));

        engine
            .db
            .upsert_folder("acc-1", "All", "All", FolderRole::AllMail, "/")
            .unwrap();
        assert_eq!(names(&everywhere), ["INBOX", "All", "Spam"]);
        let one = SearchRequest {
            folder_name: Some("work".to_string()),
            ..Default::default()
        };
        assert_eq!(names(&one), ["Work"]);
        let _ = std::fs::remove_dir_all(dir);
    }

    // No password is stored, so anything that got past the guards would fail with an Auth error.
    #[tokio::test]
    async fn refused_archive_and_delete_keep_the_local_message() {
        let (engine, dir) = setup(ProviderKind::Custom);
        let id = add_message(&engine, "INBOX", FolderRole::Inbox);

        let err = engine.archive_message(&id).await.unwrap_err();
        assert!(err.to_string().contains("no Archive folder"), "{err}");
        let err = engine.delete_message(&id, false).await.unwrap_err();
        assert!(err.to_string().contains("No Trash folder"), "{err}");
        assert!(engine.get_message(&id).is_ok());

        let trashed = add_message(&engine, "Trash", FolderRole::Trash);
        let err = engine.delete_message(&trashed, false).await.unwrap_err();
        assert!(err.to_string().contains("already in Trash"), "{err}");
        assert!(engine.get_message(&trashed).is_ok());

        // An explicit permanent delete passes the guard and reaches authentication.
        let err = engine.delete_message(&trashed, true).await.unwrap_err();
        assert!(matches!(err, RelayError::Auth(_)), "{err}");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn gmail_inbox_archives_without_an_archive_folder() {
        let (engine, dir) = setup(ProviderKind::Gmail);
        let id = add_message(&engine, "INBOX", FolderRole::Inbox);
        let err = engine.archive_message(&id).await.unwrap_err();
        assert!(matches!(err, RelayError::Auth(_)), "{err}");
        let _ = std::fs::remove_dir_all(dir);
    }
}
