//! Fake versions of Soloist for tests.

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use futures_util::{SinkExt, StreamExt};
use serde_json::Value;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{WebSocketStream, accept_async};

use super::client::{Shared, Soloist};
use super::process::{Config, Control};

/// Creates a handle without a supervisor. Its requests go to the receiver.
pub(super) fn detached(shared: Arc<Shared>) -> (Soloist, mpsc::Receiver<Control>) {
    let (control, messages) = mpsc::channel(8);
    let config = Config {
        executable: PathBuf::new(),
        data_dir: PathBuf::new(),
        cache_dir: PathBuf::new(),
        device_name: shared.device_name.clone(),
        cache_size_mb: None,
    };
    let player = Soloist {
        shared,
        control,
        config: Arc::new(config),
        supervisor: tokio::spawn(std::future::pending::<()>()).abort_handle(),
        runtime: tokio::runtime::Handle::current(),
    };
    (player, messages)
}

/// A local WebSocket server that only sends what the test tells it to.
pub(super) struct FakeSoloist {
    listener: TcpListener,
}

impl FakeSoloist {
    pub(super) async fn bind() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        Self { listener }
    }

    pub(super) fn address(&self) -> SocketAddr {
        self.listener.local_addr().expect("address")
    }

    pub(super) async fn accept(&self) -> FakeSocket {
        let (stream, _) = self.listener.accept().await.expect("accept");
        FakeSocket(accept_async(stream).await.expect("handshake"))
    }
}

pub(super) struct FakeSocket(WebSocketStream<TcpStream>);

impl FakeSocket {
    pub(super) async fn message(&mut self) -> Value {
        let message = self.0.next().await.expect("open").expect("frame");
        serde_json::from_str(message.to_text().expect("text")).expect("json")
    }

    /// Returns the name of the next command received.
    pub(super) async fn command(&mut self) -> String {
        self.message().await["command"]
            .as_str()
            .expect("command name")
            .to_owned()
    }

    pub(super) async fn send(&mut self, value: Value) {
        let message = Message::text(value.to_string());
        self.0.send(message).await.expect("send");
    }
}

/// A temporary folder that is deleted when dropped.
pub(super) struct TempDir(PathBuf);

impl TempDir {
    pub(super) fn new(label: &str) -> Self {
        let name = format!("undertone-{label}-{}", std::process::id());
        let path = std::env::temp_dir().join(name);
        std::fs::create_dir_all(&path).expect("temp dir");
        Self(path)
    }

    pub(super) fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        // It doesn't matter if a temporary folder is left behind.
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
