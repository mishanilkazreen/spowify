//! Stand-ins for Soloist in tests.

use std::net::SocketAddr;
use std::path::{Path, PathBuf};

use futures_util::{SinkExt, StreamExt};
use serde_json::Value;
use tokio::net::{TcpListener, TcpStream};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{WebSocketStream, accept_async};

/// A local WebSocket server that says only what the test tells it to.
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

    /// The name of the next command received.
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

/// A folder that is deleted when dropped.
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
        // A leftover temp folder is harmless.
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
