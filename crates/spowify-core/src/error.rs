use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ErrorKind {
    NotSignedIn,
    PlayerUnavailable,
    Forbidden,
    /// The account that signed in doesn't have Premium.
    PremiumRequired,
    NotFound,
    RateLimited,
    /// The app's quota is used up, so nothing should retry by itself.
    QuotaExceeded,
    Network,
    InvalidInput,
    Internal,
}

/// An error shown to the user. The message must never contain keys, tokens or raw responses.
#[derive(Debug, Clone, thiserror::Error, Serialize)]
#[error("{message}")]
#[serde(rename_all = "camelCase")]
pub struct AppError {
    pub kind: ErrorKind,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub retry_after_secs: Option<u64>,
}

impl AppError {
    pub fn new(kind: ErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
            retry_after_secs: None,
        }
    }
}

pub type Result<T> = std::result::Result<T, AppError>;
