//! Handles sign-in with PKCE and refreshes the tokens.

use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::sync::watch;

use crate::error::{AppError, ErrorKind, Result};

use super::callback::{self, CallbackListener};
use super::{SecretStore, SpotifyClient, http, internal};

const SCOPES: &str = "user-library-read user-library-modify user-follow-read user-follow-modify \
    playlist-read-private playlist-read-collaborative playlist-modify-private \
    playlist-modify-public user-read-playback-state user-modify-playback-state \
    user-read-recently-played user-top-read ugc-image-upload";
const COVER_SCOPE: &str = "ugc-image-upload";
/// Refresh tokens expire this long after sign-in, even if they are used.
const SIGN_IN_LIFETIME: Duration = Duration::from_secs(180 * 24 * 60 * 60);
const EXPIRY_MARGIN: Duration = Duration::from_secs(60);

/// What the app knows about the saved sign-in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SignIn {
    /// The credential store hasn't been read yet.
    Unknown,
    SignedOut,
    /// The unix time in seconds when the user signed in.
    Since(u64),
}

impl SignIn {
    fn is_current(self) -> bool {
        matches!(self, Self::Since(authorized_at) if !is_past_lifetime(authorized_at))
    }
}

impl From<Option<&StoredSignIn>> for SignIn {
    fn from(stored: Option<&StoredSignIn>) -> Self {
        stored.map_or(Self::SignedOut, |stored| Self::Since(stored.authorized_at))
    }
}

/// The current session.
#[derive(Default)]
pub(super) struct Session {
    access: Option<AccessToken>,
}

struct AccessToken {
    token: String,
    expires_at: Instant,
}

/// The data saved in the credential store.
#[derive(Serialize, Deserialize)]
struct StoredSignIn {
    refresh_token: String,
    authorized_at: u64,
    /// The granted scopes, separated by spaces.
    #[serde(default)]
    scopes: Option<String>,
}

impl StoredSignIn {
    fn allows(&self, scope: &str) -> bool {
        let scopes = self.scopes.as_deref().unwrap_or_default();
        scopes.split_whitespace().any(|granted| granted == scope)
    }

    fn is_expired(&self) -> bool {
        is_past_lifetime(self.authorized_at)
    }
}

fn is_past_lifetime(authorized_at: u64) -> bool {
    unix_now().saturating_sub(authorized_at) >= SIGN_IN_LIFETIME.as_secs()
}

#[derive(Deserialize)]
struct TokenResponse {
    access_token: String,
    expires_in: u64,
    refresh_token: Option<String>,
    scope: Option<String>,
}

#[derive(Deserialize)]
struct TokenError {
    error: String,
}

enum TokenFailure {
    InvalidGrant,
    Other(AppError),
}

impl SpotifyClient {
    /// Opens Spotify's sign-in page with `open_url` and waits for the answer. Signing out or
    /// starting again cancels it.
    pub async fn sign_in(&self, open_url: impl FnOnce(&str) -> Result<()>) -> Result<()> {
        self.sign_in_with(false, open_url).await
    }

    /// Signs in like [`Self::sign_in`], but Spotify always shows its consent page, where the user
    /// can switch accounts.
    pub async fn sign_in_choosing_account(
        &self,
        open_url: impl FnOnce(&str) -> Result<()>,
    ) -> Result<()> {
        self.sign_in_with(true, open_url).await
    }

    async fn sign_in_with(
        &self,
        show_dialog: bool,
        open_url: impl FnOnce(&str) -> Result<()>,
    ) -> Result<()> {
        let client_id = self.client_id()?;
        let mut attempt = 0;
        self.inner.sign_in_attempt.send_modify(|current| {
            *current += 1;
            attempt = *current;
        });
        let mut attempts = self.inner.sign_in_attempt.subscribe();
        let superseded = async move {
            // This ends when a newer sign-in starts.
            let _ = attempts.wait_for(|current| *current != attempt).await;
        };

        let tokens = tokio::select! {
            tokens = self.authorize(&client_id, show_dialog, open_url) => tokens?,
            () = superseded => return Err(cancelled()),
        };

        let mut session = self.inner.session.lock().await;
        if *self.inner.sign_in_attempt.borrow() != attempt {
            return Err(cancelled());
        }
        let Some(refresh_token) = tokens.refresh_token else {
            return Err(internal("Spotify didn't complete the sign-in. Try again."));
        };
        self.save_sign_in(&StoredSignIn {
            refresh_token,
            authorized_at: unix_now(),
            // OAuth leaves the scopes out if all of them were granted.
            scopes: tokens.scope.or_else(|| Some(SCOPES.to_owned())),
        })
        .await?;
        session.access = Some(AccessToken::new(tokens.access_token, tokens.expires_in));
        self.clear_cache();
        Ok(())
    }

    async fn authorize(
        &self,
        client_id: &str,
        show_dialog: bool,
        open_url: impl FnOnce(&str) -> Result<()>,
    ) -> Result<TokenResponse> {
        let _port = self.inner.sign_in_port.lock().await;
        let listener = CallbackListener::bind(self.inner.endpoints.redirect_port).await?;
        let redirect_uri = listener.redirect_uri()?;
        let verifier = random_token();
        let state = random_token();
        let mut url = url::Url::parse_with_params(
            &format!("{}/authorize", self.inner.endpoints.accounts),
            [
                ("client_id", client_id),
                ("response_type", "code"),
                ("redirect_uri", &redirect_uri),
                ("scope", SCOPES),
                ("state", &state),
                ("code_challenge_method", "S256"),
                ("code_challenge", &pkce_challenge(&verifier)),
            ],
        )
        .map_err(|_| internal("Couldn't build the sign-in address."))?;
        if show_dialog {
            url.query_pairs_mut().append_pair("show_dialog", "true");
        }
        open_url(url.as_str())?;
        let code = listener.wait_for_code(&state, callback::TIMEOUT).await?;

        self.request_token(&[
            ("grant_type", "authorization_code"),
            ("code", &code),
            ("redirect_uri", &redirect_uri),
            ("client_id", client_id),
            ("code_verifier", &verifier),
        ])
        .await
        .map_err(|failure| match failure {
            TokenFailure::InvalidGrant => {
                AppError::new(ErrorKind::NotSignedIn, "Sign-in took too long. Try again.")
            }
            TokenFailure::Other(error) => error,
        })
    }

    /// Signs out and clears all cached data.
    pub async fn sign_out(&self) -> Result<()> {
        self.inner
            .sign_in_attempt
            .send_modify(|current| *current += 1);
        let mut session = self.inner.session.lock().await;
        session.access = None;
        self.clear_cache();
        self.delete_sign_in().await
    }

    /// Checks whether the user is signed in and the sign-in hasn't expired.
    pub async fn is_signed_in(&self) -> Result<bool> {
        let known = *self.inner.signed_in.borrow();
        if known != SignIn::Unknown {
            return Ok(known.is_current());
        }
        let stored = self.load_sign_in().await?;
        // Don't overwrite a sign-in or sign-out that happened during the read.
        self.inner.signed_in.send_if_modified(|current| {
            let unknown = *current == SignIn::Unknown;
            if unknown {
                *current = stored.as_ref().into();
            }
            unknown
        });
        Ok(self.inner.signed_in.borrow().is_current())
    }

    /// Checks whether the app may change playlist covers. Older sign-ins don't allow it.
    pub async fn can_upload_covers(&self) -> Result<bool> {
        let stored = self.load_sign_in().await?;
        Ok(stored.is_some_and(|stored| !stored.is_expired() && stored.allows(COVER_SCOPE)))
    }

    /// Returns a channel that changes when the user signs in or out, or when Spotify ends the
    /// sign-in.
    #[must_use]
    pub fn sign_in_changes(&self) -> watch::Receiver<SignIn> {
        self.inner.signed_in.subscribe()
    }

    fn set_signed_in(&self, state: SignIn) {
        self.inner.signed_in.send_if_modified(|current| {
            let changed = *current != state;
            *current = state;
            changed
        });
    }

    /// Returns a Web API access token, for requests made outside this client. Never log it.
    pub async fn web_token(&self) -> Result<String> {
        self.access_token(None).await
    }

    /// Returns a valid access token that isn't `rejected`.
    pub(super) async fn access_token(&self, rejected: Option<&str>) -> Result<String> {
        let mut session = self.inner.session.lock().await;
        if let Some(access) = &session.access
            && access.expires_at > Instant::now()
            && rejected != Some(access.token.as_str())
        {
            return Ok(access.token.clone());
        }
        session.access = None;

        let Some(mut stored) = self.load_sign_in().await? else {
            self.set_signed_in(SignIn::SignedOut);
            return Err(signed_out("Sign in to Spotify."));
        };
        if stored.is_expired() {
            self.delete_sign_in().await?;
            self.clear_cache();
            return Err(signed_out("Your sign-in expired. Sign in again."));
        }
        let client_id = self.client_id()?;
        let response = self
            .request_token(&[
                ("grant_type", "refresh_token"),
                ("refresh_token", &stored.refresh_token),
                ("client_id", &client_id),
            ])
            .await;
        let tokens = match response {
            Ok(tokens) => tokens,
            Err(TokenFailure::InvalidGrant) => {
                self.delete_sign_in().await?;
                self.clear_cache();
                return Err(signed_out("Your sign-in expired. Sign in again."));
            }
            Err(TokenFailure::Other(error)) => return Err(error),
        };
        // Spotify may send a new refresh token, and the old one then stops working.
        let new_scopes = tokens.scope.is_some() && tokens.scope != stored.scopes;
        if new_scopes {
            stored.scopes = tokens.scope;
        }
        let new_refresh_token = tokens.refresh_token.is_some();
        if let Some(refresh_token) = tokens.refresh_token {
            stored.refresh_token = refresh_token;
        }
        if new_refresh_token || new_scopes {
            self.save_sign_in(&stored).await?;
        }
        let token = tokens.access_token.clone();
        session.access = Some(AccessToken::new(tokens.access_token, tokens.expires_in));
        Ok(token)
    }

    async fn request_token(
        &self,
        form: &[(&str, &str)],
    ) -> std::result::Result<TokenResponse, TokenFailure> {
        let url = format!("{}/api/token", self.inner.endpoints.accounts);
        let response = self
            .inner
            .http
            .post(url)
            .form(form)
            .send()
            .await
            .map_err(|_| TokenFailure::Other(http::unreachable()))?;
        let status = response.status();
        if status.is_success() {
            return response.json().await.map_err(|_| {
                TokenFailure::Other(internal("Spotify sent an unexpected sign-in response."))
            });
        }
        if status.as_u16() == 429 {
            let wait = http::retry_after(&response);
            return Err(TokenFailure::Other(http::rate_limited(wait)));
        }
        if status.is_server_error() {
            return Err(TokenFailure::Other(http::server_error()));
        }
        Err(match response.json::<TokenError>().await {
            Ok(body) if body.error == "invalid_grant" => TokenFailure::InvalidGrant,
            Ok(body) if body.error == "invalid_client" => {
                TokenFailure::Other(super::invalid("Spotify doesn't recognise this Client ID."))
            }
            _ => TokenFailure::Other(internal("Spotify refused the sign-in.")),
        })
    }

    async fn load_sign_in(&self) -> Result<Option<StoredSignIn>> {
        let secret = self.with_secrets(|store| store.load()).await?;
        // If the saved data can't be read, treat the user as signed out.
        Ok(secret.and_then(|json| serde_json::from_str(&json).ok()))
    }

    async fn save_sign_in(&self, sign_in: &StoredSignIn) -> Result<()> {
        let json =
            serde_json::to_string(sign_in).map_err(|_| internal("Couldn't save the sign-in."))?;
        self.with_secrets(move |store| store.save(&json)).await?;
        self.set_signed_in(Some(sign_in).into());
        Ok(())
    }

    async fn delete_sign_in(&self) -> Result<()> {
        self.with_secrets(|store| store.delete()).await?;
        self.set_signed_in(SignIn::SignedOut);
        Ok(())
    }

    async fn with_secrets<T: Send + 'static>(
        &self,
        action: impl FnOnce(&dyn SecretStore) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        let store = Arc::clone(&self.inner.secrets);
        tokio::task::spawn_blocking(move || action(store.as_ref()))
            .await
            .map_err(|_| internal("Couldn't use the system credential store."))?
    }
}

impl AccessToken {
    fn new(token: String, expires_in: u64) -> Self {
        let lifetime = Duration::from_secs(expires_in.min(24 * 60 * 60));
        Self {
            token,
            expires_at: Instant::now() + lifetime.saturating_sub(EXPIRY_MARGIN),
        }
    }
}

/// Creates a random token of 43 characters, the shortest length PKCE allows.
#[must_use]
pub fn random_token() -> String {
    let mut bytes = [0_u8; 32];
    rand::fill(&mut bytes);
    URL_SAFE_NO_PAD.encode(bytes)
}

/// Returns the PKCE challenge for `verifier`.
#[must_use]
pub fn pkce_challenge(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

fn signed_out(message: &str) -> AppError {
    AppError::new(ErrorKind::NotSignedIn, message)
}

fn cancelled() -> AppError {
    signed_out("Sign-in was cancelled.")
}

#[cfg(test)]
mod tests {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpStream;

    use super::super::testing::{Reply, Server, expired_sign_in, stored_sign_in};
    use super::*;

    const TOKEN: &str = r#"{"access_token":"new-access","expires_in":3600}"#;

    fn query(url: &str, name: &str) -> String {
        let url = url::Url::parse(url).unwrap();
        url.query_pairs()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.into_owned())
            .unwrap()
    }

    /// Acts as the browser and follows the redirect back to the app.
    async fn visit(redirect_uri: String, params: String) -> String {
        let url = url::Url::parse(&redirect_uri).unwrap();
        let mut stream = TcpStream::connect(("127.0.0.1", url.port().unwrap()))
            .await
            .unwrap();
        let request = format!("GET /login?{params} HTTP/1.1\r\nHost: x\r\n\r\n");
        stream.write_all(request.as_bytes()).await.unwrap();
        let mut page = String::new();
        stream.read_to_string(&mut page).await.unwrap();
        page
    }

    #[test]
    fn challenge_matches_the_rfc_example() {
        assert_eq!(
            pkce_challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
    }

    #[test]
    fn random_tokens_are_valid_verifiers() {
        let token = random_token();
        assert_eq!(token.len(), 43);
        assert_ne!(token, random_token());
    }

    #[tokio::test]
    async fn the_consent_page_is_only_forced_when_choosing_an_account() {
        let server = Server::start(|_| Reply::json("{}")).await;
        let client = server.client(None);

        for choosing in [false, true] {
            let refuse = |url: &str| {
                let found = url::Url::parse(url).unwrap();
                let forced = found
                    .query_pairs()
                    .any(|(name, value)| name == "show_dialog" && value == "true");
                assert_eq!(forced, choosing);
                Err(super::super::internal("stop here"))
            };
            let result = if choosing {
                client.sign_in_choosing_account(refuse).await
            } else {
                client.sign_in(refuse).await
            };
            assert_eq!(result.unwrap_err().message, "stop here");
        }
    }

    #[test]
    fn the_redirect_address_is_the_one_sign_in_listens_on() {
        let address = url::Url::parse(crate::spotify::REDIRECT_URI).unwrap();
        assert_eq!(address.port(), Some(crate::spotify::REDIRECT_PORT));
        assert_eq!(address.host_str(), Some("127.0.0.1"));
        assert_eq!(address.path(), "/login");
    }

    #[tokio::test]
    async fn sign_in_exchanges_the_code_with_its_verifier() {
        let server = Server::start(|_| {
            Reply::json(r#"{"access_token":"a","expires_in":3600,"refresh_token":"r"}"#)
        })
        .await;
        let client = server.client(None);
        let (seen, authorize_url) = tokio::sync::oneshot::channel();

        client
            .sign_in(|url| {
                let redirect = query(url, "redirect_uri");
                let params = format!("code=abc&state={}", query(url, "state"));
                tokio::spawn(visit(redirect, params));
                seen.send(url.to_owned()).unwrap();
                Ok(())
            })
            .await
            .unwrap();

        let authorize_url = authorize_url.await.unwrap();
        let form = server.requests()[0].form();
        assert_eq!(form["grant_type"], "authorization_code");
        assert_eq!(form["code"], "abc");
        assert_eq!(
            query(&authorize_url, "code_challenge"),
            pkce_challenge(&form["code_verifier"])
        );
        assert!(client.is_signed_in().await.unwrap());
        assert_eq!(client.access_token(None).await.unwrap(), "a");
        assert!(query(&authorize_url, "scope").contains(COVER_SCOPE));
        assert!(client.can_upload_covers().await.unwrap());
    }

    #[tokio::test]
    async fn an_older_sign_in_works_but_cannot_upload_covers() {
        let server = Server::start(|_| Reply::json(TOKEN)).await;
        let client = server.client(Some(stored_sign_in()));

        assert!(client.is_signed_in().await.unwrap());
        client.access_token(None).await.unwrap();
        assert!(!client.can_upload_covers().await.unwrap());
    }

    #[tokio::test]
    async fn the_granted_scopes_are_kept() {
        for (granted, expected) in [
            ("user-top-read ugc-image-upload", true),
            ("user-top-read", false),
        ] {
            let reply = format!(r#"{{"access_token":"a","expires_in":3600,"scope":"{granted}"}}"#);
            let server = Server::start(move |_| Reply::json(&reply)).await;
            let client = server.client(Some(stored_sign_in()));

            client.access_token(None).await.unwrap();

            assert_eq!(client.can_upload_covers().await.unwrap(), expected);
        }
    }

    #[tokio::test]
    async fn a_second_sign_in_cancels_the_first() {
        let server = Server::start(|_| Reply::json(TOKEN)).await;
        let client = server.client(None);
        let (opened, first_opened) = tokio::sync::oneshot::channel();
        let first = tokio::spawn({
            let client = client.clone();
            async move {
                client
                    .sign_in(|_| {
                        opened.send(()).unwrap();
                        Ok(())
                    })
                    .await
            }
        });
        first_opened.await.unwrap();

        let second = client
            .sign_in(|url| {
                let params = format!("error=access_denied&state={}", query(url, "state"));
                tokio::spawn(visit(query(url, "redirect_uri"), params));
                Ok(())
            })
            .await;

        assert_eq!(
            first.await.unwrap().unwrap_err().kind,
            ErrorKind::NotSignedIn
        );
        assert_eq!(second.unwrap_err().kind, ErrorKind::NotSignedIn);
        assert!(server.requests().is_empty());
    }

    #[tokio::test]
    async fn refresh_stores_a_rotated_token_and_keeps_the_sign_in_date() {
        let server = Server::start(|_| {
            Reply::json(r#"{"access_token":"a","expires_in":3600,"refresh_token":"rotated"}"#)
        })
        .await;
        let store = stored_sign_in();
        let client = server.client(Some(store.clone()));
        let before: StoredSignIn = serde_json::from_str(&store.load().unwrap().unwrap()).unwrap();

        client.access_token(None).await.unwrap();

        let after: StoredSignIn = serde_json::from_str(&store.load().unwrap().unwrap()).unwrap();
        assert_eq!(after.refresh_token, "rotated");
        assert_eq!(after.authorized_at, before.authorized_at);
        assert_eq!(server.requests()[0].form()["refresh_token"], "refresh");
    }

    #[tokio::test]
    async fn concurrent_callers_share_one_refresh() {
        let server = Server::start(|_| Reply::json(TOKEN)).await;
        let client = server.client(Some(stored_sign_in()));

        let (a, b, c) = tokio::join!(
            client.access_token(None),
            client.access_token(None),
            client.access_token(None)
        );

        assert!(a.is_ok() && b.is_ok() && c.is_ok());
        assert_eq!(server.requests().len(), 1);
    }

    #[tokio::test]
    async fn invalid_grant_forgets_the_sign_in() {
        let server = Server::start(|_| Reply::new(400, r#"{"error":"invalid_grant"}"#)).await;
        let store = stored_sign_in();
        let client = server.client(Some(store.clone()));

        let error = client.access_token(None).await.unwrap_err();

        assert_eq!(error.kind, ErrorKind::NotSignedIn);
        assert!(store.load().unwrap().is_none());
    }

    #[tokio::test]
    async fn a_temporary_refresh_failure_keeps_the_sign_in() {
        for (status, body) in [(503, ""), (429, ""), (400, r#"{"error":"invalid_client"}"#)] {
            let server = Server::start(move |_| Reply::new(status, body)).await;
            let store = stored_sign_in();
            let client = server.client(Some(store.clone()));

            client.access_token(None).await.unwrap_err();

            assert!(store.load().unwrap().is_some(), "status {status}");
        }
    }

    #[tokio::test]
    async fn an_old_sign_in_counts_as_signed_out() {
        let server = Server::start(|_| Reply::json(TOKEN)).await;
        let client = server.client(Some(expired_sign_in()));

        assert!(!client.is_signed_in().await.unwrap());
        let error = client.access_token(None).await.unwrap_err();

        assert_eq!(error.kind, ErrorKind::NotSignedIn);
        assert!(server.requests().is_empty());
    }

    #[tokio::test]
    async fn sign_out_deletes_the_stored_token() {
        let server = Server::start(|_| Reply::json(TOKEN)).await;
        let store = stored_sign_in();
        let client = server.client(Some(store.clone()));

        client.sign_out().await.unwrap();

        assert!(store.load().unwrap().is_none());
    }

    #[tokio::test]
    async fn a_revoked_sign_in_is_announced() {
        let server = Server::start(|_| Reply::new(400, r#"{"error":"invalid_grant"}"#)).await;
        let client = server.client(Some(stored_sign_in()));
        assert!(client.is_signed_in().await.unwrap());
        let mut changes = client.sign_in_changes();
        changes.mark_unchanged();

        client.access_token(None).await.unwrap_err();

        assert!(changes.has_changed().unwrap());
        assert_eq!(*changes.borrow(), SignIn::SignedOut);
        assert!(!client.is_signed_in().await.unwrap());
    }

    #[tokio::test]
    async fn the_credential_store_is_read_once() {
        #[derive(Default)]
        struct Counting(std::sync::atomic::AtomicUsize);
        impl SecretStore for Counting {
            fn load(&self) -> Result<Option<String>> {
                self.0.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                Ok(None)
            }
            fn save(&self, _: &str) -> Result<()> {
                Ok(())
            }
            fn delete(&self) -> Result<()> {
                Ok(())
            }
        }
        let store = Arc::new(Counting::default());
        let client = SpotifyClient::with_store(store.clone()).unwrap();

        for _ in 0..3 {
            assert!(!client.is_signed_in().await.unwrap());
        }

        assert_eq!(store.0.load(std::sync::atomic::Ordering::Relaxed), 1);
    }

    #[test]
    fn client_id_must_be_32_hex_characters() {
        let client =
            SpotifyClient::with_store(Arc::new(super::super::MemoryStore::default())).unwrap();
        assert!(client.set_client_id("abc").is_err());
        assert!(client.set_client_id(&"g".repeat(32)).is_err());
        assert!(!client.has_client_id());
        assert!(client.set_client_id(&"0aF9".repeat(8)).is_ok());
        assert!(client.has_client_id());
    }
}
