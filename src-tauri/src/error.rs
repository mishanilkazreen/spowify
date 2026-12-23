use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ErrorKind {
    NotSignedIn,
    PlayerUnavailable,
    Forbidden,
    NotFound,
    RateLimited,
    Network,
    InvalidInput,
    Internal,
}

/// The error every command returns to the interface. Messages are shown to the
/// user, so they must never contain keys, tokens or raw response bodies.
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
