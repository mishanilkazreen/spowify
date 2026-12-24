//! A made-up session and servers, so that tests never reach Spotify.

use std::collections::VecDeque;
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use spowify_core::ExtrasChoice;
use spowify_core::error::{AppError, ErrorKind};
use spowify_core::spotify::{MemoryStore, SecretStore};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Notify;
use tokio::time::Instant;

use crate::approval::Approval;
use crate::error::{Error, Result};
use crate::extras::{ChoiceStore, Extras, Status};
use crate::link::{Call, ConnectError, Connector, Link, Login};

/// What the next connection attempt does.
pub enum Attempt {
    /// Connects as this user.
    As(&'static str),
    Fail(ConnectError),
}

type Answer = Box<dyn Fn(&Call) -> Result<Vec<u8>> + Send>;

pub struct Fake {
    /// Attempts beyond these connect as "me".
    pub attempts: Mutex<VecDeque<Attempt>>,
    pub connections: Mutex<Vec<(Instant, Login)>>,
    pub answer: Mutex<Answer>,
    pub calls: Mutex<Vec<Call>>,
    pub closed: AtomicBool,
    pub premium: AtomicBool,
    /// Makes calls never answer.
    pub silent: AtomicBool,
}

impl Default for Fake {
    fn default() -> Self {
        Self {
            attempts: Mutex::default(),
            connections: Mutex::default(),
            answer: Mutex::new(Box::new(|_| Err(Error::NotFound))),
            calls: Mutex::default(),
            closed: AtomicBool::new(false),
            premium: AtomicBool::new(true),
            silent: AtomicBool::new(false),
        }
    }
}

pub struct FakeConnector(Arc<Fake>);

pub struct FakeLink(Arc<Fake>, &'static str);

impl Connector for FakeConnector {
    type Link = FakeLink;

    async fn connect(&self, login: &Login) -> std::result::Result<FakeLink, ConnectError> {
        let fake = &self.0;
        let mut connections = fake.connections.lock().unwrap();
        connections.push((Instant::now(), login.clone()));
        match fake.attempts.lock().unwrap().pop_front() {
            Some(Attempt::Fail(error)) => Err(error),
            attempt => {
                fake.closed.store(false, Ordering::Relaxed);
                let user = match attempt {
                    Some(Attempt::As(user)) => user,
                    _ => "me",
                };
                Ok(FakeLink(Arc::clone(fake), user))
            }
        }
    }
}

impl Link for FakeLink {
    fn username(&self) -> String {
        self.1.into()
    }

    fn credential(&self) -> Option<String> {
        Some("reusable".into())
    }

    fn country(&self) -> String {
        "GB".into()
    }

    fn is_premium(&self) -> bool {
        self.0.premium.load(Ordering::Relaxed)
    }

    fn is_closed(&self) -> bool {
        self.0.closed.load(Ordering::Relaxed)
    }

    fn close(&self) {
        self.0.closed.store(true, Ordering::Relaxed);
    }

    async fn call(&self, call: &Call) -> Result<Vec<u8>> {
        self.0.calls.lock().unwrap().push(call.clone());
        // Lets a second caller ask while this one is loading.
        tokio::task::yield_now().await;
        if self.0.silent.load(Ordering::Relaxed) {
            std::future::pending::<()>().await;
        }
        (self.0.answer.lock().unwrap())(call)
    }
}

#[derive(Default)]
pub struct Choices {
    pub saved: Mutex<Vec<ExtrasChoice>>,
    /// Holds back the next save until notified.
    pub gate: Mutex<Option<Arc<Notify>>>,
    pub fails: AtomicBool,
}

impl ChoiceStore for Choices {
    fn save(
        &self,
        choice: ExtrasChoice,
    ) -> Pin<Box<dyn Future<Output = spowify_core::error::Result<()>> + Send + '_>> {
        let gate = self.gate.lock().unwrap().take();
        Box::pin(async move {
            if let Some(gate) = gate {
                gate.notified().await;
            }
            if self.fails.load(Ordering::Relaxed) {
                return Err(broken());
            }
            self.saved.lock().unwrap().push(choice);
            Ok(())
        })
    }
}

/// A credential store in memory that can be made slow or broken.
#[derive(Default)]
pub struct Secrets {
    memory: MemoryStore,
    /// Holds back the next save until the sender is used or dropped.
    pub gate: Mutex<Option<mpsc::Receiver<()>>>,
    pub saving: AtomicBool,
    pub delete_fails: AtomicBool,
}

impl SecretStore for Secrets {
    fn load(&self) -> spowify_core::error::Result<Option<String>> {
        self.memory.load()
    }

    fn save(&self, secret: &str) -> spowify_core::error::Result<()> {
        let gate = self.gate.lock().unwrap().take();
        if let Some(gate) = gate {
            self.saving.store(true, Ordering::Relaxed);
            let _ = gate.recv();
        }
        self.memory.save(secret)
    }

    fn delete(&self) -> spowify_core::error::Result<()> {
        if self.delete_fails.load(Ordering::Relaxed) {
            return Err(broken());
        }
        self.memory.delete()
    }
}

fn broken() -> AppError {
    AppError::new(ErrorKind::Internal, "broken on purpose")
}

/// An accounts address that no test reaches.
pub const NOWHERE: &str = "http://accounts.invalid";

pub fn approval(accounts: String) -> Approval {
    Approval {
        accounts,
        client_id: "client".into(),
        port: 0,
        timeout: Duration::from_secs(5),
        http: reqwest::Client::builder().no_proxy().build().unwrap(),
    }
}

/// A new folder for one test.
pub fn folder() -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let number = NEXT.fetch_add(1, Ordering::Relaxed);
    let name = format!("spowify-extras-{}-{number}", std::process::id());
    let folder = std::env::temp_dir().join(name);
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    folder
}

pub struct Setup {
    pub extras: Extras<FakeConnector>,
    pub fake: Arc<Fake>,
    pub secrets: Arc<Secrets>,
    pub choices: Arc<Choices>,
    pub folder: PathBuf,
}

impl Setup {
    pub fn new(choice: ExtrasChoice, saved: Option<&str>) -> Self {
        Self::in_folder(folder(), choice, saved, approval(NOWHERE.into()))
    }

    pub fn in_folder(
        folder: PathBuf,
        choice: ExtrasChoice,
        saved: Option<&str>,
        approval: Approval,
    ) -> Self {
        let fake = Arc::new(Fake::default());
        let secrets = Arc::new(Secrets::default());
        if let Some(saved) = saved {
            secrets.save(saved).unwrap();
        }
        let choices = Arc::new(Choices::default());
        let extras = Extras::with_parts(
            FakeConnector(Arc::clone(&fake)),
            secrets.clone(),
            choices.clone(),
            &folder,
            choice,
            approval,
        );
        Self {
            extras,
            fake,
            secrets,
            choices,
            folder,
        }
    }

    /// Returns a session that is connected and answers with `answer`.
    pub async fn ready(answer: impl Fn(&Call) -> Result<Vec<u8>> + Send + 'static) -> Self {
        let setup = Self::new(ExtrasChoice::Accepted, Some("saved"));
        *setup.fake.answer.lock().unwrap() = Box::new(answer);
        setup.extras.set_account(Some("me"));
        setup.wait_for(Status::Ready).await;
        setup
    }

    pub async fn wait_for(&self, status: Status) {
        let mut changes = self.extras.status();
        let reached = changes.wait_for(|current| *current == status);
        let in_time = tokio::time::timeout(Duration::from_secs(60), reached).await;
        assert!(
            in_time.is_ok(),
            "stayed at {:?}",
            *self.extras.status().borrow()
        );
    }

    pub fn connections(&self) -> usize {
        self.fake.connections.lock().unwrap().len()
    }
}

impl Drop for Setup {
    fn drop(&mut self) {
        // Windows may still hold the folder, and it is in the temp folder anyway.
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}

/// Answers one request. Returns the server's address and the request.
pub async fn http_server(
    status: &str,
    headers: &str,
    body: &str,
) -> (String, tokio::task::JoinHandle<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let response = format!(
        "HTTP/1.1 {status}\r\n{headers}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let request = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut request = Vec::new();
        let mut chunk = [0; 4096];
        while !is_whole(&request) {
            let read = stream.read(&mut chunk).await.unwrap();
            assert_ne!(read, 0, "the request was cut off");
            request.extend_from_slice(&chunk[..read]);
        }
        stream.write_all(response.as_bytes()).await.unwrap();
        stream.shutdown().await.unwrap();
        String::from_utf8(request).unwrap()
    });
    (address, request)
}

fn is_whole(request: &[u8]) -> bool {
    let text = String::from_utf8_lossy(request).to_lowercase();
    let Some((head, body)) = text.split_once("\r\n\r\n") else {
        return false;
    };
    let length = head
        .lines()
        .find_map(|line| line.strip_prefix("content-length:")?.trim().parse().ok());
    body.len() >= length.unwrap_or(0)
}

/// Acts as the browser: approves at once and follows the redirect back.
pub fn visit(address: &str) {
    let address = url::Url::parse(address).unwrap();
    let find = |name: &str| {
        let mut pairs = address.query_pairs();
        let found = pairs.find(|(key, _)| key == name).unwrap();
        found.1.into_owned()
    };
    let redirect = url::Url::parse(&find("redirect_uri")).unwrap();
    let port = redirect.port().unwrap();
    let request = format!(
        "GET /login?code=abc&state={} HTTP/1.1\r\nHost: x\r\n\r\n",
        find("state")
    );
    tokio::spawn(async move {
        let mut stream = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        stream.write_all(request.as_bytes()).await.unwrap();
        let mut page = Vec::new();
        stream.read_to_end(&mut page).await.unwrap();
    });
}
