export type ProviderKind = "gmail" | "yahoo" | "custom";
export type AuthMethod = "app_password" | "oauth2";
export type FolderRole =
  | "inbox"
  | "sent"
  | "drafts"
  | "trash"
  | "spam"
  | "archive"
  | "starred"
  | "all_mail"
  | "custom";

export interface Account {
  id: string;
  email: string;
  display_name: string;
  provider: ProviderKind;
  auth_method: AuthMethod;
  imap_host: string;
  imap_port: number;
  smtp_host: string;
  smtp_port: number;
  smtp_use_ssl: boolean;
  auto_saves_sent: boolean;
  oauth_client_id: string | null;
  last_synced_at: string | null;
  last_sync_error: string | null;
  created_at: string;
}

export interface AccountWithStats extends Account {
  unread_count: number;
  total_messages: number;
  folder_count: number;
}

export interface NewAccountInput {
  email: string;
  display_name?: string;
  provider: ProviderKind;
  auth_method: AuthMethod;
  password?: string;
  oauth_refresh_token?: string;
  oauth_client_id?: string;
  oauth_client_secret?: string;
  imap_host?: string;
  imap_port?: number;
  smtp_host?: string;
  smtp_port?: number;
  smtp_use_ssl?: boolean;
}

export interface Folder {
  id: string;
  account_id: string;
  remote_name: string;
  display_name: string;
  role: FolderRole;
  delimiter: string;
  uid_validity: number | null;
  last_synced_uid: number;
  unread_count: number;
}

export interface MessageSummary {
  id: string;
  account_id: string;
  account_email: string;
  account_provider: ProviderKind;
  folder_id: string;
  folder_name: string;
  folder_role: FolderRole;
  uid: number;
  message_id_header: string | null;
  thread_id: string;
  subject: string;
  from_name: string;
  from_email: string;
  to_addrs: string[];
  date_ts: number;
  date_iso: string;
  snippet: string;
  is_read: boolean;
  is_starred: boolean;
  is_answered: boolean;
  has_attachments: boolean;
  size_bytes: number;
}

export interface AttachmentMeta {
  id: string;
  message_id: string;
  part_index: number;
  filename: string;
  content_type: string;
  size_bytes: number;
  content_id: string | null;
  is_inline: boolean;
}

export interface MessageDetail extends MessageSummary {
  cc_addrs: string[];
  reply_to: string | null;
  in_reply_to: string | null;
  references_header: string | null;
  body_text: string;
  body_html: string | null;
  attachments: AttachmentMeta[];
}

export interface Draft {
  id: string;
  account_id: string;
  to_addrs: string[];
  cc_addrs: string[];
  bcc_addrs: string[];
  subject: string;
  body_text: string;
  in_reply_to: string | null;
  references_header: string | null;
  created_at: string;
  updated_at: string;
}

export interface SaveDraftInput {
  id?: string | null;
  account_id: string;
  to_addrs: string[];
  cc_addrs: string[];
  bcc_addrs: string[];
  subject: string;
  body_text: string;
  in_reply_to?: string | null;
  references_header?: string | null;
}

export interface SendEmailInput {
  account_id: string;
  to_addrs: string[];
  cc_addrs: string[];
  bcc_addrs: string[];
  subject: string;
  body_text: string;
  body_html?: string | null;
  in_reply_to?: string | null;
  references_header?: string | null;
  dry_run?: boolean;
  draft_id?: string | null;
}

export interface SendEmailResult {
  sent: boolean;
  dry_run: boolean;
  account_email: string;
  to_addrs: string[];
  subject: string;
  message: string;
}

export interface MessageFilter {
  account_id?: string;
  folder_id?: string;
  folder_role?: FolderRole;
  folder_name?: string;
  unread_only?: boolean;
  starred_only?: boolean;
  from?: string;
  since?: string;
  limit?: number;
  offset?: number;
}

export interface SearchRequest {
  query: string;
  account_id?: string;
  folder_id?: string;
  folder_role?: FolderRole;
  folder_name?: string;
  unread_only?: boolean;
  starred_only?: boolean;
  include_ids?: string[];
  limit?: number;
  offset?: number;
}

export interface ServerSearchResult {
  account_email: string;
  message_ids: string[];
  folders_searched: number;
  truncated: boolean;
  errors: string[];
}

export interface SearchHitsEvent {
  request_id: string;
  message_ids: string[];
}

export interface AccountSyncResult {
  account_id: string;
  email: string;
  folders_synced: number;
  new_messages: number;
  flags_updated: number;
  rules_applied?: number;
  error: string | null;
}

export type RuleMatchMode = "all" | "any";

export interface RuleConditions {
  from_contains?: string | null;
  to_contains?: string | null;
  subject_contains?: string | null;
  body_contains?: string | null;
  has_attachments?: boolean | null;
  source_folder_role?: FolderRole | null;
}

export interface RuleActions {
  move_to_folder?: string | null;
  archive?: boolean;
  mark_read?: boolean;
  mark_starred?: boolean;
  move_to_trash?: boolean;
}

export interface EmailRule {
  id: string;
  name: string;
  account_id: string | null;
  enabled: boolean;
  priority: number;
  stop_processing: boolean;
  match_mode: RuleMatchMode;
  conditions: RuleConditions;
  actions: RuleActions;
  created_at: string;
  updated_at: string;
}

export interface CreateRuleInput {
  name: string;
  account_id?: string | null;
  enabled?: boolean;
  priority?: number;
  stop_processing?: boolean;
  match_mode?: RuleMatchMode;
  conditions: RuleConditions;
  actions: RuleActions;
}

export interface UpdateRuleInput {
  name?: string;
  account_id?: string | null;
  enabled?: boolean;
  priority?: number;
  stop_processing?: boolean;
  match_mode?: RuleMatchMode;
  conditions?: RuleConditions;
  actions?: RuleActions;
}

export interface RuleMatchPreview {
  rule_id: string;
  rule_name: string;
  message_id: string;
  account_email: string;
  subject: string;
  from_email: string;
  actions_planned: string[];
  applied: boolean;
  error: string | null;
}

export interface RunRulesReport {
  dry_run: boolean;
  rules_evaluated: number;
  messages_scanned: number;
  matches: RuleMatchPreview[];
  applied_count: number;
  error_count: number;
}

export interface SyncReport {
  accounts: AccountSyncResult[];
  total_new_messages: number;
  synced_at: string;
}

export interface AppSettings {
  update_check_on_startup: boolean;
  update_check_interval_minutes: number;
  sync_interval_minutes: number;
  initial_sync_limit: number;
  theme: "system" | "light" | "dark";
  mcp_allow_send: boolean;
  mcp_allow_delete: boolean;
  agy_default_model: string | null;
  agy_path: string | null;
}

export interface AgyStatus {
  installed: boolean;
  agy_path: string | null;
  agy_version: string | null;
  relay_cli_path: string | null;
  mcp_registered: boolean;
  mcp_add_command: string;
  mcp_config_snippet: string;
}

export type UpdateStateKind =
  | "idle"
  | "checking"
  | "up_to_date"
  | "available"
  | "downloading"
  | "installing"
  | "error";

export interface UpdateStatus {
  state: UpdateStateKind;
  current_version: string;
  latest_version: string | null;
  release_notes: string | null;
  release_date: string | null;
  download_url: string | null;
  can_auto_install: boolean;
  last_checked_at: string | null;
  progress_percent: number | null;
  message: string | null;
  error: string | null;
}

export interface AppInfo {
  version: string;
  data_dir: string;
  signing_configured: boolean;
}

export interface SelectedView {
  kind: "unified_inbox" | "starred" | "drafts" | "folder";
  accountId?: string;
  folderId?: string;
  folderName?: string;
  folderRole?: FolderRole;
  label: string;
}

export interface ComposeSeed {
  accountId?: string;
  draftId?: string | null;
  to?: string;
  cc?: string;
  bcc?: string;
  subject?: string;
  body?: string;
  inReplyTo?: string | null;
  referencesHeader?: string | null;
}

export interface AgyChatReply {
  conversation_id: string | null;
  response: string;
  duration_seconds: number | null;
}

export type AgyStreamEvent =
  | {
      kind: "status";
      request_id: string;
      message: string;
    }
  | {
      kind: "init";
      request_id: string;
      conversation_id: string;
      model: string | null;
    }
  | {
      kind: "tool_update";
      request_id: string;
      step_index: number;
      state: string;
      tool_name: string;
      label: string;
      duration_seconds: number | null;
      error: string | null;
    }
  | {
      kind: "text_delta";
      request_id: string;
      delta: string;
    };
