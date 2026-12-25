//! The player handle and its WebSocket connection to Soloist.

use std::future;
use std::io;
use std::net::SocketAddr;
use std::sync::atomic::AtomicU32;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use tokio::net::TcpStream;
use tokio::runtime::Handle;
use tokio::sync::{mpsc, oneshot, watch};
use tokio::task::AbortHandle;
use tokio::time::{Instant, sleep_until, timeout};
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use tokio_tungstenite::tungstenite::{self, Message};
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async_with_config};

use super::Player;
use super::process::{Config, Control, Launch};
use super::protocol::{Command, Event, queue_from};
use crate::error::{AppError, ErrorKind, Result};
use crate::model::{PlayerState, Queue, RepeatMode, SoloistStatus};

const MAX_FRAME_BYTES: usize = 4 * 1024 * 1024;

pub(super) type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

/// Controls Soloist. Clones share the same process.
#[derive(Clone)]
pub struct Soloist {
    pub(super) shared: Arc<Shared>,
    pub(super) control: mpsc::Sender<Control>,
    pub(super) config: Arc<Config>,
    pub(super) supervisor: AbortHandle,
    pub(super) runtime: Handle,
}

/// State shared by the handle, the supervisor and the session.
pub(super) struct Shared {
    launch: Mutex<Launch>,
    /// The volume Soloist last reported, which survives restarts.
    volume: Mutex<Option<u8>>,
    /// The name Soloist says it uses, which can differ after a rename.
    reported_name: Mutex<Option<String>>,
    pub(super) state: watch::Sender<PlayerState>,
    pub(super) queue: watch::Sender<Queue>,
    pub(super) status: watch::Sender<SoloistStatus>,
    /// Soloist's status, and the download progress while installing.
    status_parts: Mutex<(SoloistStatus, Option<InstallProgress>)>,
    /// Locked during an install, so that only one runs at a time.
    pub(super) installing: tokio::sync::Mutex<()>,
    /// The id of the Soloist process, or 0.
    pub(super) child_id: AtomicU32,
    /// Set while connected to Soloist.
    link: watch::Sender<Option<mpsc::Sender<Request>>>,
    reply_timeout: Duration,
    pairing_grace: Duration,
}

/// Bytes received, and the total size if known.
type InstallProgress = (u64, Option<u64>);

/// Commands to run in order until one fails.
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
            launch: Mutex::new(Launch::named(device_name)),
            volume: Mutex::default(),
            reported_name: Mutex::default(),
            state: watch::Sender::default(),
            queue: watch::Sender::default(),
            status: watch::Sender::new(SoloistStatus::Starting),
            status_parts: Mutex::new((SoloistStatus::Starting, None)),
            installing: tokio::sync::Mutex::default(),
            child_id: AtomicU32::new(0),
            link: watch::Sender::new(None),
            reply_timeout,
            pairing_grace,
        }
    }

    pub(super) fn launch(&self) -> Launch {
        self.launch
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    pub(super) fn device_name(&self) -> String {
        self.launch().device_name
    }

    /// Sets the options for the next start and returns true if they changed.
    pub(super) fn replace_launch(&self, launch: Launch) -> bool {
        let mut current = self.launch.lock().unwrap_or_else(PoisonError::into_inner);
        let changed = *current != launch;
        *current = launch;
        changed
    }

    pub(super) fn last_volume(&self) -> Option<u8> {
        *self.volume.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(super) fn remember_volume(&self, volume: u8) {
        *self.volume.lock().unwrap_or_else(PoisonError::into_inner) = Some(volume);
    }

    pub(super) fn forget_reported_name(&self) {
        *self
            .reported_name
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = None;
    }

    pub(super) fn set_status(&self, status: SoloistStatus) {
        self.update_status(|current, _| *current = status);
    }

    /// Shows the download progress as the status, or the real status for `None`.
    pub(super) fn set_install_progress(&self, progress: Option<InstallProgress>) {
        self.update_status(|_, current| *current = progress);
    }

    fn update_status(&self, change: impl FnOnce(&mut SoloistStatus, &mut Option<InstallProgress>)) {
        // Keep the lock while publishing, so that updates stay in order.
        let mut parts = self
            .status_parts
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let (status, progress) = &mut *parts;
        change(status, progress);
        let shown = match *progress {
            Some((received_bytes, total_bytes)) => SoloistStatus::Installing {
                received_bytes,
                total_bytes,
            },
            None => status.clone(),
        };
        self.status.send_if_modified(|current| {
            let changed = *current != shown;
            *current = shown;
            changed
        });
    }

    /// Clears the playing song and queue after Soloist stops or logs out.
    pub(super) fn clear_playback(&self) {
        self.state.send_replace(PlayerState::default());
        self.queue.send_replace(Queue::default());
    }

    pub(super) fn disconnect(&self) {
        self.link.send_replace(None);
    }
}

pub(super) async fn connect(address: SocketAddr, limit: Duration) -> tungstenite::Result<Socket> {
    let config = WebSocketConfig::default()
        .max_message_size(Some(MAX_FRAME_BYTES))
        .max_frame_size(Some(MAX_FRAME_BYTES));
    let url = format!("ws://{address}");
    let connecting = connect_async_with_config(url, Some(config), true);
    let (socket, _) = timeout(limit, connecting)
        .await
        .map_err(|_| tungstenite::Error::Io(io::ErrorKind::TimedOut.into()))??;
    Ok(socket)
}

/// Handles one connection until it closes or stops responding.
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
    // The playing song is unknown until Soloist reconnects.
    shared.clear_playback();
    shared.set_status(SoloistStatus::Starting);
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
                    // A late error could be mistaken for the next command's answer, so reconnect.
                    self.finish(Err(unavailable("Soloist did not answer in time")));
                    return;
                }
                () = at(self.pairing_due) => {
                    self.pairing_due = None;
                    self.shared.set_status(SoloistStatus::NeedsPairing {
                        device_name: self.shared.device_name(),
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

    /// Sends the next command, or reports success if there are none left.
    async fn send_next(
        &mut self,
        commands: &mut std::vec::IntoIter<Command>,
        reply: oneshot::Sender<Result<()>>,
    ) -> tungstenite::Result<()> {
        let Some(command) = commands.next() else {
            // This fails if the caller stopped waiting.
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
            // This fails if the caller stopped waiting.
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
                device_name,
            } => {
                *self
                    .shared
                    .reported_name
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner) = device_name;
                return self.receive_auth(logged_in, is_active).await;
            }
            Event::PlaybackState(snapshot) => {
                if let Some(volume) = snapshot.volume() {
                    self.shared.remember_volume(volume);
                }
                state.send_modify(|state| snapshot.apply(state));
            }
            Event::PositionSync { position } => state.send_modify(|state| position.apply(state)),
            Event::TrackChanged { item } => {
                state.send_modify(|state| state.track = item.and_then(|item| item.into_track()));
            }
            Event::PlaybackChanged { status } => {
                state.send_modify(|state| state.status = status.into());
            }
            Event::VolumeChanged { volume } => {
                self.shared.remember_volume(volume);
                state.send_modify(|state| state.volume = volume);
            }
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
                // Soloist answers `get_queue` with this event instead of a `command_result`.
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
            // Wait before asking to pair, because Soloist needs a moment to restore a session.
            self.pairing_due
                .get_or_insert_with(|| Instant::now() + self.shared.pairing_grace);
            return Ok(());
        }

        self.pairing_due = None;
        self.shared.set_status(SoloistStatus::Ready {
            device_name: self.shared.device_name(),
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
    /// Returns the name that other devices see.
    pub fn visible_name(&self) -> String {
        let reported = self
            .shared
            .reported_name
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        reported
            .clone()
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| self.shared.device_name())
    }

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
    fn device_name(&self) -> String {
        self.shared.device_name()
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
    use crate::player::fake::{FakeSocket, FakeSoloist, detached};

    async fn connected(reply_timeout: Duration) -> (Soloist, FakeSocket, JoinHandle<()>) {
        let server = FakeSoloist::bind().await;
        let shared = Arc::new(Shared::with_timing(
            "Test".into(),
            reply_timeout,
            Duration::from_millis(50),
        ));
        let (player, _) = detached(Arc::clone(&shared));
        let address = server.address();
        let session = tokio::spawn(async move {
            let socket = connect(address, LONG).await.expect("connects");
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
    async fn the_name_soloist_reports_is_the_visible_one() {
        let (player, mut socket, _session) = connected(LONG).await;
        assert_eq!(player.visible_name(), player.device_name());

        socket
            .send(json!({"type": "auth_state", "logged_in": true, "device_name": "Old name"}))
            .await;
        socket.command().await;

        assert_eq!(player.visible_name(), "Old name");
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
    async fn a_dropped_socket_goes_back_to_starting() {
        let (player, mut socket, session) = connected(LONG).await;
        socket
            .send(json!({"type": "auth_state", "logged_in": true}))
            .await;
        socket
            .send(json!({"type": "playback_changed", "status": "playing"}))
            .await;
        player
            .state()
            .wait_for(|state| state.status == PlaybackStatus::Playing)
            .await
            .expect("playing");

        drop(socket);
        session.await.expect("session ends");

        assert_eq!(*player.status().borrow(), SoloistStatus::Starting);
        assert_eq!(*player.state().borrow(), PlayerState::default());
    }

    #[tokio::test]
    async fn connecting_to_a_silent_server_times_out() {
        // This server accepts the connection but never answers.
        let server = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
        let address = server.local_addr().expect("address");

        let result = connect(address, Duration::from_millis(50)).await;

        assert!(result.is_err());
    }

    #[test]
    fn install_progress_covers_the_status_until_it_is_cleared() {
        let shared = Shared::new("Test".into());
        let ready = SoloistStatus::Ready {
            device_name: "Test".into(),
        };

        shared.set_install_progress(Some((1, None)));
        shared.set_status(ready.clone());
        assert!(matches!(
            *shared.status.borrow(),
            SoloistStatus::Installing { .. }
        ));
        shared.set_install_progress(None);

        assert_eq!(*shared.status.borrow(), ready);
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
