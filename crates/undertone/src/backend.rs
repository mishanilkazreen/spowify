//! What the interface needs from the rest of the app, so that a fake can stand in.

use std::future::Future;
use std::sync::Arc;

use tokio::sync::watch;
use undertone_core::error::{AppError, ErrorKind, Result};
use undertone_core::model::{PlayerState, Queue, RepeatMode};
use undertone_core::player::Player;
use undertone_core::spotify::{Card, Device, Page, PlayRequest, TrackRow};
use undertone_core::{App, SetupStatus};

/// Something the user asked for. Not `Debug`, as it can hold the Soloist key.
pub enum Command {
    SaveClientId(String),
    SignIn,
    SignOut,
    InstallSoloist,
    SaveSoloistKey(String),
    RestartSoloist,
    Play(PlayRequest),
    Resume,
    Pause,
    Next,
    Previous,
    Seek(u64),
    Volume(u8),
    Shuffle(bool),
    Repeat(RepeatMode),
    SetSaved { uri: String, saved: bool },
    Transfer(String),
}

pub trait Backend: Send + Sync + 'static {
    fn player_state(&self) -> watch::Receiver<PlayerState>;
    fn queue_updates(&self) -> watch::Receiver<Queue>;
    /// Call once, inside a tokio runtime.
    fn setup_updates(&self) -> watch::Receiver<Option<SetupStatus>>;
    fn setup_status(&self) -> impl Future<Output = Result<SetupStatus>> + Send;
    fn playlists(&self, offset: u32) -> impl Future<Output = Result<Page<Card>>> + Send;
    fn saved_tracks(&self, offset: u32) -> impl Future<Output = Result<Page<TrackRow>>> + Send;
    fn is_saved(&self, uri: &str) -> impl Future<Output = Result<bool>> + Send;
    fn devices(&self) -> impl Future<Output = Result<Vec<Device>>> + Send;
    fn run(&self, command: Command) -> impl Future<Output = Result<()>> + Send;
}

/// The real app.
pub struct Live(pub Arc<App>);

impl Backend for Live {
    fn player_state(&self) -> watch::Receiver<PlayerState> {
        self.0.player.state()
    }

    fn queue_updates(&self) -> watch::Receiver<Queue> {
        self.0.player.queue_updates()
    }

    fn setup_updates(&self) -> watch::Receiver<Option<SetupStatus>> {
        self.0.setup_updates()
    }

    async fn setup_status(&self) -> Result<SetupStatus> {
        self.0.setup_status().await
    }

    async fn playlists(&self, offset: u32) -> Result<Page<Card>> {
        self.0.spotify.playlists(offset).await
    }

    async fn saved_tracks(&self, offset: u32) -> Result<Page<TrackRow>> {
        self.0.spotify.saved_tracks(offset).await
    }

    async fn is_saved(&self, uri: &str) -> Result<bool> {
        let saved = self.0.spotify.check_saved(&[uri.to_owned()]).await?;
        Ok(saved.first().copied().unwrap_or(false))
    }

    async fn devices(&self) -> Result<Vec<Device>> {
        let this_app = Some(self.0.player.device_name());
        self.0.spotify.devices(this_app).await
    }

    async fn run(&self, command: Command) -> Result<()> {
        let app = &self.0;
        match command {
            Command::SaveClientId(id) => app.save_client_id(&id).await,
            Command::SignIn => {
                app.spotify
                    .sign_in(|url| {
                        open::that_detached(url).map_err(|_| {
                            AppError::new(ErrorKind::Internal, "Couldn't open your browser.")
                        })
                    })
                    .await
            }
            Command::SignOut => app.spotify.sign_out().await,
            Command::InstallSoloist => app.install_soloist().await,
            Command::SaveSoloistKey(key) => app.player.save_key(key).await,
            Command::RestartSoloist => app.player.restart().await,
            Command::Play(request) => app.play(&request).await,
            Command::Resume => app.resume().await,
            Command::Pause => app.player.pause().await,
            Command::Next => app.player.skip_next().await,
            Command::Previous => app.player.skip_previous().await,
            Command::Seek(position_ms) => app.player.seek(position_ms).await,
            Command::Volume(volume) => app.player.set_volume(volume).await,
            Command::Shuffle(enabled) => app.player.set_shuffle(enabled).await,
            Command::Repeat(mode) => app.player.set_repeat(mode).await,
            Command::SetSaved { uri, saved } => app.spotify.set_saved(&[uri], saved).await,
            Command::Transfer(device_id) => app.spotify.transfer(&device_id).await,
        }
    }
}
