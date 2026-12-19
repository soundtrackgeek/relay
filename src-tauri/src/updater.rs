use chrono::Utc;
use serde::{Deserialize, Serialize};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_updater::UpdaterExt;
use tokio::sync::Notify;
use url::Url;

pub const UPDATER_ENDPOINT: &str =
    "https://github.com/soundtrackgeek/relay/releases/latest/download/latest.json";
pub const GITHUB_RELEASES_API: &str =
    "https://api.github.com/repos/soundtrackgeek/relay/releases/latest";
pub const UPDATE_EVENT_NAME: &str = "relay://update-status";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateStatus {
    /// idle | checking | up_to_date | available | downloading | installing | error
    pub state: String,
    pub current_version: String,
    pub latest_version: Option<String>,
    pub release_notes: Option<String>,
    pub release_date: Option<String>,
    pub download_url: Option<String>,
    pub can_auto_install: bool,
    pub last_checked_at: Option<String>,
    pub progress_percent: Option<u8>,
    pub message: Option<String>,
    pub error: Option<String>,
}

impl UpdateStatus {
    pub fn initial(can_auto_install: bool) -> Self {
        Self {
            state: "idle".to_string(),
            current_version: env!("CARGO_PKG_VERSION").to_string(),
            latest_version: None,
            release_notes: None,
            release_date: None,
            download_url: None,
            can_auto_install,
            last_checked_at: None,
            progress_percent: None,
            message: None,
            error: None,
        }
    }
}

pub struct UpdaterState {
    pub status: Mutex<UpdateStatus>,
    pub reschedule_notify: Arc<Notify>,
}

impl UpdaterState {
    pub fn new(can_auto_install: bool) -> Self {
        Self {
            status: Mutex::new(UpdateStatus::initial(can_auto_install)),
            reschedule_notify: Arc::new(Notify::new()),
        }
    }

    pub fn get_status(&self) -> UpdateStatus {
        self.status
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    fn set_and_emit(&self, app: &AppHandle, next: UpdateStatus) -> UpdateStatus {
        {
            let mut guard = self.status.lock().unwrap_or_else(|e| e.into_inner());
            *guard = next.clone();
        }
        let _ = app.emit(UPDATE_EVENT_NAME, &next);
        next
    }
}

pub fn configured_signing_pubkey(app: &AppHandle) -> Option<String> {
    if let Some(pk) = option_env!("TAURI_SIGNING_PUBLIC_KEY") {
        let trimmed = pk.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_string());
        }
    }

    let plugins = &app.config().plugins.0;
    if let Some(updater_cfg) = plugins.get("updater") {
        if let Some(pk) = updater_cfg.get("pubkey").and_then(|v| v.as_str()) {
            let trimmed = pk.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
    }

    None
}

#[derive(Deserialize)]
struct GitHubRelease {
    tag_name: String,
    body: Option<String>,
    published_at: Option<String>,
    html_url: String,
    #[serde(default)]
    assets: Vec<GitHubAsset>,
}

#[derive(Deserialize)]
struct GitHubAsset {
    name: String,
    browser_download_url: String,
}

pub async fn check_for_update_now(app: &AppHandle) -> UpdateStatus {
    let state = app.state::<crate::AppState>();
    let pubkey = configured_signing_pubkey(app);
    let can_auto_install = pubkey.is_some();
    let current = env!("CARGO_PKG_VERSION").to_string();

    let mut checking = state.updater.get_status();
    checking.state = "checking".to_string();
    checking.can_auto_install = can_auto_install;
    checking.error = None;
    checking.message = Some("Checking GitHub Releases for updates…".to_string());
    checking.progress_percent = None;
    state.updater.set_and_emit(app, checking);

    let now = Utc::now().to_rfc3339();
    let result = if let Some(pk) = pubkey {
        check_signed_update(app, &pk, &current, &now).await
    } else {
        check_github_release_fallback(&current, &now).await
    };

    state.updater.set_and_emit(app, result)
}

async fn check_signed_update(
    app: &AppHandle,
    pubkey: &str,
    current: &str,
    checked_at: &str,
) -> UpdateStatus {
    let endpoint = match Url::parse(UPDATER_ENDPOINT) {
        Ok(u) => u,
        Err(e) => {
            return UpdateStatus {
                state: "error".to_string(),
                current_version: current.to_string(),
                latest_version: None,
                release_notes: None,
                release_date: None,
                download_url: None,
                can_auto_install: true,
                last_checked_at: Some(checked_at.to_string()),
                progress_percent: None,
                message: None,
                error: Some(format!("Invalid updater endpoint URL: {e}")),
            };
        }
    };

    let updater = match app
        .updater_builder()
        .pubkey(pubkey)
        .endpoints(vec![endpoint])
        .and_then(|b| b.build())
    {
        Ok(u) => u,
        Err(e) => {
            return UpdateStatus {
                state: "error".to_string(),
                current_version: current.to_string(),
                latest_version: None,
                release_notes: None,
                release_date: None,
                download_url: None,
                can_auto_install: true,
                last_checked_at: Some(checked_at.to_string()),
                progress_percent: None,
                message: None,
                error: Some(format!("Failed to initialize updater: {e}")),
            };
        }
    };

    match updater.check().await {
        Ok(Some(update)) => UpdateStatus {
            state: "available".to_string(),
            current_version: current.to_string(),
            latest_version: Some(update.version.clone()),
            release_notes: update.body.clone(),
            release_date: update.date.map(|d| d.to_string()),
            download_url: Some(update.download_url.to_string()),
            can_auto_install: true,
            last_checked_at: Some(checked_at.to_string()),
            progress_percent: None,
            message: Some(format!("Update v{} is ready to install.", update.version)),
            error: None,
        },
        Ok(None) => UpdateStatus {
            state: "up_to_date".to_string(),
            current_version: current.to_string(),
            latest_version: Some(current.to_string()),
            release_notes: None,
            release_date: None,
            download_url: None,
            can_auto_install: true,
            last_checked_at: Some(checked_at.to_string()),
            progress_percent: None,
            message: Some(format!("You are up to date (v{current}).")),
            error: None,
        },
        Err(e) => UpdateStatus {
            state: "error".to_string(),
            current_version: current.to_string(),
            latest_version: None,
            release_notes: None,
            release_date: None,
            download_url: None,
            can_auto_install: true,
            last_checked_at: Some(checked_at.to_string()),
            progress_percent: None,
            message: None,
            error: Some(format!("Update check failed: {e}")),
        },
    }
}

async fn check_github_release_fallback(current: &str, checked_at: &str) -> UpdateStatus {
    let client = reqwest::Client::builder()
        .user_agent(format!("relay-mail/{current}"))
        .timeout(Duration::from_secs(15))
        .build();

    let client = match client {
        Ok(c) => c,
        Err(e) => {
            return UpdateStatus {
                state: "error".to_string(),
                current_version: current.to_string(),
                latest_version: None,
                release_notes: None,
                release_date: None,
                download_url: None,
                can_auto_install: false,
                last_checked_at: Some(checked_at.to_string()),
                progress_percent: None,
                message: None,
                error: Some(format!("Failed to build HTTP client: {e}")),
            };
        }
    };

    let resp = match client.get(GITHUB_RELEASES_API).send().await {
        Ok(r) => r,
        Err(e) => {
            return UpdateStatus {
                state: "error".to_string(),
                current_version: current.to_string(),
                latest_version: None,
                release_notes: None,
                release_date: None,
                download_url: None,
                can_auto_install: false,
                last_checked_at: Some(checked_at.to_string()),
                progress_percent: None,
                message: None,
                error: Some(format!("Could not reach GitHub Releases: {e}")),
            };
        }
    };

    if resp.status().as_u16() == 404 {
        return UpdateStatus {
            state: "up_to_date".to_string(),
            current_version: current.to_string(),
            latest_version: Some(current.to_string()),
            release_notes: None,
            release_date: None,
            download_url: None,
            can_auto_install: false,
            last_checked_at: Some(checked_at.to_string()),
            progress_percent: None,
            message: Some("No published GitHub releases yet. Push a v* tag to publish.".to_string()),
            error: None,
        };
    }

    if !resp.status().is_success() {
        let code = resp.status();
        return UpdateStatus {
            state: "error".to_string(),
            current_version: current.to_string(),
            latest_version: None,
            release_notes: None,
            release_date: None,
            download_url: None,
            can_auto_install: false,
            last_checked_at: Some(checked_at.to_string()),
            progress_percent: None,
            message: None,
            error: Some(format!("GitHub Releases API returned HTTP {code}")),
        };
    }

    let release: GitHubRelease = match resp.json().await {
        Ok(r) => r,
        Err(e) => {
            return UpdateStatus {
                state: "error".to_string(),
                current_version: current.to_string(),
                latest_version: None,
                release_notes: None,
                release_date: None,
                download_url: None,
                can_auto_install: false,
                last_checked_at: Some(checked_at.to_string()),
                progress_percent: None,
                message: None,
                error: Some(format!("Invalid GitHub release payload: {e}")),
            };
        }
    };

    let clean_latest = release
        .tag_name
        .trim()
        .trim_start_matches('v')
        .trim_start_matches('V')
        .to_string();

    let is_newer = match (
        semver::Version::parse(&clean_latest),
        semver::Version::parse(current),
    ) {
        (Ok(latest_v), Ok(curr_v)) => latest_v > curr_v,
        _ => clean_latest != current,
    };

    let exe_asset_url = release
        .assets
        .iter()
        .find(|a| {
            let lower = a.name.to_ascii_lowercase();
            lower.ends_with(".exe") && !lower.contains("relay-cli")
        })
        .map(|a| a.browser_download_url.clone())
        .unwrap_or_else(|| release.html_url.clone());

    if is_newer {
        UpdateStatus {
            state: "available".to_string(),
            current_version: current.to_string(),
            latest_version: Some(clean_latest.clone()),
            release_notes: release.body,
            release_date: release.published_at,
            download_url: Some(exe_asset_url),
            can_auto_install: false,
            last_checked_at: Some(checked_at.to_string()),
            progress_percent: None,
            message: Some(format!(
                "Update v{clean_latest} is available on GitHub Releases."
            )),
            error: None,
        }
    } else {
        UpdateStatus {
            state: "up_to_date".to_string(),
            current_version: current.to_string(),
            latest_version: Some(clean_latest),
            release_notes: None,
            release_date: release.published_at,
            download_url: None,
            can_auto_install: false,
            last_checked_at: Some(checked_at.to_string()),
            progress_percent: None,
            message: Some(format!("You are up to date (v{current}).")),
            error: None,
        }
    }
}

pub async fn install_available_update(app: &AppHandle) -> Result<(), String> {
    let pubkey = configured_signing_pubkey(app).ok_or_else(|| {
        "Signed in-app auto-install is not configured for this build. Use the Download button to open GitHub Releases."
            .to_string()
    })?;

    let endpoint = Url::parse(UPDATER_ENDPOINT).map_err(|e| e.to_string())?;
    let updater = app
        .updater_builder()
        .pubkey(pubkey)
        .endpoints(vec![endpoint])
        .and_then(|b| b.build())
        .map_err(|e| format!("Failed to initialize updater: {e}"))?;

    let update = updater
        .check()
        .await
        .map_err(|e| format!("Update check failed: {e}"))?
        .ok_or_else(|| "No newer update is currently available.".to_string())?;

    let state = app.state::<crate::AppState>();
    let mut downloading = state.updater.get_status();
    downloading.state = "downloading".to_string();
    downloading.progress_percent = Some(0);
    downloading.message = Some(format!("Downloading v{}…", update.version));
    state.updater.set_and_emit(app, downloading);

    let app_for_progress = app.clone();
    let downloaded_bytes = Arc::new(Mutex::new(0u64));
    let downloaded_ref = downloaded_bytes.clone();
    let app_for_finish = app.clone();

    update
        .download_and_install(
            move |chunk_len, total_len| {
                let mut acc = downloaded_ref.lock().unwrap_or_else(|e| e.into_inner());
                *acc += chunk_len as u64;
                if let Some(total) = total_len {
                    if total > 0 {
                        let pct = ((*acc as f64 / total as f64) * 100.0).clamp(0.0, 100.0) as u8;
                        let st = app_for_progress.state::<crate::AppState>();
                        let mut snap = st.updater.get_status();
                        if snap.progress_percent != Some(pct) {
                            snap.progress_percent = Some(pct);
                            snap.state = "downloading".to_string();
                            st.updater.set_and_emit(&app_for_progress, snap);
                        }
                    }
                }
            },
            move || {
                let st = app_for_finish.state::<crate::AppState>();
                let mut snap = st.updater.get_status();
                snap.state = "installing".to_string();
                snap.progress_percent = Some(100);
                snap.message = Some("Installing update and restarting…".to_string());
                st.updater.set_and_emit(&app_for_finish, snap);
            },
        )
        .await
        .map_err(|e| {
            let mut err_snap = state.updater.get_status();
            err_snap.state = "error".to_string();
            err_snap.error = Some(format!("Failed to install update: {e}"));
            state.updater.set_and_emit(app, err_snap);
            format!("Failed to install update: {e}")
        })?;

    app.restart();
}

pub fn spawn_update_scheduler(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        let initial_settings = app
            .state::<crate::AppState>()
            .engine
            .get_settings()
            .unwrap_or_default();

        if initial_settings.update_check_on_startup {
            tokio::time::sleep(Duration::from_secs(3)).await;
            check_for_update_now(&app).await;
        }

        let notify = app.state::<crate::AppState>().updater.reschedule_notify.clone();

        loop {
            let interval_mins = app
                .state::<crate::AppState>()
                .engine
                .get_settings()
                .map(|s| s.update_check_interval_minutes)
                .unwrap_or(30);

            if interval_mins == 0 {
                notify.notified().await;
                continue;
            }

            tokio::select! {
                _ = tokio::time::sleep(Duration::from_secs(interval_mins.saturating_mul(60))) => {
                    check_for_update_now(&app).await;
                }
                _ = notify.notified() => {
                    // Settings changed; restart loop immediately with new interval.
                }
            }
        }
    });
}
