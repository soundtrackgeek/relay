mod commands;
mod updater;

use relay_core::RelayEngine;
use std::collections::HashMap;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager};
use tokio::sync::Notify;

pub struct AppState {
    pub engine: Arc<RelayEngine>,
    pub updater: updater::UpdaterState,
    pub sync_notify: Arc<Notify>,
    pub active_agy_requests: Arc<Mutex<HashMap<String, relay_core::agy::AgyCancelHandle>>>,
    /// Request id and cancel flag of the latest server search.
    pub active_search: Mutex<Option<(String, Arc<AtomicBool>)>>,
}

const SYNC_EVENT_NAME: &str = "relay://sync-complete";

fn spawn_sync_scheduler(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        let notify = app.state::<AppState>().sync_notify.clone();
        loop {
            let interval_mins = app
                .state::<AppState>()
                .engine
                .get_settings()
                .map(|s| s.sync_interval_minutes)
                .unwrap_or(5);

            if interval_mins == 0 {
                notify.notified().await;
                continue;
            }

            tokio::select! {
                _ = tokio::time::sleep(Duration::from_secs(interval_mins.saturating_mul(60))) => {
                    let engine = app.state::<AppState>().engine.clone();
                    if let Ok(accounts) = engine.list_accounts() {
                        if !accounts.is_empty() {
                            if let Ok(report) = engine.sync_all(None).await {
                                let _ = app.emit(SYNC_EVENT_NAME, &report);
                            }
                        }
                    }
                }
                _ = notify.notified() => {
                    // Re-read interval on settings change.
                }
            }
        }
    });
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let engine = Arc::new(RelayEngine::open(None).expect("failed to initialize RelayEngine"));
    let sync_notify = Arc::new(Notify::new());

    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_process::init())
        .setup(move |app| {
            let pubkey = updater::configured_signing_pubkey(app.handle());
            let can_auto_install = pubkey.is_some();

            if let Some(pk) = pubkey {
                app.handle()
                    .plugin(tauri_plugin_updater::Builder::new().pubkey(pk).build())?;
            }

            app.manage(AppState {
                engine: engine.clone(),
                updater: updater::UpdaterState::new(can_auto_install),
                sync_notify: sync_notify.clone(),
                active_agy_requests: Arc::new(Mutex::new(HashMap::new())),
                active_search: Mutex::new(None),
            });

            updater::spawn_update_scheduler(app.handle().clone());
            spawn_sync_scheduler(app.handle().clone());
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_app_info,
            commands::list_accounts,
            commands::add_account,
            commands::test_account_input,
            commands::test_account_connection,
            commands::remove_account,
            commands::start_gmail_oauth,
            commands::list_folders,
            commands::create_folder,
            commands::rename_folder,
            commands::delete_folder,
            commands::list_rules,
            commands::create_rule,
            commands::update_rule,
            commands::delete_rule,
            commands::run_rules,
            commands::sync_all,
            commands::sync_account,
            commands::list_messages,
            commands::get_message,
            commands::get_thread,
            commands::search_messages,
            commands::search_server,
            commands::cancel_server_search,
            commands::mark_message,
            commands::archive_message,
            commands::move_message,
            commands::delete_message,
            commands::save_attachment,
            commands::send_email,
            commands::list_drafts,
            commands::save_draft,
            commands::delete_draft,
            commands::get_settings,
            commands::update_settings,
            commands::get_agy_status,
            commands::register_agy_mcp,
            commands::ask_agy,
            commands::ask_agy_chat,
            commands::cancel_agy_chat,
            commands::summarize_message_with_agy,
            commands::draft_reply_with_agy,
            commands::get_update_status,
            commands::check_for_update,
            commands::install_update,
        ])
        .run(tauri::generate_context!())
        .expect("error while running Relay application");
}
