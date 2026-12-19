import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { openUrl } from "@tauri-apps/plugin-opener";
import type {
  Account,
  AccountSyncResult,
  AccountWithStats,
  AgyStatus,
  AppInfo,
  AppSettings,
  Draft,
  Folder,
  MessageDetail,
  MessageFilter,
  MessageSummary,
  NewAccountInput,
  SaveDraftInput,
  SearchRequest,
  SendEmailInput,
  SendEmailResult,
  SyncReport,
  UpdateStatus,
} from "../types/relay";

export const api = {
  getAppInfo: () => invoke<AppInfo>("get_app_info"),

  // Accounts
  listAccounts: () => invoke<AccountWithStats[]>("list_accounts"),
  addAccount: (input: NewAccountInput) => invoke<Account>("add_account", { input }),
  testAccountInput: (input: NewAccountInput) =>
    invoke<number>("test_account_input", { input }),
  testAccountConnection: (accountId: string) =>
    invoke<number>("test_account_connection", { accountId }),
  removeAccount: (accountId: string) =>
    invoke<boolean>("remove_account", { accountId }),
  startGmailOAuth: (
    clientId: string,
    clientSecret?: string,
    loginHint?: string,
  ) =>
    invoke<string | null>("start_gmail_oauth", {
      clientId,
      clientSecret: clientSecret || null,
      loginHint: loginHint || null,
    }),

  // Folders & Sync
  listFolders: (accountId?: string) =>
    invoke<Folder[]>("list_folders", { accountId: accountId || null }),
  syncAll: (limit?: number) =>
    invoke<SyncReport>("sync_all", { limit: limit ?? null }),
  syncAccount: (accountId: string, folder?: string, limit?: number) =>
    invoke<AccountSyncResult>("sync_account", {
      accountId,
      folder: folder ?? null,
      limit: limit ?? null,
    }),

  // Messages & Search
  listMessages: (filter: MessageFilter) =>
    invoke<MessageSummary[]>("list_messages", { filter }),
  getMessage: (messageId: string) =>
    invoke<MessageDetail>("get_message", { messageId }),
  getThread: (messageId: string) =>
    invoke<MessageDetail[]>("get_thread", { messageId }),
  searchMessages: (request: SearchRequest) =>
    invoke<MessageSummary[]>("search_messages", { request }),
  markMessage: (
    messageId: string,
    isRead?: boolean,
    isStarred?: boolean,
  ) =>
    invoke<void>("mark_message", {
      messageId,
      isRead: isRead ?? null,
      isStarred: isStarred ?? null,
    }),
  archiveMessage: (messageId: string) =>
    invoke<void>("archive_message", { messageId }),
  moveMessage: (messageId: string, destFolder: string) =>
    invoke<void>("move_message", { messageId, destFolder }),
  deleteMessage: (messageId: string, permanent = false) =>
    invoke<void>("delete_message", { messageId, permanent }),
  saveAttachment: (messageId: string, partIndex: number) =>
    invoke<string>("save_attachment", { messageId, partIndex }),

  // Compose & Drafts
  sendEmail: (input: SendEmailInput) =>
    invoke<SendEmailResult>("send_email", { input }),
  listDrafts: (accountId?: string) =>
    invoke<Draft[]>("list_drafts", { accountId: accountId || null }),
  saveDraft: (input: SaveDraftInput) => invoke<Draft>("save_draft", { input }),
  deleteDraft: (draftId: string) =>
    invoke<boolean>("delete_draft", { draftId }),

  // Settings
  getSettings: () => invoke<AppSettings>("get_settings"),
  updateSettings: (settings: AppSettings) =>
    invoke<AppSettings>("update_settings", { settings }),

  // AI / agy
  getAgyStatus: () => invoke<AgyStatus>("get_agy_status"),
  registerAgyMcp: () => invoke<string>("register_agy_mcp"),
  askAgy: (prompt: string, model?: string) =>
    invoke<string>("ask_agy", { prompt, model: model || null }),
  summarizeMessageWithAgy: (messageId: string) =>
    invoke<string>("summarize_message_with_agy", { messageId }),
  draftReplyWithAgy: (messageId: string, instructions?: string) =>
    invoke<string>("draft_reply_with_agy", {
      messageId,
      instructions: instructions || null,
    }),

  // Updater
  getUpdateStatus: () => invoke<UpdateStatus>("get_update_status"),
  checkForUpdate: () => invoke<UpdateStatus>("check_for_update"),
  installUpdate: () => invoke<void>("install_update"),

  // Events & external links
  onUpdateStatus: (handler: (status: UpdateStatus) => void): Promise<UnlistenFn> =>
    listen<UpdateStatus>("relay://update-status", (e) => handler(e.payload)),
  onSyncComplete: (handler: (report: SyncReport) => void): Promise<UnlistenFn> =>
    listen<SyncReport>("relay://sync-complete", (e) => handler(e.payload)),
  openExternal: (url: string) => openUrl(url),
};
