//! Sends requests to the Web API and handles retries and rate limits.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use reqwest::header::{CONTENT_LENGTH, CONTENT_TYPE, RETRY_AFTER};
use reqwest::{Method, Response, StatusCode};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use tokio::sync::{MutexGuard, watch};

use crate::error::{AppError, ErrorKind, Result};

use super::{SpotifyClient, internal, invalid, lock};

const PREMIUM_REQUIRED: &str = "PREMIUM_REQUIRED";
/// The longest delay to wait for before retrying a read.
const SHORT_WAIT: Duration = Duration::from_secs(5);
const MAX_WAIT: Duration = Duration::from_secs(7 * 24 * 60 * 60);
const DEFAULT_WAIT: Duration = Duration::from_secs(5);
const RATE_LIMIT_RETRIES: u32 = 3;
const SERVER_ERROR_RETRIES: u32 = 2;
const BACKOFF: Duration = Duration::from_millis(250);
/// The shortest time between the starts of two background requests.
const BACKGROUND_GAP: Duration = Duration::from_millis(250);
/// How long background requests wait after a limit ends.
const BACKGROUND_REST: Duration = Duration::from_secs(30);

/// When Spotify accepts requests again.
#[derive(Default)]
pub(super) struct Limits {
    rate: Option<Instant>,
    /// By endpoint, because Spotify doesn't say which ones share a quota.
    quotas: HashMap<String, Instant>,
}

impl Limits {
    /// Returns when the longest limit ends, and whether it is a used-up quota.
    fn until(&self, path: &str) -> Option<(Instant, bool)> {
        let quota = self.quotas.get(&without_ids(path)).copied();
        let until = self.rate.max(quota)?;
        Some((until, quota == Some(until)))
    }
}

/// Counts a request made for the user until it is dropped.
struct UserRequest<'a>(&'a watch::Sender<usize>);

impl<'a> UserRequest<'a> {
    fn start(running: &'a watch::Sender<usize>) -> Self {
        running.send_modify(|count| *count += 1);
        Self(running)
    }
}

impl Drop for UserRequest<'_> {
    fn drop(&mut self) {
        self.0.send_modify(|count| *count -= 1);
    }
}

#[derive(Clone, Copy)]
pub(super) enum Body<'a> {
    Empty,
    Json(&'a Value),
    /// A JPEG as Base64 text.
    Jpeg(&'a str),
}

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

    pub(super) async fn send(
        &self,
        method: Method,
        path: &str,
        query: &[(&str, &str)],
        body: Option<&Value>,
    ) -> Result<Response> {
        let body = body.map_or(Body::Empty, Body::Json);
        self.send_body(method, path, query, body).await
    }

    /// Sends a request. Only reads are retried, so that a change isn't made twice.
    pub(super) async fn send_body(
        &self,
        method: Method,
        path: &str,
        query: &[(&str, &str)],
        body: Body<'_>,
    ) -> Result<Response> {
        let _user_request =
            (!self.background).then(|| UserRequest::start(&self.inner.user_requests));
        let _turn = if self.background {
            Some(self.background_turn().await)
        } else {
            None
        };
        let url = format!("{}{path}", self.inner.endpoints.api);
        let safe = method == Method::GET;
        let mut rejected: Option<String> = None;
        let mut rate_limit_retries = 0;
        let mut server_error_retries = 0;
        loop {
            self.wait_for_limit(path).await?;
            let token = self.access_token(rejected.as_deref()).await?;
            let mut request = self
                .inner
                .http
                .request(method.clone(), &url)
                .query(query)
                .bearer_auth(&token);
            request = match body {
                Body::Json(body) => request.json(body),
                Body::Jpeg(text) => request
                    .header(CONTENT_TYPE, "image/jpeg")
                    .body(text.to_owned()),
                Body::Empty if safe => request,
                // Spotify rejects writes without a content length.
                Body::Empty => request.header(CONTENT_LENGTH, 0),
            };
            let response = request.send().await.map_err(|_| unreachable())?;

            let status = response.status();
            tracing::debug!(%method, path = %without_ids(path), status = status.as_u16(), "Spotify request");
            if status.is_success() {
                return Ok(response);
            }
            if status == StatusCode::UNAUTHORIZED && rejected.is_none() {
                rejected = Some(token);
                continue;
            }
            if status == StatusCode::TOO_MANY_REQUESTS {
                let wait = retry_after(&response);
                let quota = reason(response).await == "QUOTA_EXCEEDED";
                tracing::warn!(%method, path = %without_ids(path), quota, wait_secs = wait.as_secs(), "Spotify limit reached");
                self.remember_limit(path, quota, wait);
                let retry = safe && !self.background && wait <= SHORT_WAIT;
                if quota {
                    return Err(quota_exceeded(wait));
                }
                if !retry || rate_limit_retries == RATE_LIMIT_RETRIES {
                    return Err(rate_limited(wait));
                }
                rate_limit_retries += 1;
                continue;
            }
            if status.is_server_error() && safe && server_error_retries < SERVER_ERROR_RETRIES {
                server_error_retries += 1;
                tokio::time::sleep(BACKOFF * server_error_retries).await;
                continue;
            }
            if status == StatusCode::FORBIDDEN && reason(response).await == PREMIUM_REQUIRED {
                return Err(premium_required());
            }
            return Err(status_error(status));
        }
    }

    fn remember_limit(&self, path: &str, quota: bool, wait: Duration) {
        let mut limits = lock(&self.inner.limits);
        let until = Instant::now() + wait;
        if quota {
            let known = limits.quotas.entry(without_ids(path)).or_insert(until);
            *known = until.max(*known);
        } else {
            limits.rate = limits.rate.max(Some(until));
        }
    }

    /// Waits for a short limit to end. Background requests fail at any limit.
    async fn wait_for_limit(&self, path: &str) -> Result<()> {
        let mut waits = 0;
        while let Some((left, quota)) = self.limit_left(path) {
            if quota {
                return Err(quota_exceeded(left));
            }
            if self.background || left > SHORT_WAIT || waits == RATE_LIMIT_RETRIES {
                return Err(rate_limited(left));
            }
            waits += 1;
            tokio::time::sleep(left).await;
        }
        Ok(())
    }

    fn limit_left(&self, path: &str) -> Option<(Duration, bool)> {
        let (mut until, quota) = lock(&self.inner.limits).until(path)?;
        if self.background {
            until += BACKGROUND_REST;
        }
        let left = until.saturating_duration_since(Instant::now());
        (!left.is_zero()).then_some((left, quota))
    }

    /// Waits until no other request is running. Hold the guard until the request ends.
    async fn background_turn(&self) -> MutexGuard<'_, Option<Instant>> {
        let mut last_start = self.inner.background_turn.lock().await;
        if let Some(last_start) = *last_start {
            tokio::time::sleep_until((last_start + BACKGROUND_GAP).into()).await;
        }
        let mut user_requests = self.inner.user_requests.subscribe();
        // This only fails if the sender is gone.
        let _ = user_requests.wait_for(|count| *count == 0).await;
        *last_start = Some(Instant::now());
        last_start
    }
}

/// Returns the reason in an error response, or an empty string.
async fn reason(response: Response) -> String {
    let body = response.json::<ErrorBody>().await.ok();
    body.and_then(|body| body.error.reason).unwrap_or_default()
}

fn premium_required() -> AppError {
    AppError::new(
        ErrorKind::PremiumRequired,
        "Spotify Premium is needed for this.",
    )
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
            format!(
                "Spotify is limiting requests. Try again in {}.",
                wait_text(secs)
            ),
        )
    }
}

fn quota_exceeded(wait: Duration) -> AppError {
    let error = rate_limited(wait);
    let left = wait_text(error.retry_after_secs.unwrap_or_default());
    AppError {
        kind: ErrorKind::QuotaExceeded,
        message: format!("Spotify's limit for this is used up. Try again in {left}."),
        ..error
    }
}

/// Formats a wait in seconds, minutes or hours, rounded up.
fn wait_text(secs: u64) -> String {
    match secs {
        0..=90 => format!("{secs} s"),
        91..=5400 => format!("{} min", secs.div_ceil(60)),
        _ => format!("{} hr", secs.div_ceil(3600)),
    }
}

/// Replaces the ID in a path with `{id}`.
fn without_ids(path: &str) -> String {
    let mut parts: Vec<_> = path.split('/').collect();
    if let [_, "albums" | "artists" | "playlists" | "users", id, ..] = parts[..]
        && !id.is_empty()
    {
        parts[2] = "{id}";
    }
    parts.join("/")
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

    /// Returns `replies` in order and repeats the last one.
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

    #[test]
    fn waits_are_rounded_up() {
        assert_eq!(wait_text(30), "30 s");
        assert_eq!(wait_text(121), "3 min");
        assert_eq!(wait_text(7201), "3 hr");
    }

    #[test]
    fn logged_paths_have_no_ids() {
        assert_eq!(
            without_ids("/playlists/4ez/tracks"),
            "/playlists/{id}/tracks"
        );
        assert_eq!(without_ids("/artists/4ez"), "/artists/{id}");
        assert_eq!(without_ids("/me/top/artists"), "/me/top/artists");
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
    async fn a_spent_quota_only_blocks_its_own_endpoint() {
        let quota = r#"{"error":{"status":429,"reason":"QUOTA_EXCEEDED"}}"#;
        for (limited, open) in [("/search", "/me"), ("/artists/a/albums", "/artists/a")] {
            let server = Server::api(move |request| {
                if request.path == limited {
                    Reply::new(429, quota).retry_after(120)
                } else {
                    Reply::json("{}")
                }
            })
            .await;
            let client = server.client(Some(stored_sign_in()));

            for _ in 0..2 {
                let result = client.send(Method::GET, limited, &[], None).await;
                assert_eq!(result.unwrap_err().kind, ErrorKind::QuotaExceeded);
            }
            client.send(Method::GET, open, &[], None).await.unwrap();

            assert_eq!(server.api_requests().len(), 2, "{limited}");
        }
    }

    #[tokio::test]
    async fn background_requests_wait_for_the_users() {
        let server = Server::api(|_| Reply::json("{}")).await;
        let client = server.client(Some(stored_sign_in()));
        let user_request = UserRequest::start(&client.inner.user_requests);
        let background = client.in_background();
        let waiting = tokio::spawn(async move {
            background
                .send(Method::GET, "/slow", &[], None)
                .await
                .map(drop)
        });
        tokio::task::yield_now().await;

        client.send(Method::GET, "/fast", &[], None).await.unwrap();
        assert_eq!(server.api_requests().len(), 1);
        drop(user_request);
        waiting.await.unwrap().unwrap();

        let paths: Vec<_> = server.api_requests().into_iter().map(|r| r.path).collect();
        assert_eq!(paths, ["/fast", "/slow"]);
    }

    #[tokio::test]
    async fn background_requests_stop_first_and_return_last() {
        let server = server(vec![Reply::new(429, "").retry_after(0), Reply::json("{}")]).await;
        let client = server.client(Some(stored_sign_in()));
        let background = client.in_background();

        let limited = background.send(Method::GET, "/x", &[], None).await;
        assert_eq!(limited.unwrap_err().kind, ErrorKind::RateLimited);
        assert_eq!(server.api_requests().len(), 1);

        client.send(Method::GET, "/x", &[], None).await.unwrap();
        let resting = background.send(Method::GET, "/x", &[], None).await;
        assert_eq!(resting.unwrap_err().retry_after_secs, Some(30));
        assert_eq!(server.api_requests().len(), 2);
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
        for (method, body, kind) in [
            (Method::GET, quota, ErrorKind::QuotaExceeded),
            (Method::POST, "", ErrorKind::RateLimited),
        ] {
            let server = server(vec![Reply::new(429, body).retry_after(0)]).await;

            let error = call(&server, method).await.unwrap_err();

            assert_eq!(error.kind, kind);
            assert_eq!(server.api_requests().len(), 1);
        }
    }

    #[tokio::test]
    async fn a_refusal_for_lack_of_premium_is_told_apart() {
        let premium = r#"{"error":{"status":403,"reason":"PREMIUM_REQUIRED"}}"#;
        for (body, kind) in [
            (premium, ErrorKind::PremiumRequired),
            (r#"{"error":{"status":403}}"#, ErrorKind::Forbidden),
            ("Forbidden", ErrorKind::Forbidden),
        ] {
            let server = server(vec![Reply::new(403, body)]).await;

            let error = call(&server, Method::PUT).await.unwrap_err();

            assert_eq!(error.kind, kind, "{body}");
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
