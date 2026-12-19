use crate::error::{RelayError, Result};
use crate::models::AppSettings;
use std::fs;
use std::path::PathBuf;

pub const APP_IDENTIFIER: &str = "com.soundtrackgeek.relay";

#[derive(Debug, Clone)]
pub struct RelayPaths {
    pub data_dir: PathBuf,
}

impl RelayPaths {
    pub fn resolve(override_dir: Option<PathBuf>) -> Result<Self> {
        let data_dir = if let Some(dir) = override_dir {
            dir
        } else if let Ok(env_dir) = std::env::var("RELAY_DATA_DIR") {
            let trimmed = env_dir.trim();
            if !trimmed.is_empty() {
                PathBuf::from(trimmed)
            } else {
                default_data_dir()?
            }
        } else {
            default_data_dir()?
        };

        fs::create_dir_all(&data_dir)?;
        Ok(Self { data_dir })
    }

    pub fn db_path(&self) -> PathBuf {
        self.data_dir.join("relay.db")
    }

    pub fn settings_path(&self) -> PathBuf {
        self.data_dir.join("settings.json")
    }

    pub fn attachments_dir(&self) -> PathBuf {
        self.data_dir.join("attachments")
    }

    pub fn load_settings(&self) -> Result<AppSettings> {
        let path = self.settings_path();
        if !path.exists() {
            return Ok(AppSettings::default());
        }
        let content = fs::read_to_string(&path)?;
        let settings: AppSettings = serde_json::from_str(&content)
            .map_err(|e| RelayError::Config(format!("Failed to parse {}: {e}", path.display())))?;
        Ok(settings)
    }

    pub fn save_settings(&self, settings: &AppSettings) -> Result<()> {
        fs::create_dir_all(&self.data_dir)?;
        let path = self.settings_path();
        let tmp_path = self.data_dir.join("settings.json.tmp");
        let serialized = serde_json::to_string_pretty(settings)?;
        fs::write(&tmp_path, serialized)?;
        // Windows rename fails if destination exists in some cases; handle cleanly.
        if path.exists() {
            let _ = fs::remove_file(&path);
        }
        fs::rename(&tmp_path, &path)?;
        Ok(())
    }
}

fn default_data_dir() -> Result<PathBuf> {
    let base = dirs::data_dir()
        .ok_or_else(|| RelayError::Config("Could not determine OS data directory".to_string()))?;
    Ok(base.join(APP_IDENTIFIER))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_defaults_and_roundtrip() {
        let temp_dir = std::env::temp_dir().join(format!("relay-cfg-{}", uuid::Uuid::new_v4()));
        let paths = RelayPaths::resolve(Some(temp_dir.clone())).unwrap();

        let defaults = paths.load_settings().unwrap();
        assert!(defaults.update_check_on_startup);
        assert_eq!(defaults.update_check_interval_minutes, 30);
        assert_eq!(defaults.sync_interval_minutes, 5);
        assert_eq!(defaults.initial_sync_limit, 100);
        assert!(!defaults.mcp_allow_send);
        assert!(!defaults.mcp_allow_delete);
        assert_eq!(defaults.agy_default_model.as_deref(), Some("gemini-helium"));

        let updated = AppSettings {
            update_check_on_startup: false,
            update_check_interval_minutes: 60,
            sync_interval_minutes: 10,
            initial_sync_limit: 200,
            theme: "dark".to_string(),
            mcp_allow_send: true,
            mcp_allow_delete: false,
            agy_default_model: Some("gemini-pro".to_string()),
            agy_path: None,
        };
        paths.save_settings(&updated).unwrap();

        let loaded = paths.load_settings().unwrap();
        assert!(!loaded.update_check_on_startup);
        assert_eq!(loaded.update_check_interval_minutes, 60);
        assert_eq!(loaded.theme, "dark");
        assert!(loaded.mcp_allow_send);
        assert_eq!(loaded.agy_default_model.as_deref(), Some("gemini-pro"));

        let _ = fs::remove_dir_all(&temp_dir);
    }
}
