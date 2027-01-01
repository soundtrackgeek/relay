use crate::updater::{self, UpdateStatus};
use crate::AppState;
use relay_core::{
    agy::AgyCancelHandle, oauth, Account, AccountSyncResult, AccountWithStats, AgyChatReply,
    AgyStatus, AppSettings, CreateRuleInput, Draft, EmailRule, Folder, MessageDetail,
    MessageFilter, MessageSummary, NewAccountInput, RunRulesReport, SaveDraftInput, SearchRequest,
    SendEmailInput, SendEmailResult, ServerSearchResult, SyncReport, UpdateRuleInput,
};
use serde::Serialize;
use std::fs;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tauri::{AppHandle, Emitter, State};
use tauri_plugin_opener::OpenerExt;

const SEARCH_HITS_EVENT: &str = "relay://search-hits";
const AGY_STREAM_EVENT: &str = "relay://agy-stream";

#[derive(Debug, Clone, Serialize)]
pub struct AppInfo {
    pub version: String,
    pub data_dir: String,
    pub signing_configured: bool,
}

#[tauri::command]
pub fn get_app_info(app: AppHandle, state: State<'_, AppState>) -> AppInfo {
    AppInfo {
        version: env!("CARGO_PKG_VERSION").to_string(),
        data_dir: state.engine.paths.data_dir.to_string_lossy().into_owned(),
        signing_configured: updater::configured_signing_pubkey(&app).is_some(),
    }
}

// -------------------------------------------------------------------------
// Accounts
// -------------------------------------------------------------------------

#[tauri::command]
pub fn list_accounts(state: State<'_, AppState>) -> Result<Vec<AccountWithStats>, String> {
    state.engine.list_accounts().map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn add_account(
    input: NewAccountInput,
    state: State<'_, AppState>,
) -> Result<Account, String> {
    state
        .engine
        .add_account(input)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn test_account_input(
    input: NewAccountInput,
    state: State<'_, AppState>,
) -> Result<usize, String> {
    state
        .engine
        .test_connection_input(&input)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn test_account_connection(
    account_id: String,
    state: State<'_, AppState>,
) -> Result<usize, String> {
    state
        .engine
        .test_account_connection(&account_id)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn remove_account(account_id: String, state: State<'_, AppState>) -> Result<bool, String> {
    state
        .engine
        .remove_account(&account_id)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn start_gmail_oauth(
    app: AppHandle,
    client_id: String,
    client_secret: Option<String>,
    login_hint: Option<String>,
) -> Result<Option<String>, String> {
    let app_clone = app.clone();
    let tokens = oauth::run_gmail_oauth_flow(
        &client_id,
        client_secret.as_deref(),
        login_hint.as_deref(),
        move |url| {
            app_clone
                .opener()
                .open_url(url, None::<&str>)
                .map_err(|e| relay_core::RelayError::Auth(format!("Failed to open browser: {e}")))
        },
    )
    .await
    .map_err(|e| e.to_string())?;
    Ok(tokens.refresh_token)
}

// -------------------------------------------------------------------------
// Folders & Sync
// -------------------------------------------------------------------------

#[tauri::command]
pub fn list_folders(
    account_id: Option<String>,
    state: State<'_, AppState>,
) -> Result<Vec<Folder>, String> {
    state
        .engine
        .list_folders(account_id.as_deref())
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn create_folder(
    account_id: String,
    name: String,
    state: State<'_, AppState>,
) -> Result<Folder, String> {
    state
        .engine
        .create_folder(&account_id, &name)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn rename_folder(
    account_id: String,
    folder: String,
    new_name: String,
    state: State<'_, AppState>,
) -> Result<Folder, String> {
    state
        .engine
        .rename_folder(&account_id, &folder, &new_name)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn delete_folder(
    account_id: String,
    folder: String,
    state: State<'_, AppState>,
) -> Result<bool, String> {
    state
        .engine
        .delete_folder(&account_id, &folder)
        .await
        .map_err(|e| e.to_string())
}

// -------------------------------------------------------------------------
// Rules (automated email filters)
// -------------------------------------------------------------------------

#[tauri::command]
pub fn list_rules(
    account_id: Option<String>,
    state: State<'_, AppState>,
) -> Result<Vec<EmailRule>, String> {
    state
        .engine
        .list_rules(account_id.as_deref())
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn create_rule(
    input: CreateRuleInput,
    state: State<'_, AppState>,
) -> Result<EmailRule, String> {
    state.engine.create_rule(input).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn update_rule(
    rule_id: String,
    input: UpdateRuleInput,
    state: State<'_, AppState>,
) -> Result<EmailRule, String> {
    state
        .engine
        .update_rule(&rule_id, input)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn delete_rule(rule_id: String, state: State<'_, AppState>) -> Result<bool, String> {
    state.engine.delete_rule(&rule_id).map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn run_rules(
    rule_id: Option<String>,
    account_id: Option<String>,
    dry_run: bool,
    limit: Option<usize>,
    state: State<'_, AppState>,
) -> Result<RunRulesReport, String> {
    state
        .engine
        .run_rules(rule_id.as_deref(), account_id.as_deref(), dry_run, limit)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn sync_all(
    limit: Option<usize>,
    state: State<'_, AppState>,
) -> Result<SyncReport, String> {
    state.engine.sync_all(limit).await.map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn sync_account(
    account_id: String,
    folder: Option<String>,
    limit: Option<usize>,
    state: State<'_, AppState>,
) -> Result<AccountSyncResult, String> {
    Ok(state
        .engine
        .sync_account(&account_id, folder.as_deref(), limit)
        .await)
}

// -------------------------------------------------------------------------
// Messages & Search
// -------------------------------------------------------------------------

#[tauri::command]
pub fn list_messages(
    filter: MessageFilter,
    state: State<'_, AppState>,
) -> Result<Vec<MessageSummary>, String> {
    state
        .engine
        .list_messages(filter)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn get_message(
    message_id: String,
    state: State<'_, AppState>,
) -> Result<MessageDetail, String> {
    state
        .engine
        .get_message(&message_id)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn get_thread(
    message_id: String,
    state: State<'_, AppState>,
) -> Result<Vec<MessageDetail>, String> {
    state
        .engine
        .get_thread(&message_id)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn search_messages(
    request: SearchRequest,
    state: State<'_, AppState>,
) -> Result<Vec<MessageSummary>, String> {
    state
        .engine
        .search_messages(request)
        .map_err(|e| e.to_string())
}

#[derive(Debug, Clone, Serialize)]
struct SearchHits {
    request_id: String,
    message_ids: Vec<String>,
}

/// Search the mail servers. Only one search runs at a time: starting another cancels it.
#[tauri::command]
pub async fn search_server(
    request_id: String,
    request: SearchRequest,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<Vec<ServerSearchResult>, String> {
    let cancelled = Arc::new(AtomicBool::new(false));
    if let Ok(mut active) = state.active_search.lock() {
        if let Some((_, previous)) = active.replace((request_id.clone(), cancelled.clone())) {
            previous.store(true, Ordering::Relaxed);
        }
    }
    state
        .engine
        .search_server(request, cancelled, move |ids| {
            let _ = app.emit(
                SEARCH_HITS_EVENT,
                SearchHits {
                    request_id: request_id.clone(),
                    message_ids: ids.to_vec(),
                },
            );
        })
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn cancel_server_search(request_id: String, state: State<'_, AppState>) {
    if let Ok(active) = state.active_search.lock() {
        if let Some((id, cancelled)) = active.as_ref() {
            if *id == request_id {
                cancelled.store(true, Ordering::Relaxed);
            }
        }
    }
}

#[tauri::command]
pub async fn mark_message(
    message_id: String,
    is_read: Option<bool>,
    is_starred: Option<bool>,
    state: State<'_, AppState>,
) -> Result<(), String> {
    state
        .engine
        .mark_message(&message_id, is_read, is_starred)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn archive_message(
    message_id: String,
    state: State<'_, AppState>,
) -> Result<(), String> {
    state
        .engine
        .archive_message(&message_id)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn move_message(
    message_id: String,
    dest_folder: String,
    state: State<'_, AppState>,
) -> Result<(), String> {
    state
        .engine
        .move_message(&message_id, &dest_folder)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn delete_message(
    message_id: String,
    permanent: bool,
    state: State<'_, AppState>,
) -> Result<(), String> {
    state
        .engine
        .delete_message(&message_id, permanent)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn save_attachment(
    message_id: String,
    part_index: usize,
    state: State<'_, AppState>,
) -> Result<String, String> {
    let data = state
        .engine
        .download_attachment(&message_id, part_index)
        .await
        .map_err(|e| e.to_string())?;
    let downloads = dirs::download_dir()
        .or_else(dirs::home_dir)
        .ok_or_else(|| "Could not locate Downloads directory".to_string())?;
    fs::create_dir_all(&downloads).map_err(|e| e.to_string())?;
    let safe_name = data
        .filename
        .replace(['/', '\\', ':', '*', '?', '"', '<', '>', '|'], "_");
    let target = downloads.join(&safe_name);
    fs::write(&target, &data.bytes).map_err(|e| e.to_string())?;
    Ok(target.to_string_lossy().into_owned())
}

// -------------------------------------------------------------------------
// Compose & Drafts
// -------------------------------------------------------------------------

#[tauri::command]
pub async fn send_email(
    input: SendEmailInput,
    state: State<'_, AppState>,
) -> Result<SendEmailResult, String> {
    state
        .engine
        .send_email(input)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn list_drafts(
    account_id: Option<String>,
    state: State<'_, AppState>,
) -> Result<Vec<Draft>, String> {
    state
        .engine
        .list_drafts(account_id.as_deref())
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn save_draft(input: SaveDraftInput, state: State<'_, AppState>) -> Result<Draft, String> {
    state.engine.save_draft(input).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn delete_draft(draft_id: String, state: State<'_, AppState>) -> Result<bool, String> {
    state
        .engine
        .delete_draft(&draft_id)
        .map_err(|e| e.to_string())
}

// -------------------------------------------------------------------------
// Settings
// -------------------------------------------------------------------------

#[tauri::command]
pub fn get_settings(state: State<'_, AppState>) -> Result<AppSettings, String> {
    state.engine.get_settings().map_err(|e| e.to_string())
}

#[tauri::command]
pub fn update_settings(
    settings: AppSettings,
    state: State<'_, AppState>,
) -> Result<AppSettings, String> {
    let saved = state
        .engine
        .update_settings(&settings)
        .map_err(|e| e.to_string())?;
    state.updater.reschedule_notify.notify_waiters();
    state.sync_notify.notify_waiters();
    Ok(saved)
}

// -------------------------------------------------------------------------
// AI / `agy` integration
// -------------------------------------------------------------------------

#[tauri::command]
pub fn get_agy_status(state: State<'_, AppState>) -> Result<AgyStatus, String> {
    state.engine.get_agy_status().map_err(|e| e.to_string())
}

#[tauri::command]
pub fn register_agy_mcp(state: State<'_, AppState>) -> Result<String, String> {
    state
        .engine
        .register_agy_mcp(None)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn ask_agy(
    prompt: String,
    model: Option<String>,
    state: State<'_, AppState>,
) -> Result<String, String> {
    state
        .engine
        .ask_agy(&prompt, model)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn ask_agy_chat(
    request_id: String,
    prompt: String,
    conversation_id: Option<String>,
    model: Option<String>,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<AgyChatReply, String> {
    let cancel = AgyCancelHandle::new();
    if let Ok(mut map) = state.active_agy_requests.lock() {
        map.insert(request_id.clone(), cancel.clone());
    }

    let app_clone = app.clone();
    let res = state
        .engine
        .ask_agy_streaming(
            &prompt,
            model,
            conversation_id,
            &request_id,
            Some(cancel),
            move |ev| {
                let _ = app_clone.emit(AGY_STREAM_EVENT, &ev);
            },
        )
        .await
        .map_err(|e| e.to_string());

    if let Ok(mut map) = state.active_agy_requests.lock() {
        map.remove(&request_id);
    }
    res
}

#[tauri::command]
pub fn cancel_agy_chat(request_id: String, state: State<'_, AppState>) -> bool {
    if let Ok(mut map) = state.active_agy_requests.lock() {
        if let Some(handle) = map.remove(&request_id) {
            handle.cancel();
            return true;
        }
    }
    false
}

#[tauri::command]
pub async fn summarize_message_with_agy(
    message_id: String,
    state: State<'_, AppState>,
) -> Result<String, String> {
    let msg = state
        .engine
        .get_message(&message_id)
        .map_err(|e| e.to_string())?;
    let body_excerpt: String = msg.body_text.chars().take(24000).collect();
    let prompt = format!(
        "Summarize this email concisely with bullet points for key facts, deadlines, and suggested action items:\n\nFrom: {} <{}>\nTo: {}\nSubject: {}\nDate: {}\n\n{}",
        msg.summary.from_name,
        msg.summary.from_email,
        msg.summary.to_addrs.join(", "),
        msg.summary.subject,
        msg.summary.date_iso,
        body_excerpt
    );
    state
        .engine
        .ask_agy(&prompt, None)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn draft_reply_with_agy(
    message_id: String,
    instructions: Option<String>,
    state: State<'_, AppState>,
) -> Result<String, String> {
    let msg = state
        .engine
        .get_message(&message_id)
        .map_err(|e| e.to_string())?;
    let body_excerpt: String = msg.body_text.chars().take(24000).collect();
    let guidance = instructions
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "Be polite, clear, and concise.".to_string());
    let prompt = format!(
        "Draft a plain-text email reply body only (no subject line, no markdown fences, no commentary). Guidance: {guidance}\n\nOriginal email:\nFrom: {} <{}>\nSubject: {}\n\n{}",
        msg.summary.from_name,
        msg.summary.from_email,
        msg.summary.subject,
        body_excerpt
    );
    state
        .engine
        .ask_agy(&prompt, None)
        .await
        .map_err(|e| e.to_string())
}

// -------------------------------------------------------------------------
// Updater
// -------------------------------------------------------------------------

#[tauri::command]
pub fn get_update_status(state: State<'_, AppState>) -> UpdateStatus {
    state.updater.get_status()
}

#[tauri::command]
pub async fn check_for_update(app: AppHandle) -> UpdateStatus {
    updater::check_for_update_now(&app).await
}

#[tauri::command]
pub async fn install_update(app: AppHandle) -> Result<(), String> {
    updater::install_available_update(&app).await
}
