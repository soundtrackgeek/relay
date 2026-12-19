use crate::error::{RelayError, Result};
use std::collections::HashMap;
use std::sync::Mutex;

const KEYRING_SERVICE: &str = "relay-mail";

pub trait SecretStore: Send + Sync {
    fn set_secret(&self, key: &str, value: &str) -> Result<()>;
    fn get_secret(&self, key: &str) -> Result<Option<String>>;
    fn delete_secret(&self, key: &str) -> Result<()>;
}

pub fn password_key(account_id: &str) -> String {
    format!("account:{account_id}:password")
}

pub fn oauth_refresh_key(account_id: &str) -> String {
    format!("account:{account_id}:oauth_refresh")
}

pub fn oauth_client_secret_key(account_id: &str) -> String {
    format!("account:{account_id}:oauth_client_secret")
}

#[derive(Default)]
pub struct KeyringSecretStore;

impl SecretStore for KeyringSecretStore {
    fn set_secret(&self, key: &str, value: &str) -> Result<()> {
        let entry = keyring::Entry::new(KEYRING_SERVICE, key)
            .map_err(|e| RelayError::Secret(format!("Failed to open keyring entry: {e}")))?;
        entry
            .set_password(value)
            .map_err(|e| RelayError::Secret(format!("Failed to save credential: {e}")))?;
        Ok(())
    }

    fn get_secret(&self, key: &str) -> Result<Option<String>> {
        let entry = keyring::Entry::new(KEYRING_SERVICE, key)
            .map_err(|e| RelayError::Secret(format!("Failed to open keyring entry: {e}")))?;
        match entry.get_password() {
            Ok(pw) => Ok(Some(pw)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(RelayError::Secret(format!(
                "Failed to read credential: {e}"
            ))),
        }
    }

    fn delete_secret(&self, key: &str) -> Result<()> {
        let entry = keyring::Entry::new(KEYRING_SERVICE, key)
            .map_err(|e| RelayError::Secret(format!("Failed to open keyring entry: {e}")))?;
        match entry.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(RelayError::Secret(format!(
                "Failed to delete credential: {e}"
            ))),
        }
    }
}

#[derive(Default)]
pub struct MemorySecretStore {
    map: Mutex<HashMap<String, String>>,
}

impl SecretStore for MemorySecretStore {
    fn set_secret(&self, key: &str, value: &str) -> Result<()> {
        self.map
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(key.to_string(), value.to_string());
        Ok(())
    }

    fn get_secret(&self, key: &str) -> Result<Option<String>> {
        Ok(self
            .map
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(key)
            .cloned())
    }

    fn delete_secret(&self, key: &str) -> Result<()> {
        self.map
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(key);
        Ok(())
    }
}
