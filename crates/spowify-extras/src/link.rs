//! What the rest of the crate needs from a session, so that tests can use a fake one.

use std::future::Future;

use serde_json::Value;

use crate::error::Result;

/// What to sign the session in with.
#[derive(Clone)]
pub enum Login {
    /// The access token from a new approval.
    Token(String),
    /// The reusable credential from an earlier connection.
    Saved(String),
}

#[derive(Debug)]
pub enum ConnectError {
    /// Spotify no longer accepts the credential.
    Refused,
    NotPremium,
    Network,
}

/// One read over the session.
#[derive(Debug, Clone, PartialEq)]
pub enum Call {
    Profile(String),
    Lyrics(String),
    Playlist(String),
    Friends,
    Station(String),
    /// Details of songs, by URI.
    Songs(Vec<String>),
    /// A query to the service behind Spotify's own apps.
    Query(Value),
}

/// The Spotify services, which limit requests separately.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Service {
    Profiles,
    Lyrics,
    Playlists,
    Friends,
    Stations,
    Songs,
    Queries,
}

impl Call {
    pub fn service(&self) -> Service {
        match self {
            Self::Profile(_) => Service::Profiles,
            Self::Lyrics(_) => Service::Lyrics,
            Self::Playlist(_) => Service::Playlists,
            Self::Friends => Service::Friends,
            Self::Station(_) => Service::Stations,
            Self::Songs(_) => Service::Songs,
            Self::Query(_) => Service::Queries,
        }
    }

    /// Returns the name of the query, if this is one.
    pub fn operation(&self) -> Option<&str> {
        match self {
            Self::Query(query) => query["operationName"].as_str(),
            _ => None,
        }
    }
}

pub trait Connector: Send + Sync + 'static {
    type Link: Link;

    fn connect(
        &self,
        login: &Login,
    ) -> impl Future<Output = std::result::Result<Self::Link, ConnectError>> + Send;
}

/// A connected session. Dropping it doesn't close it, so call `close`.
pub trait Link: Send + Sync + 'static {
    /// Returns the account's user ID.
    fn username(&self) -> String;
    /// Returns the reusable credential to store.
    fn credential(&self) -> Option<String>;
    /// Returns the account's country code, or an empty string.
    fn country(&self) -> String;
    /// True once Spotify has said that the account has Premium.
    fn is_premium(&self) -> bool;
    fn is_closed(&self) -> bool;
    fn close(&self);
    fn call(&self, call: &Call) -> impl Future<Output = Result<Vec<u8>>> + Send;
}
