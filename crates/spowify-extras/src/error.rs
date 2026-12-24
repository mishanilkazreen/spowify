use spowify_core::error::{AppError, ErrorKind};

/// Why a read failed. Spotify can change these sources at any time, so callers should fall back to
/// the Web API or leave the part out.
#[derive(Debug, Clone, thiserror::Error)]
pub enum Error {
    #[error("Spotify's extra features aren't available right now.")]
    NotAvailable,
    #[error("Spotify asked to wait before loading this again.")]
    RateLimited { retry_after_secs: u64 },
    #[error("Spotify no longer accepts this request. An app update may be needed.")]
    QueryRefused,
    #[error("Spotify sent an answer that can't be read.")]
    BadAnswer,
    #[error("Spotify doesn't have this.")]
    NotFound,
    #[error("Spotify doesn't allow this.")]
    Forbidden,
    #[error("Couldn't reach Spotify.")]
    Network,
    #[error("That isn't a valid Spotify ID.")]
    InvalidId,
    /// The Web API sign-in couldn't supply a token.
    #[error(transparent)]
    Web(AppError),
}

pub type Result<T> = std::result::Result<T, Error>;

impl From<Error> for AppError {
    fn from(error: Error) -> Self {
        let kind = match &error {
            Error::Web(inner) => return inner.clone(),
            Error::RateLimited { .. } => ErrorKind::RateLimited,
            Error::NotFound => ErrorKind::NotFound,
            Error::Forbidden => ErrorKind::Forbidden,
            Error::Network => ErrorKind::Network,
            Error::InvalidId => ErrorKind::InvalidInput,
            Error::NotAvailable | Error::QueryRefused | Error::BadAnswer => ErrorKind::Internal,
        };
        let retry_after_secs = match error {
            Error::RateLimited { retry_after_secs } => Some(retry_after_secs),
            _ => None,
        };
        AppError {
            retry_after_secs,
            ..AppError::new(kind, error.to_string())
        }
    }
}
