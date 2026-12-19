use thiserror::Error;

#[derive(Debug, Error)]
pub enum RelayError {
    #[error("Database error: {0}")]
    Db(String),

    #[error("IMAP error: {0}")]
    Imap(String),

    #[error("SMTP error: {0}")]
    Smtp(String),

    #[error("Keyring / secret error: {0}")]
    Secret(String),

    #[error("Configuration error: {0}")]
    Config(String),

    #[error("IO error: {0}")]
    Io(#[from] std::io::Error),

    #[error("Authentication error: {0}")]
    Auth(String),

    #[error("Not found: {0}")]
    NotFound(String),

    #[error("Permission denied: {0}")]
    PermissionDenied(String),

    #[error("Invalid input: {0}")]
    InvalidInput(String),

    #[error("External tool error: {0}")]
    ExternalTool(String),

    #[error("{0}")]
    Other(String),
}

pub type Result<T> = std::result::Result<T, RelayError>;

impl From<rusqlite::Error> for RelayError {
    fn from(err: rusqlite::Error) -> Self {
        Self::Db(err.to_string())
    }
}

impl From<serde_json::Error> for RelayError {
    fn from(err: serde_json::Error) -> Self {
        Self::Config(err.to_string())
    }
}

impl From<reqwest::Error> for RelayError {
    fn from(err: reqwest::Error) -> Self {
        Self::Other(format!("HTTP request failed: {err}"))
    }
}

impl From<imap::Error> for RelayError {
    fn from(err: imap::Error) -> Self {
        Self::Imap(err.to_string())
    }
}

impl From<native_tls::Error> for RelayError {
    fn from(err: native_tls::Error) -> Self {
        Self::Imap(format!("TLS error: {err}"))
    }
}
