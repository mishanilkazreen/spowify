//! The real session. The only module that talks to Spotify through librespot.

use librespot_core::authentication::Credentials;
use librespot_core::error::ErrorKind;
use librespot_core::spclient::RequestStrategy;
use librespot_core::{Session, SessionConfig, SpotifyId};
use librespot_protocol::authentication::AuthenticationType;
use librespot_protocol::extended_metadata::{BatchedEntityRequest, EntityRequest, ExtensionQuery};
use librespot_protocol::extension_kind::ExtensionKind;
use protobuf::Message;
use reqwest::Method;

use crate::error::{Error, Result};
use crate::link::{Call, ConnectError, Connector, Link, Login};
use crate::pathfinder;

/// Connects to Spotify.
pub struct Librespot {
    http: reqwest::Client,
}

pub struct LibrespotLink {
    session: Session,
    http: reqwest::Client,
}

impl Librespot {
    pub fn new() -> spowify_core::error::Result<Self> {
        install_crypto();
        Ok(Self {
            http: crate::approval::http_client()?,
        })
    }
}

/// Picks the TLS library. The build has two, and librespot panics unless one is chosen.
fn install_crypto() {
    // This fails only if one is already chosen.
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
}

impl Connector for Librespot {
    type Link = LibrespotLink;

    async fn connect(&self, login: &Login) -> std::result::Result<LibrespotLink, ConnectError> {
        let credentials = match login {
            Login::Token(token) => Credentials::with_access_token(token),
            Login::Saved(saved) => {
                serde_json::from_str(saved).map_err(|_| ConnectError::Refused)?
            }
        };
        // No cache, so that librespot writes nothing to disk.
        let session = Session::new(SessionConfig::default(), None);
        // librespot would otherwise try a failing request ten times.
        session
            .spclient()
            .set_strategy(RequestStrategy::TryTimes(1));
        session
            .connect(credentials, false)
            .await
            .map_err(|error| connect_error(&error.to_string()))?;
        Ok(LibrespotLink {
            session,
            http: self.http.clone(),
        })
    }
}

/// Reads the reason from the message, because librespot keeps its error type private.
fn connect_error(message: &str) -> ConnectError {
    if message.contains("Premium account required") {
        ConnectError::NotPremium
    } else if message.contains("Bad credentials") {
        ConnectError::Refused
    } else {
        ConnectError::Network
    }
}

impl Link for LibrespotLink {
    fn username(&self) -> String {
        self.session.username()
    }

    fn credential(&self) -> Option<String> {
        serde_json::to_string(&Credentials {
            username: Some(self.session.username()),
            auth_type: AuthenticationType::AUTHENTICATION_STORED_SPOTIFY_CREDENTIALS,
            auth_data: self.session.auth_data(),
        })
        .ok()
    }

    fn country(&self) -> String {
        self.session.country()
    }

    fn is_premium(&self) -> bool {
        self.session.get_user_attribute("type").as_deref() == Some("premium")
    }

    fn is_closed(&self) -> bool {
        self.session.is_invalid()
    }

    fn close(&self) {
        self.session.shutdown();
    }

    async fn call(&self, call: &Call) -> Result<Vec<u8>> {
        let spclient = self.session.spclient();
        let bytes = match call {
            Call::Profile(user) => spclient.get_user_profile(user, Some(0), Some(0)).await,
            Call::Lyrics(id) => {
                let id = SpotifyId::from_base62(id).map_err(|_| Error::InvalidId)?;
                spclient.get_lyrics(&id).await
            }
            Call::Playlist(id) => {
                let id = SpotifyId::from_base62(id).map_err(|_| Error::InvalidId)?;
                spclient.get_playlist(&id).await
            }
            Call::Friends => {
                let path = "/presence-view/v1/buddylist";
                spclient
                    .request_as_json(&Method::GET, path, None, None)
                    .await
            }
            Call::Station(uri) => {
                let context = spclient.get_context(uri).await.map_err(failed)?;
                return context.write_to_bytes().map_err(|_| Error::BadAnswer);
            }
            Call::Songs(uris) => {
                let response = spclient.get_extended_metadata(song_request(uris)).await;
                let response = response.map_err(failed)?;
                return response.write_to_bytes().map_err(|_| Error::BadAnswer);
            }
            Call::Query(query) => {
                let login = self.session.login5().auth_token().await.map_err(failed)?;
                let client_token = spclient.client_token().await.map_err(failed)?;
                return pathfinder::ask(
                    &self.http,
                    pathfinder::ENDPOINT,
                    &login.access_token,
                    &client_token,
                    query,
                )
                .await;
            }
        };
        bytes.map(|bytes| bytes.to_vec()).map_err(failed)
    }
}

fn song_request(uris: &[String]) -> BatchedEntityRequest {
    let mut request = BatchedEntityRequest::new();
    request.entity_request = uris
        .iter()
        .map(|uri| {
            let mut entity = EntityRequest::new();
            entity.entity_uri.clone_from(uri);
            let mut query = ExtensionQuery::new();
            query.extension_kind = ExtensionKind::TRACK_V4.into();
            entity.query.push(query);
            entity
        })
        .collect();
    request
}

fn failed(error: librespot_core::Error) -> Error {
    match error.kind {
        ErrorKind::NotFound => Error::NotFound,
        ErrorKind::PermissionDenied | ErrorKind::Unauthenticated => Error::Forbidden,
        // librespot doesn't pass on how long Spotify asked to wait.
        ErrorKind::ResourceExhausted => Error::RateLimited {
            retry_after_secs: crate::cache::DEFAULT_WAIT.as_secs(),
        },
        ErrorKind::Unavailable | ErrorKind::DeadlineExceeded => Error::Network,
        kind => {
            tracing::warn!(?kind, "a Spotify session request failed");
            Error::BadAnswer
        }
    }
}

#[cfg(test)]
mod tests {
    use librespot_core::http_client::HttpClient;

    use super::*;

    #[tokio::test]
    async fn the_tls_library_is_chosen_before_librespot_needs_it() {
        install_crypto();
        let request = http::Request::get("https://127.0.0.1:1/")
            .body(bytes::Bytes::new())
            .unwrap();

        // Building the TLS client panics if no library is chosen.
        assert!(HttpClient::new(None).request(request).await.is_err());
    }

    #[test]
    fn reads_why_a_connection_was_refused() {
        let premium = "Permission denied { Login failed with reason: Premium account required }";
        assert!(matches!(connect_error(premium), ConnectError::NotPremium));
        assert!(matches!(
            connect_error("Login failed with reason: Bad credentials"),
            ConnectError::Refused
        ));
        assert!(matches!(connect_error("timed out"), ConnectError::Network));
    }
}
