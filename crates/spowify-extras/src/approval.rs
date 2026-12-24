//! Asks the user to approve the session in the browser.

use std::time::Duration;

use serde::Deserialize;
use spowify_core::error::{AppError, ErrorKind, Result};
use spowify_core::spotify::{CallbackListener, pkce_challenge, random_token};

const TIMEOUT: Duration = Duration::from_secs(5 * 60);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(20);

#[derive(Clone)]
pub struct Approval {
    pub accounts: String,
    pub client_id: String,
    pub port: u16,
    pub timeout: Duration,
    pub http: reqwest::Client,
}

#[derive(Deserialize)]
struct TokenResponse {
    access_token: String,
}

impl Approval {
    pub fn new() -> Result<Self> {
        Ok(Self {
            accounts: "https://accounts.spotify.com".into(),
            // The session only accepts tokens for librespot's own Client ID.
            client_id: librespot_core::SessionConfig::default().client_id,
            // The only port that Client ID redirects to.
            port: 8898,
            timeout: TIMEOUT,
            http: http_client()?,
        })
    }

    /// Opens the approval page with `open_url`, waits for the answer and returns an access token.
    pub async fn run(&self, open_url: impl FnOnce(&str) -> Result<()>) -> Result<String> {
        let listener = CallbackListener::bind(self.port).await?;
        let redirect_uri = listener.redirect_uri()?;
        let verifier = random_token();
        let state = random_token();
        let url = url::Url::parse_with_params(
            &format!("{}/authorize", self.accounts),
            [
                ("client_id", self.client_id.as_str()),
                ("response_type", "code"),
                ("redirect_uri", &redirect_uri),
                ("scope", "streaming"),
                ("state", &state),
                ("code_challenge_method", "S256"),
                ("code_challenge", &pkce_challenge(&verifier)),
            ],
        )
        .map_err(|_| failed(ErrorKind::Internal))?;
        open_url(url.as_str())?;
        let code = listener.wait_for_code(&state, self.timeout).await?;

        let response = self
            .http
            .post(format!("{}/api/token", self.accounts))
            .form(&[
                ("grant_type", "authorization_code"),
                ("code", &code),
                ("redirect_uri", &redirect_uri),
                ("client_id", &self.client_id),
                ("code_verifier", &verifier),
            ])
            .send()
            .await
            .map_err(|_| failed(ErrorKind::Network))?;
        if !response.status().is_success() {
            return Err(failed(ErrorKind::NotSignedIn));
        }
        let tokens: TokenResponse = response
            .json()
            .await
            .map_err(|_| failed(ErrorKind::Internal))?;
        Ok(tokens.access_token)
    }
}

pub fn http_client() -> Result<reqwest::Client> {
    reqwest::Client::builder()
        .timeout(REQUEST_TIMEOUT)
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|_| failed(ErrorKind::Internal))
}

fn failed(kind: ErrorKind) -> AppError {
    AppError::new(kind, "Spotify didn't complete the approval. Try again.")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{NOWHERE, approval, http_server, visit};

    #[tokio::test]
    async fn exchanges_the_code_for_a_token() {
        let (accounts, request) = http_server("200 OK", "", r#"{"access_token":"t"}"#).await;
        let approval = approval(accounts);
        let (seen, address) = tokio::sync::oneshot::channel();

        let token = approval
            .run(|url| {
                visit(url);
                seen.send(url.to_owned()).unwrap();
                Ok(())
            })
            .await
            .unwrap();

        assert_eq!(token, "t");
        let address = address.await.unwrap();
        assert!(address.contains("scope=streaming"));
        assert!(address.contains("code_challenge_method=S256"));
        let request = request.await.unwrap();
        assert!(request.contains("code=abc"));
        assert!(request.contains("code_verifier="));
    }

    #[tokio::test]
    async fn a_busy_port_is_named() {
        let taken = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = taken.local_addr().unwrap().port();
        let approval = Approval {
            port,
            ..approval(NOWHERE.into())
        };

        let error = approval.run(|_| Ok(())).await.unwrap_err();

        assert!(error.message.contains(&format!("port {port} is in use")));
    }

    #[tokio::test]
    async fn gives_up_without_an_answer() {
        let approval = Approval {
            timeout: Duration::from_millis(10),
            ..approval(NOWHERE.into())
        };

        let error = approval.run(|_| Ok(())).await.unwrap_err();

        assert_eq!(error.kind, ErrorKind::NotSignedIn);
    }
}
