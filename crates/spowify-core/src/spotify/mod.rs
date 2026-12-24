//! Handles Spotify sign-in and the Web API.

mod account;
mod auth;
mod cache;
mod callback;
mod catalog;
mod cover;
mod discover;
mod http;
mod ids;
mod library;
mod page;
mod playback;
mod playlists;
mod secrets;
mod views;
mod wire;

#[cfg(test)]
pub(crate) mod testing;

use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use tokio::sync::watch;

use crate::error::{AppError, ErrorKind, Result};

pub use account::AccountProblem;
pub use auth::{SignIn, pkce_challenge, random_token};
pub use callback::CallbackListener;
pub use catalog::SearchKind;
pub use cover::PlaylistCover;
pub use discover::{ArtistFacts, Release, ReleaseGroup, TimeRange};
pub(crate) use ids::is_id;
pub use library::{SavedSong, SavedSongs, SavedSongsPage};
pub use playback::RemoteCommand;
pub use playlists::{PlaylistEdit, PlaylistMove, PlaylistSettings};
pub use secrets::{KeyringStore, MemoryStore, SecretStore};
pub use views::{
    AlbumDetail, AlbumKind, ArtistDetail, Card, CardKind, ConnectDevice, Device, HeardTrack,
    HomeFeed, Page, PlayRequest, Playback, PlaylistAbout, PlaylistDetail, Profile, SearchResults,
    TrackRow,
};

const REQUEST_TIMEOUT: Duration = Duration::from_secs(20);
const REDIRECT_PORT: u16 = 8989;
/// The address the user adds to their app on Spotify's developer dashboard.
pub const REDIRECT_URI: &str = "http://127.0.0.1:8989/login";

/// The Web API client. Clones are cheap and share one session.
#[derive(Clone)]
pub struct SpotifyClient {
    inner: Arc<Inner>,
    background: bool,
}

struct Inner {
    http: reqwest::Client,
    endpoints: Endpoints,
    secrets: Arc<dyn SecretStore>,
    client_id: Mutex<Option<String>>,
    /// Locked while refreshing, because a refresh token can only be used once.
    session: tokio::sync::Mutex<auth::Session>,
    sign_in_attempt: watch::Sender<u64>,
    sign_in_port: tokio::sync::Mutex<()>,
    /// The sign-in state from the credential store.
    signed_in: watch::Sender<SignIn>,
    limits: Mutex<http::Limits>,
    /// The number of requests running for the user.
    user_requests: watch::Sender<usize>,
    /// Locked during a background request. Holds the time when it started.
    background_turn: tokio::sync::Mutex<Option<Instant>>,
    /// Locked during a playlist edit, because each edit needs the version the last one made.
    playlist_edit: tokio::sync::Mutex<()>,
    cache: Mutex<cache::Cache>,
}

struct Endpoints {
    accounts: String,
    api: String,
    redirect_port: u16,
}

impl SpotifyClient {
    /// Creates a client that saves the sign-in in the system credential store.
    pub fn new() -> Result<Self> {
        Self::with_store(Arc::new(KeyringStore))
    }

    /// Creates a client that saves the sign-in in `secrets`.
    pub fn with_store(secrets: Arc<dyn SecretStore>) -> Result<Self> {
        let endpoints = Endpoints {
            accounts: "https://accounts.spotify.com".into(),
            api: "https://api.spotify.com/v1".into(),
            redirect_port: REDIRECT_PORT,
        };
        Self::build(reqwest::Client::builder(), endpoints, secrets)
    }

    fn build(
        http: reqwest::ClientBuilder,
        endpoints: Endpoints,
        secrets: Arc<dyn SecretStore>,
    ) -> Result<Self> {
        let http = http
            .timeout(REQUEST_TIMEOUT)
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|_| internal("Couldn't set up the connection to Spotify."))?;
        Ok(Self {
            background: false,
            inner: Arc::new(Inner {
                http,
                endpoints,
                secrets,
                client_id: Mutex::default(),
                session: tokio::sync::Mutex::default(),
                sign_in_attempt: watch::Sender::new(0),
                sign_in_port: tokio::sync::Mutex::default(),
                signed_in: watch::Sender::new(SignIn::Unknown),
                limits: Mutex::default(),
                user_requests: watch::Sender::new(0),
                background_turn: tokio::sync::Mutex::default(),
                playlist_edit: tokio::sync::Mutex::default(),
                cache: Mutex::default(),
            }),
        })
    }

    /// Returns a client whose requests run one at a time, after the user's requests, and stop at
    /// any limit.
    #[must_use]
    pub fn in_background(&self) -> Self {
        Self {
            inner: Arc::clone(&self.inner),
            background: true,
        }
    }

    /// Sets the Client ID from Spotify's developer dashboard, without saving it.
    pub fn set_client_id(&self, client_id: &str) -> Result<()> {
        let client_id = client_id.trim();
        Self::check_client_id(client_id)?;
        let previous = lock(&self.inner.client_id).replace(client_id.to_owned());
        // Each Client ID has its own rate limit, so reset it when the ID changes.
        if previous.as_deref() != Some(client_id) {
            *lock(&self.inner.limits) = http::Limits::default();
        }
        Ok(())
    }

    /// Checks that the ID is 32 hex characters.
    pub fn check_client_id(client_id: &str) -> Result<()> {
        let client_id = client_id.trim();
        if client_id.len() != 32 || !client_id.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(invalid("A Client ID is 32 letters and digits (0-9, a-f)."));
        }
        Ok(())
    }

    #[must_use]
    pub fn has_client_id(&self) -> bool {
        lock(&self.inner.client_id).is_some()
    }

    fn client_id(&self) -> Result<String> {
        lock(&self.inner.client_id)
            .clone()
            .ok_or_else(|| invalid("Add your Spotify Client ID first."))
    }
}

impl fmt::Debug for SpotifyClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SpotifyClient").finish_non_exhaustive()
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn invalid(message: &str) -> AppError {
    AppError::new(ErrorKind::InvalidInput, message)
}

fn internal(message: &str) -> AppError {
    AppError::new(ErrorKind::Internal, message)
}
