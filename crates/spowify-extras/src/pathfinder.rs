//! Queries the service behind Spotify's own apps. Each query is named by a hash that Spotify can
//! drop at any time.

use std::time::Duration;

use reqwest::StatusCode;
use reqwest::header::RETRY_AFTER;
use serde_json::{Value, json};

use crate::cache::{DEFAULT_WAIT, MAX_WAIT};
use crate::error::{Error, Result};

pub const ENDPOINT: &str = "https://api-partner.spotify.com/pathfinder/v2/query";

/// Builds the body of a query.
pub fn query(operation: &str, hash: &str, variables: Value) -> Value {
    json!({
        "operationName": operation,
        "variables": variables,
        "extensions": {"persistedQuery": {"version": 1, "sha256Hash": hash}},
    })
}

pub async fn ask(
    http: &reqwest::Client,
    address: &str,
    token: &str,
    client_token: &str,
    query: &Value,
) -> Result<Vec<u8>> {
    let response = http
        .post(address)
        .bearer_auth(token)
        .header("client-token", client_token)
        .json(query)
        .send()
        .await
        .map_err(|_| Error::Network)?;
    let status = response.status();
    if status == StatusCode::TOO_MANY_REQUESTS {
        let header = response.headers().get(RETRY_AFTER);
        let seconds = header.and_then(|value| value.to_str().ok()?.trim().parse().ok());
        let wait = seconds
            .map_or(DEFAULT_WAIT, Duration::from_secs)
            .min(MAX_WAIT);
        return Err(Error::RateLimited {
            retry_after_secs: wait.as_secs(),
        });
    }
    let body = response.bytes().await.map_err(|_| Error::Network)?;
    if status == StatusCode::PRECONDITION_FAILED || refuses_the_hash(&body) {
        return Err(Error::QueryRefused);
    }
    match status {
        status if status.is_success() => Ok(body.into()),
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => Err(Error::Forbidden),
        status if status.is_server_error() => Err(Error::Network),
        _ => Err(Error::BadAnswer),
    }
}

fn refuses_the_hash(body: &[u8]) -> bool {
    let answer: Value = serde_json::from_slice(body).unwrap_or_default();
    let errors = answer["errors"].as_array();
    errors.into_iter().flatten().any(|error| {
        error["message"]
            .as_str()
            .is_some_and(|message| message.contains("PersistedQueryNotFound"))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::http_server;

    async fn answer(status: &str, headers: &str, body: &str) -> (Result<Vec<u8>>, String) {
        let (address, request) = http_server(status, headers, body).await;
        let http = reqwest::Client::builder().no_proxy().build().unwrap();
        let query = query("getAlbum", "abc", json!({}));
        let answer = ask(&http, &address, "token", "client", &query).await;
        (answer, request.await.unwrap())
    }

    #[tokio::test]
    async fn sends_both_tokens_and_returns_the_answer() {
        let (answer, request) = answer("200 OK", "", r#"{"data":1}"#).await;

        assert_eq!(answer.unwrap(), br#"{"data":1}"#);
        let request = request.to_lowercase();
        assert!(request.contains("authorization: bearer token"));
        assert!(request.contains("client-token: client"));
        assert!(request.contains(r#""sha256hash":"abc""#));
    }

    #[tokio::test]
    async fn tells_a_refused_hash_and_a_limit_apart() {
        let refused = r#"{"errors":[{"message":"PersistedQueryNotFound"}]}"#;
        for status in ["200 OK", "400 Bad Request", "412 Precondition Failed"] {
            let (answer, _) = answer(status, "", refused).await;
            assert!(matches!(answer, Err(Error::QueryRefused)), "{status}");
        }

        let (limited, _) = answer("429 Too Many Requests", "Retry-After: 120\r\n", "").await;
        assert!(matches!(
            limited,
            Err(Error::RateLimited {
                retry_after_secs: 120
            })
        ));
        let (broken, _) = answer("500 Internal Server Error", "", "").await;
        assert!(matches!(broken, Err(Error::Network)));
    }
}
