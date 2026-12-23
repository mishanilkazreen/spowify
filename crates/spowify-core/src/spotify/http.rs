//! Sends requests to the Web API and handles retries and rate limits.

use std::time::{Duration, Instant};

use reqwest::header::{CONTENT_LENGTH, RETRY_AFTER};
use reqwest::{Method, Response, StatusCode};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::error::{AppError, ErrorKind, Result};

use super::{SpotifyClient, internal, invalid, lock};

/// The longest delay to wait for before retrying a read.
const SHORT_WAIT: Duration = Duration::from_secs(5);
const MAX_WAIT: Duration = Duration::from_secs(7 * 24 * 60 * 60);
const DEFAULT_WAIT: Duration = Duration::from_secs(5);
const RATE_LIMIT_RETRIES: u32 = 3;
const SERVER_ERROR_RETRIES: u32 = 2;
const BACKOFF: Duration = Duration::from_millis(250);

#[derive(Deserialize)]
struct ErrorBody {
    error: ErrorDetail,
}

#[derive(Deserialize)]
struct ErrorDetail {
    reason: Option<String>,
}

impl SpotifyClient {
    pub(super) async fn get<T: DeserializeOwned>(
        &self,
        path: &str,
        query: &[(&str, &str)],
    ) -> Result<T> {
        let response = self.send(Method::GET, path, query, None).await?;
        read_json(response).await
    }

    /// Sends a request. Only reads are retried after an unclear failure, so that a change isn't
    /// made twice.
    pub(super) async fn send(
        &self,
        method: Method,
        path: &str,
        query: &[(&str, &str)],
        body: Option<&Value>,
    ) -> Result<Response> {
        let url = format!("{}{path}", self.inner.endpoints.api);
        let safe = method == Method::GET;
        let mut rejected: Option<String> = None;
        let mut rate_limit_retries = 0;
        let mut server_error_retries = 0;
        loop {
            self.check_blocked()?;
            let token = self.access_token(rejected.as_deref()).await?;
            let mut request = self
                .inner
                .http
                .request(method.clone(), &url)
                .query(query)
                .bearer_auth(&token);
            request = match body {
                Some(body) => request.json(body),
                None if safe => request,
                // Spotify rejects writes without a content length.
                None => request.header(CONTENT_LENGTH, 0),
            };
            let response = request.send().await.map_err(|_| unreachable())?;

            let status = response.status();
            if status.is_success() {
                return Ok(response);
            }
            if status == StatusCode::UNAUTHORIZED && rejected.is_none() {
                rejected = Some(token);
                continue;
            }
            if status == StatusCode::TOO_MANY_REQUESTS {
                let wait = retry_after(&response);
                let quota = response
                    .json::<ErrorBody>()
                    .await
                    .is_ok_and(|body| body.error.reason.as_deref() == Some("QUOTA_EXCEEDED"));
                if safe && !quota && wait <= SHORT_WAIT && rate_limit_retries < RATE_LIMIT_RETRIES {
                    rate_limit_retries += 1;
                    tokio::time::sleep(wait).await;
                    continue;
                }
                *lock(&self.inner.blocked_until) = Some(Instant::now() + wait);
                return Err(rate_limited(wait));
            }
            if status.is_server_error() && safe && server_error_retries < SERVER_ERROR_RETRIES {
                server_error_retries += 1;
                tokio::time::sleep(BACKOFF * server_error_retries).await;
                continue;
            }
            return Err(status_error(status));
        }
    }

    fn check_blocked(&self) -> Result<()> {
        let until = *lock(&self.inner.blocked_until);
        match until.and_then(|until| until.checked_duration_since(Instant::now())) {
            Some(left) if !left.is_zero() => Err(rate_limited(left)),
            _ => Ok(()),
        }
    }
}

pub(super) async fn read_json<T: DeserializeOwned>(response: Response) -> Result<T> {
    response
        .json()
        .await
        .map_err(|_| internal("Spotify sent an unexpected response."))
}

pub(super) fn retry_after(response: &Response) -> Duration {
    response
        .headers()
        .get(RETRY_AFTER)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse().ok())
        .map_or(DEFAULT_WAIT, Duration::from_secs)
        .min(MAX_WAIT)
}

pub(super) fn rate_limited(wait: Duration) -> AppError {
    let secs = wait.as_secs() + u64::from(wait.subsec_nanos() > 0);
    AppError {
        retry_after_secs: Some(secs),
        ..AppError::new(
            ErrorKind::RateLimited,
            "Spotify is limiting requests. Try again later.",
        )
    }
}

pub(super) fn unreachable() -> AppError {
    AppError::new(ErrorKind::Network, "Couldn't reach Spotify.")
}

pub(super) fn server_error() -> AppError {
    AppError::new(ErrorKind::Network, "Spotify is having trouble. Try again.")
}

fn status_error(status: StatusCode) -> AppError {
    match status {
        StatusCode::UNAUTHORIZED => AppError::new(ErrorKind::NotSignedIn, "Sign in again."),
        StatusCode::FORBIDDEN => AppError::new(ErrorKind::Forbidden, "Spotify doesn't allow this."),
        StatusCode::NOT_FOUND => AppError::new(ErrorKind::NotFound, "Spotify couldn't find that."),
        StatusCode::BAD_REQUEST => invalid("Spotify rejected the request."),
        status if status.is_server_error() => server_error(),
        _ => internal("Spotify returned an unexpected error."),
    }
}

#[cfg(test)]
mod tests {
    use super::super::testing::{Reply, Server, stored_sign_in};
    use super::*;

    const TOKEN: &str = r#"{"access_token":"fresh","expires_in":3600}"#;

    /// Answers token requests, then returns `replies` in order. The last one is repeated.
    async fn server(replies: Vec<Reply>) -> Server {
        let next = std::sync::atomic::AtomicUsize::new(0);
        Server::start(move |request| {
            if request.path == "/api/token" {
                return Reply::json(TOKEN);
            }
            let index = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            replies[index.min(replies.len() - 1)].clone()
        })
        .await
    }

    async fn call(server: &Server, method: Method) -> Result<Response> {
        let client = server.client(Some(stored_sign_in()));
        client.send(method, "/x", &[], None).await
    }

    #[tokio::test]
    async fn refreshes_and_retries_once_after_401() {
        let server = server(vec![Reply::new(401, ""), Reply::json("{}")]).await;

        call(&server, Method::POST).await.unwrap();

        assert_eq!(server.api_requests().len(), 2);
        assert_eq!(server.requests().len(), 4);
    }

    #[tokio::test]
    async fn gives_up_after_a_second_401() {
        let server = server(vec![Reply::new(401, "")]).await;

        let error = call(&server, Method::GET).await.unwrap_err();

        assert_eq!(error.kind, ErrorKind::NotSignedIn);
        assert_eq!(server.api_requests().len(), 2);
    }

    #[tokio::test]
    async fn retries_a_read_after_a_short_wait() {
        let server = server(vec![Reply::new(429, "").retry_after(0), Reply::json("{}")]).await;

        call(&server, Method::GET).await.unwrap();

        assert_eq!(server.api_requests().len(), 2);
    }

    #[tokio::test]
    async fn a_long_wait_blocks_later_calls() {
        let server = server(vec![Reply::new(429, "").retry_after(120)]).await;
        let client = server.client(Some(stored_sign_in()));

        let first = client.send(Method::GET, "/x", &[], None).await.unwrap_err();
        let second = client.send(Method::GET, "/y", &[], None).await.unwrap_err();

        assert_eq!(first.kind, ErrorKind::RateLimited);
        assert_eq!(first.retry_after_secs, Some(120));
        assert_eq!(second.kind, ErrorKind::RateLimited);
        assert_eq!(server.api_requests().len(), 1);
    }

    #[tokio::test]
    async fn a_new_client_id_is_not_held_back_by_the_old_ones_limit() {
        let server = server(vec![
            Reply::new(429, "").retry_after(120),
            Reply::json("{}"),
        ])
        .await;
        let client = server.client(Some(stored_sign_in()));
        client.send(Method::GET, "/x", &[], None).await.unwrap_err();

        client.set_client_id(&"a".repeat(32)).unwrap();
        client.send(Method::GET, "/x", &[], None).await.unwrap_err();
        client.set_client_id(&"b".repeat(32)).unwrap();

        client.send(Method::GET, "/x", &[], None).await.unwrap();
    }

    #[tokio::test]
    async fn never_retries_a_spent_quota_or_a_limited_write() {
        let quota = r#"{"error":{"status":429,"reason":"QUOTA_EXCEEDED"}}"#;
        for (method, body) in [(Method::GET, quota), (Method::POST, "")] {
            let server = server(vec![Reply::new(429, body).retry_after(0)]).await;

            let error = call(&server, method).await.unwrap_err();

            assert_eq!(error.kind, ErrorKind::RateLimited);
            assert_eq!(server.api_requests().len(), 1);
        }
    }

    #[tokio::test]
    async fn retries_server_errors_only_for_reads() {
        for (method, expected) in [
            (Method::GET, 3),
            (Method::POST, 1),
            (Method::PUT, 1),
            (Method::DELETE, 1),
        ] {
            let server = server(vec![Reply::new(502, "secret detail")]).await;

            let error = call(&server, method.clone()).await.unwrap_err();

            assert_eq!(error.kind, ErrorKind::Network);
            assert!(!error.message.contains("secret"));
            assert_eq!(server.api_requests().len(), expected, "{method}");
        }
    }
}
