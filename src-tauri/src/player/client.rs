//! The player handle and the WebSocket session behind it.

use std::future;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use tokio::net::TcpStream;
use tokio::sync::{mpsc, oneshot, watch};
use tokio::time::{Instant, sleep_until};
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use tokio_tungstenite::tungstenite::{self, Message};
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async_with_config};

use super::Player;
use super::process::Control;
use super::protocol::{Command, Event, queue_from};
use crate::error::{AppError, ErrorKind, Result};
use crate::model::{PlayerState, Queue, RepeatMode, SoloistStatus};

const MAX_FRAME_BYTES: usize = 4 * 1024 * 1024;

pub(super) type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

/// Handle to Soloist. Clones share one process.
#[derive(Clone)]
pub struct Soloist {
    pub(super) shared: Arc<Shared>,
    pub(super) control: mpsc::Sender<Control>,
}

/// What the handle, the supervisor and the session have in common.
pub(super) struct Shared {
    pub(super) device_name: String,
    pub(super) state: watch::Sender<PlayerState>,
    pub(super) queue: watch::Sender<Queue>,
    pub(super) status: watch::Sender<SoloistStatus>,
    /// Set while a session is connected.
    link: watch::Sender<Option<mpsc::Sender<Request>>>,
    reply_timeout: Duration,
    pairing_grace: Duration,
}

/// Commands to run back to back, stopping at the first failure.
pub(super) struct Request {
    commands: Vec<Command>,
    reply: oneshot::Sender<Result<()>>,
}

struct Pending {
    sent: Command,
    rest: std::vec::IntoIter<Command>,
    reply: oneshot::Sender<Result<()>>,
    deadline: Instant,
}

impl Shared {
    pub(super) fn new(device_name: String) -> Self {
        Self::with_timing(device_name, Duration::from_secs(5), Duration::from_secs(5))
    }

    pub(super) fn with_timing(
        device_name: String,
        reply_timeout: Duration,
        pairing_grace: Duration,
    ) -> Self {
        Self {
            device_name,
            state: watch::Sender::default(),
            queue: watch::Sender::default(),
            status: watch::Sender::new(SoloistStatus::Starting),
            link: watch::Sender::new(None),
            reply_timeout,
            pairing_grace,
        }
    }

    pub(super) fn set_status(&self, status: SoloistStatus) {
        self.status.send_if_modified(|current| {
            let changed = *current != status;
            *current = status;
            changed
        });
    }

    /// Forgets what was playing, for when Soloist stops or logs out.
    pub(super) fn clear_playback(&self) {
        self.state.send_replace(PlayerState::default());
        self.queue.send_replace(Queue::default());
    }

    pub(super) fn disconnect(&self) {
        self.link.send_replace(None);
    }
}

pub(super) async fn connect(address: SocketAddr) -> tungstenite::Result<Socket> {
    let config = WebSocketConfig::default()
        .max_message_size(Some(MAX_FRAME_BYTES))
        .max_frame_size(Some(MAX_FRAME_BYTES));
    let url = format!("ws://{address}");
    let (socket, _) = connect_async_with_config(url, Some(config), true).await?;
    Ok(socket)
}

/// Serves one connection until it drops or stops answering.
pub(super) async fn run_session(socket: Socket, shared: &Shared) {
    let (sender, requests) = mpsc::channel(16);
    shared.link.send_replace(Some(sender));
    Session {
        socket,
        shared,
        pending: None,
        logged_in: false,
        pairing_due: None,
    }
    .run(requests)
    .await;
    shared.disconnect();
}

struct Session<'a> {
    socket: Socket,
    shared: &'a Shared,
    pending: Option<Pending>,
    logged_in: bool,
    pairing_due: Option<Instant>,
}

impl Session<'_> {
    async fn run(mut self, mut requests: mpsc::Receiver<Request>) {
        loop {
            let reply_due = self.pending.as_ref().map(|pending| pending.deadline);
            tokio::select! {
                frame = self.socket.next() => match frame {
                    Some(Ok(Message::Text(text))) => {
                        if self.receive(&text).await.is_err() {
                            return;
                        }
                    }
                    Some(Ok(Message::Close(_)) | Err(_)) | None => return,
                    Some(Ok(_)) => {}
                },
                Some(request) = requests.recv(), if self.pending.is_none() => {
                    let mut commands = request.commands.into_iter();
                    if request.reply.is_closed() {
                        continue;
                    }
                    if self.send_next(&mut commands, request.reply).await.is_err() {
                        return;
                    }
                }
                () = at(reply_due) => {
                    // A late `error` would look like the next command's, so start over.
                    self.finish(Err(unavailable("Soloist did not answer in time")));
                    return;
                }
                () = at(self.pairing_due) => {
                    self.pairing_due = None;
                    self.shared.set_status(SoloistStatus::NeedsPairing {
                        device_name: self.shared.device_name.clone(),
                    });
                }
            }
        }
    }

    async fn send(&mut self, command: &Command) -> tungstenite::Result<()> {
        let json = command
            .to_json()
            .map_err(|error| tungstenite::Error::Io(error.into()))?;
        self.socket.send(Message::text(json)).await
    }

    /// Sends the next command, or reports success when none are left.
    async fn send_next(
        &mut self,
        commands: &mut std::vec::IntoIter<Command>,
        reply: oneshot::Sender<Result<()>>,
    ) -> tungstenite::Result<()> {
        let Some(command) = commands.next() else {
            // The caller may have stopped waiting.
            let _ = reply.send(Ok(()));
            return Ok(());
        };
        self.send(&command).await?;
        self.pending = Some(Pending {
            sent: command,
            rest: std::mem::take(commands),
            reply,
            deadline: Instant::now() + self.shared.reply_timeout,
        });
        Ok(())
    }

    fn finish(&mut self, result: Result<()>) {
        if let Some(pending) = self.pending.take() {
            // The caller may have stopped waiting.
            let _ = pending.reply.send(result);
        }
    }

    async fn advance(&mut self) -> tungstenite::Result<()> {
        let Some(mut pending) = self.pending.take() else {
            return Ok(());
        };
        self.send_next(&mut pending.rest, pending.reply).await
    }

    fn is_waiting_for(&self, name: &str) -> bool {
        self.pending
            .as_ref()
            .is_some_and(|pending| pending.sent.name() == name)
    }

    async fn receive(&mut self, text: &str) -> tungstenite::Result<()> {
        let event = match serde_json::from_str::<Event>(text) {
            Ok(event) => event,
            Err(error) => {
                tracing::debug!(category = ?error.classify(), "unreadable Soloist message");
                return Ok(());
            }
        };
        let state = &self.shared.state;
        match event {
            Event::AuthState {
                logged_in,
                is_active,
            } => return self.receive_auth(logged_in, is_active).await,
            Event::PlaybackState(snapshot) => state.send_modify(|state| snapshot.apply(state)),
            Event::PositionSync { position } => state.send_modify(|state| position.apply(state)),
            Event::TrackChanged { item } => {
                state.send_modify(|state| state.track = item.and_then(|item| item.into_track()));
            }
            Event::PlaybackChanged { status } => {
                state.send_modify(|state| state.status = status.into());
            }
            Event::VolumeChanged { volume } => state.send_modify(|state| state.volume = volume),
            Event::DeviceChanged { is_active } => {
                state.send_modify(|state| state.active = is_active);
            }
            Event::ContextChanged { context } => state.send_modify(|state| {
                state.context_uri = context.and_then(|context| context.into_context_uri());
            }),
            Event::OptionsChanged { options } => state.send_modify(|state| options.apply(state)),
            Event::QueueChanged { previous, upcoming } => {
                self.shared
                    .queue
                    .send_replace(queue_from(previous, upcoming));
                // `get_queue` has no `command_result`; this event is its answer.
                if self.is_waiting_for(Command::GetQueue.name()) {
                    return self.advance().await;
                }
            }
            Event::CommandResult { command } => {
                if self.is_waiting_for(&command) {
                    return self.advance().await;
                }
            }
            Event::Error { message } => self.finish(Err(unavailable(format!(
                "Soloist refused the command: {message}"
            )))),
            Event::Unknown => {}
        }
        Ok(())
    }

    async fn receive_auth(&mut self, logged_in: bool, is_active: bool) -> tungstenite::Result<()> {
        let was_logged_in = std::mem::replace(&mut self.logged_in, logged_in);
        if !logged_in {
            self.shared.clear_playback();
            // A saved session takes a moment to restore.
            self.pairing_due
                .get_or_insert_with(|| Instant::now() + self.shared.pairing_grace);
            return Ok(());
        }

        self.pairing_due = None;
        self.shared.set_status(SoloistStatus::Ready {
            device_name: self.shared.device_name.clone(),
        });
        self.shared
            .state
            .send_modify(|state| state.active = is_active);
        if !was_logged_in {
            self.send(&Command::GetState).await?;
            self.send(&Command::GetQueue).await?;
        }
        Ok(())
    }
}

async fn at(deadline: Option<Instant>) {
    match deadline {
        Some(deadline) => sleep_until(deadline).await,
        None => future::pending().await,
    }
}

fn unavailable(message: impl Into<String>) -> AppError {
    AppError::new(ErrorKind::PlayerUnavailable, message)
}

fn invalid(message: &str) -> AppError {
    AppError::new(ErrorKind::InvalidInput, message)
}

impl Soloist {
    async fn request(&self, commands: Vec<Command>) -> Result<()> {
        let not_connected = || unavailable("The player is not running");
        let link = self.shared.link.borrow().clone();
        let link = link.ok_or_else(not_connected)?;
        let (reply, result) = oneshot::channel();
        link.send(Request { commands, reply })
            .await
            .map_err(|_| not_connected())?;
        result.await.map_err(|_| not_connected())?
    }

    async fn command(&self, command: Command) -> Result<()> {
        self.request(vec![command]).await
    }
}

impl Player for Soloist {
    fn device_name(&self) -> &str {
        &self.shared.device_name
    }

    fn state(&self) -> watch::Receiver<PlayerState> {
        self.shared.state.subscribe()
    }

    fn queue_updates(&self) -> watch::Receiver<Queue> {
        self.shared.queue.subscribe()
    }

    fn status(&self) -> watch::Receiver<SoloistStatus> {
        self.shared.status.subscribe()
    }

    async fn resume(&self) -> Result<()> {
        self.command(Command::Play { uri: None }).await
    }

    async fn pause(&self) -> Result<()> {
        self.command(Command::Pause).await
    }

    async fn play_uri(&self, uri: &str) -> Result<()> {
        if !uri.starts_with("spotify:") {
            return Err(invalid("That is not a Spotify URI"));
        }
        let play = Command::Play {
            uri: Some(uri.to_owned()),
        };
        let is_active = self.shared.state.borrow().active;
        if is_active {
            self.command(play).await
        } else {
            self.request(vec![Command::Activate, play]).await
        }
    }

    async fn skip_next(&self) -> Result<()> {
        self.command(Command::SkipNext).await
    }

    async fn skip_previous(&self) -> Result<()> {
        self.command(Command::SkipPrev).await
    }

    async fn seek(&self, position_ms: u64) -> Result<()> {
        self.command(Command::Seek { position_ms }).await
    }

    async fn set_volume(&self, volume: u8) -> Result<()> {
        if volume > 100 {
            return Err(invalid("Volume goes from 0 to 100"));
        }
        self.command(Command::SetVolume { volume }).await
    }

    async fn set_shuffle(&self, enabled: bool) -> Result<()> {
        self.command(Command::SetShuffle { enabled }).await
    }

    async fn set_repeat(&self, mode: RepeatMode) -> Result<()> {
        self.request(Command::repeat(mode)).await
    }

    async fn add_to_queue(&self, uri: &str) -> Result<()> {
        if !uri.starts_with("spotify:track:") {
            return Err(invalid("Only tracks can be added to the queue"));
        }
        self.command(Command::AddToQueue {
            uri: uri.to_owned(),
        })
        .await
    }

    async fn queue(&self) -> Result<Queue> {
        self.command(Command::GetQueue).await?;
        Ok(self.shared.queue.borrow().clone())
    }

    async fn activate(&self) -> Result<()> {
        self.command(Command::Activate).await
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use tokio::task::JoinHandle;

    use super::*;
    use crate::model::PlaybackStatus;
    use crate::player::fake::{FakeSocket, FakeSoloist};

    async fn connected(reply_timeout: Duration) -> (Soloist, FakeSocket, JoinHandle<()>) {
        let server = FakeSoloist::bind().await;
        let shared = Arc::new(Shared::with_timing(
            "Test".into(),
            reply_timeout,
            Duration::from_millis(50),
        ));
        let (control, _) = mpsc::channel(1);
        let player = Soloist {
            shared: Arc::clone(&shared),
            control,
        };
        let address = server.address();
        let session = tokio::spawn(async move {
            let socket = connect(address).await.expect("connects");
            run_session(socket, &shared).await;
        });
        let socket = server.accept().await;
        player
            .shared
            .link
            .subscribe()
            .wait_for(Option::is_some)
            .await
            .expect("linked");
        (player, socket, session)
    }

    const LONG: Duration = Duration::from_secs(5);

    fn result_for(command: &str) -> serde_json::Value {
        json!({"type": "command_result", "command": command})
    }

    #[tokio::test]
    async fn waits_for_its_own_result() {
        let (player, mut socket, _session) = connected(LONG).await;
        let call = tokio::spawn({
            let player = player.clone();
            async move { player.pause().await }
        });

        assert_eq!(socket.command().await, "pause");
        socket.send(result_for("seek")).await;
        socket
            .send(json!({"type": "volume_changed", "volume": 7}))
            .await;
        player
            .state()
            .wait_for(|state| state.volume == 7)
            .await
            .expect("volume");
        assert!(!call.is_finished());
        socket.send(result_for("pause")).await;

        assert!(call.await.expect("joins").is_ok());
        assert_eq!(player.state().borrow().status, PlaybackStatus::Idle);
    }

    #[tokio::test]
    async fn repeat_sends_the_second_switch_after_the_first_result() {
        let (player, mut socket, _session) = connected(LONG).await;
        let call = tokio::spawn(async move { player.set_repeat(RepeatMode::Track).await });

        let first = socket.message().await;
        assert_eq!(first["command"], "set_repeat_context");
        assert_eq!(first["enabled"], false);
        socket.send(result_for("set_repeat_context")).await;
        let second = socket.message().await;
        assert_eq!(second["command"], "set_repeat_track");
        assert_eq!(second["enabled"], true);
        socket.send(result_for("set_repeat_track")).await;

        assert!(call.await.expect("joins").is_ok());
    }

    #[test]
    fn repeat_turns_the_other_switch_off_first() {
        let names = |mode| {
            Command::repeat(mode)
                .iter()
                .map(Command::name)
                .collect::<Vec<_>>()
        };
        let track_first = ["set_repeat_track", "set_repeat_context"];
        assert_eq!(names(RepeatMode::Off), track_first);
        assert_eq!(names(RepeatMode::Context), track_first);
        assert_eq!(
            names(RepeatMode::Track),
            ["set_repeat_context", "set_repeat_track"]
        );
    }

    #[tokio::test]
    async fn an_error_reply_fails_the_command() {
        let (player, mut socket, _session) = connected(LONG).await;
        let call = tokio::spawn(async move { player.set_repeat(RepeatMode::Off).await });

        socket.command().await;
        socket
            .send(json!({"type": "error", "message": "command requires authentication"}))
            .await;

        let error = call.await.expect("joins").expect_err("fails");
        assert_eq!(error.kind, ErrorKind::PlayerUnavailable);
        assert!(error.message.contains("requires authentication"));
    }

    #[tokio::test]
    async fn silence_times_out_and_drops_the_connection() {
        let (player, _socket, session) = connected(Duration::from_millis(50)).await;

        let error = player.pause().await.expect_err("times out");

        assert_eq!(error.kind, ErrorKind::PlayerUnavailable);
        session.await.expect("session ends");
        assert!(player.pause().await.is_err());
    }

    #[tokio::test]
    async fn login_requests_the_queue_and_queue_returns_it() {
        let (player, mut socket, _session) = connected(LONG).await;
        socket
            .send(json!({"type": "auth_state", "logged_in": true, "is_active": true}))
            .await;
        assert_eq!(socket.command().await, "get_state");
        assert_eq!(socket.command().await, "get_queue");

        let call = tokio::spawn({
            let player = player.clone();
            async move { player.queue().await }
        });
        assert_eq!(socket.command().await, "get_queue");
        socket
            .send(json!({"type": "queue_changed", "previous": [],
                "upcoming": [{"item": {"uri": "spotify:track:a"}}]}))
            .await;

        assert_eq!(call.await.expect("joins").expect("queue").upcoming.len(), 1);
        assert!(matches!(
            *player.status().borrow(),
            SoloistStatus::Ready { .. }
        ));
    }

    #[tokio::test]
    async fn staying_logged_out_means_pairing_is_needed() {
        let (player, mut socket, _session) = connected(LONG).await;
        socket
            .send(json!({"type": "auth_state", "logged_in": false}))
            .await;

        player
            .status()
            .wait_for(|status| matches!(status, SoloistStatus::NeedsPairing { .. }))
            .await
            .expect("needs pairing");
    }

    #[tokio::test]
    async fn playing_on_an_inactive_device_activates_it_first() {
        let (player, mut socket, _session) = connected(LONG).await;
        let call = tokio::spawn(async move { player.play_uri("spotify:album:a").await });

        assert_eq!(socket.command().await, "activate");
        socket.send(result_for("activate")).await;
        assert_eq!(socket.command().await, "play");
        socket.send(result_for("play")).await;

        assert!(call.await.expect("joins").is_ok());
    }
}
