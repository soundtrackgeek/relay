use serde::{Deserialize, Serialize};
use std::fmt;
use std::str::FromStr;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProviderKind {
    Gmail,
    Yahoo,
    Custom,
}

impl fmt::Display for ProviderKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ProviderKind::Gmail => write!(f, "gmail"),
            ProviderKind::Yahoo => write!(f, "yahoo"),
            ProviderKind::Custom => write!(f, "custom"),
        }
    }
}

impl FromStr for ProviderKind {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "gmail" | "google" => Ok(ProviderKind::Gmail),
            "yahoo" | "yahoomail" | "yahoo_mail" => Ok(ProviderKind::Yahoo),
            "custom" | "imap" => Ok(ProviderKind::Custom),
            other => Err(format!(
                "Unknown provider '{other}'. Expected gmail, yahoo, or custom."
            )),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuthMethod {
    AppPassword,
    OAuth2,
}

impl fmt::Display for AuthMethod {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AuthMethod::AppPassword => write!(f, "app_password"),
            AuthMethod::OAuth2 => write!(f, "oauth2"),
        }
    }
}

impl FromStr for AuthMethod {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "app_password" | "password" | "app-password" => Ok(AuthMethod::AppPassword),
            "oauth2" | "oauth" | "xoauth2" => Ok(AuthMethod::OAuth2),
            other => Err(format!(
                "Unknown auth method '{other}'. Expected app_password or oauth2."
            )),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FolderRole {
    Inbox,
    Sent,
    Drafts,
    Trash,
    Spam,
    Archive,
    Starred,
    AllMail,
    Custom,
}

impl fmt::Display for FolderRole {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FolderRole::Inbox => write!(f, "inbox"),
            FolderRole::Sent => write!(f, "sent"),
            FolderRole::Drafts => write!(f, "drafts"),
            FolderRole::Trash => write!(f, "trash"),
            FolderRole::Spam => write!(f, "spam"),
            FolderRole::Archive => write!(f, "archive"),
            FolderRole::Starred => write!(f, "starred"),
            FolderRole::AllMail => write!(f, "all_mail"),
            FolderRole::Custom => write!(f, "custom"),
        }
    }
}

impl FromStr for FolderRole {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "inbox" => Ok(FolderRole::Inbox),
            "sent" | "sent_mail" | "sentmail" => Ok(FolderRole::Sent),
            "draft" | "drafts" => Ok(FolderRole::Drafts),
            "trash" | "deleted" | "bin" => Ok(FolderRole::Trash),
            "spam" | "junk" | "bulk" => Ok(FolderRole::Spam),
            "archive" | "archived" => Ok(FolderRole::Archive),
            "starred" | "flagged" => Ok(FolderRole::Starred),
            "all" | "all_mail" | "allmail" => Ok(FolderRole::AllMail),
            _ => Ok(FolderRole::Custom),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Account {
    pub id: String,
    pub email: String,
    pub display_name: String,
    pub provider: ProviderKind,
    pub auth_method: AuthMethod,
    pub imap_host: String,
    pub imap_port: u16,
    pub smtp_host: String,
    pub smtp_port: u16,
    pub smtp_use_ssl: bool,
    pub auto_saves_sent: bool,
    pub oauth_client_id: Option<String>,
    pub last_synced_at: Option<String>,
    pub last_sync_error: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NewAccountInput {
    pub email: String,
    pub display_name: Option<String>,
    pub provider: ProviderKind,
    #[serde(default = "default_auth_method")]
    pub auth_method: AuthMethod,
    pub password: Option<String>,
    pub oauth_refresh_token: Option<String>,
    pub oauth_client_id: Option<String>,
    pub oauth_client_secret: Option<String>,
    pub imap_host: Option<String>,
    pub imap_port: Option<u16>,
    pub smtp_host: Option<String>,
    pub smtp_port: Option<u16>,
    pub smtp_use_ssl: Option<bool>,
}

fn default_auth_method() -> AuthMethod {
    AuthMethod::AppPassword
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AccountWithStats {
    #[serde(flatten)]
    pub account: Account,
    pub unread_count: u64,
    pub total_messages: u64,
    pub folder_count: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Folder {
    pub id: String,
    pub account_id: String,
    pub remote_name: String,
    pub display_name: String,
    pub role: FolderRole,
    pub delimiter: String,
    pub uid_validity: Option<u32>,
    pub last_synced_uid: u32,
    pub unread_count: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MessageSummary {
    pub id: String,
    pub account_id: String,
    pub account_email: String,
    pub account_provider: ProviderKind,
    pub folder_id: String,
    pub folder_name: String,
    pub folder_role: FolderRole,
    pub uid: u32,
    pub message_id_header: Option<String>,
    pub thread_id: String,
    pub subject: String,
    pub from_name: String,
    pub from_email: String,
    pub to_addrs: Vec<String>,
    pub date_ts: i64,
    pub date_iso: String,
    pub snippet: String,
    pub is_read: bool,
    pub is_starred: bool,
    pub is_answered: bool,
    pub has_attachments: bool,
    pub size_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AttachmentMeta {
    pub id: String,
    pub message_id: String,
    pub part_index: usize,
    pub filename: String,
    pub content_type: String,
    pub size_bytes: u64,
    pub content_id: Option<String>,
    pub is_inline: bool,
}

#[derive(Debug, Clone)]
pub struct AttachmentData {
    pub filename: String,
    pub content_type: String,
    pub bytes: Vec<u8>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MessageDetail {
    #[serde(flatten)]
    pub summary: MessageSummary,
    pub cc_addrs: Vec<String>,
    pub reply_to: Option<String>,
    pub in_reply_to: Option<String>,
    pub references_header: Option<String>,
    pub body_text: String,
    pub body_html: Option<String>,
    pub attachments: Vec<AttachmentMeta>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Draft {
    pub id: String,
    pub account_id: String,
    pub to_addrs: Vec<String>,
    pub cc_addrs: Vec<String>,
    pub bcc_addrs: Vec<String>,
    pub subject: String,
    pub body_text: String,
    pub in_reply_to: Option<String>,
    pub references_header: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SaveDraftInput {
    pub id: Option<String>,
    pub account_id: String,
    #[serde(default)]
    pub to_addrs: Vec<String>,
    #[serde(default)]
    pub cc_addrs: Vec<String>,
    #[serde(default)]
    pub bcc_addrs: Vec<String>,
    #[serde(default)]
    pub subject: String,
    #[serde(default)]
    pub body_text: String,
    pub in_reply_to: Option<String>,
    pub references_header: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SendEmailInput {
    pub account_id: String,
    pub to_addrs: Vec<String>,
    #[serde(default)]
    pub cc_addrs: Vec<String>,
    #[serde(default)]
    pub bcc_addrs: Vec<String>,
    pub subject: String,
    pub body_text: String,
    pub body_html: Option<String>,
    pub in_reply_to: Option<String>,
    pub references_header: Option<String>,
    #[serde(default)]
    pub dry_run: bool,
    pub draft_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SendEmailResult {
    pub sent: bool,
    pub dry_run: bool,
    pub account_email: String,
    pub to_addrs: Vec<String>,
    pub subject: String,
    pub message: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct MessageFilter {
    pub account_id: Option<String>,
    pub folder_id: Option<String>,
    pub folder_role: Option<FolderRole>,
    pub folder_name: Option<String>,
    #[serde(default)]
    pub unread_only: bool,
    #[serde(default)]
    pub starred_only: bool,
    pub from: Option<String>,
    pub since: Option<String>,
    pub limit: Option<usize>,
    pub offset: Option<usize>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SearchRequest {
    pub query: String,
    pub account_id: Option<String>,
    pub folder_id: Option<String>,
    pub folder_role: Option<FolderRole>,
    pub folder_name: Option<String>,
    #[serde(default)]
    pub unread_only: bool,
    #[serde(default)]
    pub starred_only: bool,
    /// Messages a server search matched. They are merged in even if the local index has no match.
    #[serde(default)]
    pub include_ids: Vec<String>,
    pub limit: Option<usize>,
    pub offset: Option<usize>,
}

/// Outcome of searching one account on its mail server.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ServerSearchResult {
    pub account_email: String,
    /// Local ids of the matches, downloaded into the cache where needed.
    pub message_ids: Vec<String>,
    pub folders_searched: usize,
    /// True when the server had more matches than Relay downloads for one search.
    pub truncated: bool,
    pub errors: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AccountSyncResult {
    pub account_id: String,
    pub email: String,
    pub folders_synced: usize,
    pub new_messages: usize,
    pub flags_updated: usize,
    #[serde(default)]
    pub rules_applied: usize,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RuleMatchMode {
    #[default]
    All,
    Any,
}

impl fmt::Display for RuleMatchMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RuleMatchMode::All => write!(f, "all"),
            RuleMatchMode::Any => write!(f, "any"),
        }
    }
}

impl FromStr for RuleMatchMode {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "all" | "and" => Ok(RuleMatchMode::All),
            "any" | "or" => Ok(RuleMatchMode::Any),
            other => Err(format!("Unknown match_mode '{other}'. Expected 'all' or 'any'.")),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RuleConditions {
    pub from_contains: Option<String>,
    pub to_contains: Option<String>,
    pub subject_contains: Option<String>,
    pub body_contains: Option<String>,
    pub has_attachments: Option<bool>,
    pub source_folder_role: Option<FolderRole>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RuleActions {
    pub move_to_folder: Option<String>,
    #[serde(default)]
    pub archive: bool,
    #[serde(default)]
    pub mark_read: bool,
    #[serde(default)]
    pub mark_starred: bool,
    #[serde(default)]
    pub move_to_trash: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EmailRule {
    pub id: String,
    pub name: String,
    pub account_id: Option<String>,
    pub enabled: bool,
    pub priority: i32,
    pub stop_processing: bool,
    pub match_mode: RuleMatchMode,
    pub conditions: RuleConditions,
    pub actions: RuleActions,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateRuleInput {
    pub name: String,
    pub account_id: Option<String>,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_rule_priority")]
    pub priority: i32,
    #[serde(default)]
    pub stop_processing: bool,
    #[serde(default)]
    pub match_mode: RuleMatchMode,
    pub conditions: RuleConditions,
    pub actions: RuleActions,
}

fn default_rule_priority() -> i32 {
    100
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct UpdateRuleInput {
    pub name: Option<String>,
    pub account_id: Option<Option<String>>,
    pub enabled: Option<bool>,
    pub priority: Option<i32>,
    pub stop_processing: Option<bool>,
    pub match_mode: Option<RuleMatchMode>,
    pub conditions: Option<RuleConditions>,
    pub actions: Option<RuleActions>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RuleMatchPreview {
    pub rule_id: String,
    pub rule_name: String,
    pub message_id: String,
    pub account_email: String,
    pub subject: String,
    pub from_email: String,
    pub actions_planned: Vec<String>,
    pub applied: bool,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunRulesReport {
    pub dry_run: bool,
    pub rules_evaluated: usize,
    pub messages_scanned: usize,
    pub matches: Vec<RuleMatchPreview>,
    pub applied_count: usize,
    pub error_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncReport {
    pub accounts: Vec<AccountSyncResult>,
    pub total_new_messages: usize,
    pub synced_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MailboxStats {
    pub total_accounts: u64,
    pub total_folders: u64,
    pub total_messages: u64,
    pub unread_messages: u64,
    pub unread_inbox: u64,
    pub starred_messages: u64,
    pub total_drafts: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InboxSummary {
    pub stats: MailboxStats,
    pub accounts: Vec<AccountWithStats>,
    pub recent_unread: Vec<MessageSummary>,
    pub generated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgyStatus {
    pub installed: bool,
    pub agy_path: Option<String>,
    pub agy_version: Option<String>,
    pub relay_cli_path: Option<String>,
    pub mcp_registered: bool,
    pub mcp_add_command: String,
    pub mcp_config_snippet: String,
}

pub const DEFAULT_AGY_MODEL: &str = "gemini-helium";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppSettings {
    #[serde(default = "default_true")]
    pub update_check_on_startup: bool,
    #[serde(default = "default_update_interval")]
    pub update_check_interval_minutes: u64,
    #[serde(default = "default_sync_interval")]
    pub sync_interval_minutes: u64,
    #[serde(default = "default_initial_sync_limit")]
    pub initial_sync_limit: usize,
    #[serde(default = "default_theme")]
    pub theme: String,
    #[serde(default)]
    pub mcp_allow_send: bool,
    #[serde(default)]
    pub mcp_allow_delete: bool,
    #[serde(default = "default_agy_model")]
    pub agy_default_model: Option<String>,
    #[serde(default)]
    pub agy_path: Option<String>,
}

fn default_true() -> bool {
    true
}

fn default_update_interval() -> u64 {
    30
}

fn default_sync_interval() -> u64 {
    5
}

fn default_initial_sync_limit() -> usize {
    100
}

fn default_theme() -> String {
    "system".to_string()
}

fn default_agy_model() -> Option<String> {
    Some(DEFAULT_AGY_MODEL.to_string())
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            update_check_on_startup: true,
            update_check_interval_minutes: 30,
            sync_interval_minutes: 5,
            initial_sync_limit: 100,
            theme: "system".to_string(),
            mcp_allow_send: false,
            mcp_allow_delete: false,
            agy_default_model: default_agy_model(),
            agy_path: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgyChatReply {
    pub conversation_id: Option<String>,
    pub response: String,
    pub duration_seconds: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AgyStreamEvent {
    Status {
        request_id: String,
        message: String,
    },
    Init {
        request_id: String,
        conversation_id: String,
        model: Option<String>,
    },
    ToolUpdate {
        request_id: String,
        step_index: u64,
        state: String,
        tool_name: String,
        label: String,
        duration_seconds: Option<f64>,
        error: Option<String>,
    },
    TextDelta {
        request_id: String,
        delta: String,
    },
}
