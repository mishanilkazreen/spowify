//! A fake web server for tests, mostly of the Spotify client.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::de::DeserializeOwned;
use serde_json::Value;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

use super::{Endpoints, MemoryStore, SecretStore, SpotifyClient, lock};

#[derive(Clone)]
pub(crate) struct Request {
    pub method: String,
    pub path: String,
    query: String,
    pub body: String,
    /// The request line and the headers.
    head: String,
}

impl Request {
    pub(crate) fn query(&self, name: &str) -> String {
        pairs(&self.query).remove(name).unwrap_or_default()
    }

    pub(crate) fn header(&self, name: &str) -> &str {
        let mut headers = self.head.lines().filter_map(|line| line.split_once(':'));
        let found = headers.find(|(other, _)| other.eq_ignore_ascii_case(name));
        found.map_or("", |(_, value)| value.trim())
    }

    pub(super) fn form(&self) -> HashMap<String, String> {
        pairs(&self.body)
    }

    pub(super) fn json(&self) -> Value {
        serde_json::from_str(&self.body).unwrap()
    }
}

fn pairs(encoded: &str) -> HashMap<String, String> {
    url::form_urlencoded::parse(encoded.as_bytes())
        .into_owned()
        .collect()
}

#[derive(Clone)]
pub(crate) struct Reply {
    status: u16,
    body: String,
    retry_after: Option<u64>,
}

impl Reply {
    pub(crate) fn new(status: u16, body: &str) -> Self {
        Self {
            status,
            body: body.to_owned(),
            retry_after: None,
        }
    }

    pub(crate) fn json(body: &str) -> Self {
        Self::new(200, body)
    }

    pub(crate) fn retry_after(mut self, secs: u64) -> Self {
        self.retry_after = Some(secs);
        self
    }
}

pub(crate) struct Server {
    url: String,
    seen: Arc<Mutex<Vec<Request>>>,
}

impl Server {
    pub(crate) async fn start(handler: impl Fn(&Request) -> Reply + Send + Sync + 'static) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::clone(&seen);
        let handler = Arc::new(handler);
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let (log, handler) = (Arc::clone(&log), Arc::clone(&handler));
                tokio::spawn(async move {
                    answer(stream, &log, handler.as_ref()).await;
                });
            }
        });
        Self { url, seen }
    }

    /// Starts a server that also answers token requests.
    pub(crate) async fn api(handler: impl Fn(&Request) -> Reply + Send + Sync + 'static) -> Self {
        Self::start(move |request| {
            if request.path == "/api/token" {
                Reply::json(r#"{"access_token":"access","expires_in":3600}"#)
            } else {
                handler(request)
            }
        })
        .await
    }

    /// Returns the address of a server that isn't there.
    pub(super) fn offline() -> Self {
        Self {
            url: "http://127.0.0.1:1".into(),
            seen: Arc::default(),
        }
    }

    pub(crate) fn url(&self) -> &str {
        &self.url
    }

    pub(crate) fn requests(&self) -> Vec<Request> {
        lock(&self.seen).clone()
    }

    pub(super) fn api_requests(&self) -> Vec<Request> {
        let mut requests = self.requests();
        requests.retain(|request| request.path != "/api/token");
        requests
    }

    pub(super) fn client(&self, store: Option<Arc<MemoryStore>>) -> SpotifyClient {
        let endpoints = Endpoints {
            accounts: self.url.clone(),
            api: self.url.clone(),
            redirect_port: 0,
        };
        let client = SpotifyClient::build(
            reqwest::Client::builder().no_proxy(),
            endpoints,
            store.unwrap_or_default(),
        )
        .unwrap();
        client.set_client_id(&"a".repeat(32)).unwrap();
        client
    }
}

async fn answer(
    mut stream: TcpStream,
    log: &Mutex<Vec<Request>>,
    handler: &(dyn Fn(&Request) -> Reply + Send + Sync),
) {
    let mut received = Vec::new();
    let request = loop {
        let mut chunk = [0_u8; 4096];
        let Ok(read @ 1..) = stream.read(&mut chunk).await else {
            return;
        };
        received.extend_from_slice(&chunk[..read]);
        if let Some(request) = parse(&received) {
            break request;
        }
    };
    let reply = handler(&request);
    lock(log).push(request);
    let retry_after = reply
        .retry_after
        .map_or_else(String::new, |secs| format!("Retry-After: {secs}\r\n"));
    let response = format!(
        "HTTP/1.1 {} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\
         {retry_after}Connection: close\r\n\r\n{}",
        reply.status,
        reply.body.len(),
        reply.body
    );
    let _ = stream.write_all(response.as_bytes()).await;
}

/// Reads a request. Returns `None` until all of it has arrived.
fn parse(received: &[u8]) -> Option<Request> {
    let text = std::str::from_utf8(received).ok()?;
    let (head, body) = text.split_once("\r\n\r\n")?;
    let length = head
        .lines()
        .filter_map(|line| line.split_once(':'))
        .find(|(name, _)| name.eq_ignore_ascii_case("content-length"))
        .and_then(|(_, value)| value.trim().parse::<usize>().ok())
        .unwrap_or(0);
    if body.len() < length {
        return None;
    }
    let mut request_line = head.split_whitespace();
    let method = request_line.next()?.to_owned();
    let target = request_line.next()?;
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    Some(Request {
        method,
        path: path.to_owned(),
        query: query.to_owned(),
        body: body.to_owned(),
        head: head.to_owned(),
    })
}

fn sign_in_from(authorized_at: u64) -> Arc<MemoryStore> {
    let store = MemoryStore::default();
    store
        .save(&format!(
            r#"{{"refresh_token":"refresh","authorized_at":{authorized_at}}}"#
        ))
        .unwrap();
    Arc::new(store)
}

pub(super) fn sign_in_with_scopes(scopes: &str) -> Arc<MemoryStore> {
    let store = stored_sign_in();
    let saved = store.load().unwrap().unwrap();
    let mut saved: Value = serde_json::from_str(&saved).unwrap();
    saved["scopes"] = scopes.into();
    store.save(&saved.to_string()).unwrap();
    store
}

pub(super) fn stored_sign_in() -> Arc<MemoryStore> {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    sign_in_from(now.as_secs() - 1000)
}

pub(super) fn expired_sign_in() -> Arc<MemoryStore> {
    sign_in_from(0)
}

pub(crate) fn signed_in(server: &Server) -> SpotifyClient {
    server.client(Some(stored_sign_in()))
}

pub(super) fn from_json<T: DeserializeOwned>(value: Value) -> T {
    serde_json::from_value(value).unwrap()
}
