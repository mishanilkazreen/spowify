//! Puts the player, the Web API client and the settings together.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};
use tokio::sync::{Mutex, Notify, watch};

use crate::dev_env::DevEnv;
use crate::error::{AppError, ErrorKind, Result};
use crate::model::SoloistStatus;
use crate::player::{self, Player, Soloist};
use crate::settings::{self, Settings};
use crate::spotify::{PlayRequest, SpotifyClient};

const PLAYER_CACHE_MB: u32 = 1024;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SetupStatus {
    has_client_id: bool,
    signed_in: bool,
    soloist: SoloistStatus,
}

pub struct App {
    pub spotify: SpotifyClient,
    pub player: Soloist,
    settings: Mutex<Settings>,
    settings_path: PathBuf,
    setup_changed: Notify,
    /// False when the developer chose their own Soloist, whose folder isn't ours to replace.
    manages_soloist: bool,
}

/// Starts everything and begins sending events to the interface.
pub fn start(handle: &AppHandle) -> std::result::Result<Arc<App>, Box<dyn std::error::Error>> {
    let env = DevEnv::load();
    let settings_path = handle.path().app_config_dir()?.join("settings.json");
    let mut settings = Settings::load(&settings_path);
    if settings.device_name.is_none() {
        settings.device_name = Some(settings::new_device_name());
        settings.save(&settings_path)?;
    }

    let spotify = SpotifyClient::new()?;
    if let Some(client_id) = env.client_id.as_ref().or(settings.client_id.as_ref())
        && let Err(error) = spotify.set_client_id(client_id)
    {
        tracing::warn!(%error, "ignoring the saved Client ID");
    }

    let manages_soloist = env.soloist_path.is_none();
    let folder = handle.path().app_local_data_dir()?.join("soloist");
    let program = format!("soloist{}", std::env::consts::EXE_SUFFIX);
    let config = player::Config {
        executable: env
            .soloist_path
            .unwrap_or_else(|| folder.join("app").join(program)),
        data_dir: folder.join("data"),
        cache_dir: folder.join("cache"),
        device_name: settings.device_name.clone().unwrap_or_default(),
        cache_size_mb: Some(PLAYER_CACHE_MB),
    };
    let executable = config.executable.clone();
    let player = tauri::async_runtime::block_on(Soloist::start(config));

    let app = Arc::new(App {
        spotify,
        player,
        settings: Mutex::new(settings),
        settings_path,
        setup_changed: Notify::new(),
        manages_soloist,
    });

    forward(handle, "player://state", app.player.state());
    forward(handle, "player://queue", app.player.queue_updates());
    tauri::async_runtime::spawn(send_setup_status(handle.clone(), Arc::clone(&app)));
    if let Some(key) = env.soloist_key {
        tauri::async_runtime::spawn(save_dev_key(app.player.clone(), key));
    }
    if manages_soloist {
        tauri::async_runtime::spawn(update_soloist(app.player.clone(), executable));
    }
    Ok(app)
}

fn forward<T>(handle: &AppHandle, event: &'static str, mut updates: watch::Receiver<T>)
where
    T: Clone + Serialize + Send + Sync + 'static,
{
    let handle = handle.clone();
    tauri::async_runtime::spawn(async move {
        loop {
            let value = updates.borrow_and_update().clone();
            emit(&handle, event, value);
            if updates.changed().await.is_err() {
                return;
            }
        }
    });
}

async fn send_setup_status(handle: AppHandle, app: Arc<App>) {
    let mut soloist = app.player.status();
    loop {
        soloist.mark_unchanged();
        match app.setup_status().await {
            Ok(status) => emit(&handle, "setup://status", status),
            Err(error) => tracing::warn!(%error, "could not read the setup status"),
        }
        tokio::select! {
            changed = soloist.changed() => if changed.is_err() { return },
            () = app.setup_changed.notified() => {}
        }
    }
}

fn emit(handle: &AppHandle, event: &str, payload: impl Serialize + Clone) {
    if let Err(error) = handle.emit(event, payload) {
        tracing::warn!(%error, event, "could not reach the interface");
    }
}

/// Saves the key from `.env` the first time Soloist asks for one.
async fn save_dev_key(player: Soloist, key: String) {
    let mut status = player.status();
    let needs_key = status
        .wait_for(|status| *status == SoloistStatus::NeedsKey)
        .await
        .is_ok();
    if needs_key && let Err(error) = player.save_key(key).await {
        tracing::warn!(%error, "could not save the Soloist key from .env");
    }
}

/// Soloist builds stop working after 90 days, so replace one that is about to.
async fn update_soloist(player: Soloist, executable: PathBuf) {
    let Some(build) = player::read_build(&executable).await else {
        return;
    };
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs());
    if build.expires_soon(now)
        && let Err(error) = player.install().await
    {
        tracing::warn!(%error, "could not update Soloist");
    }
}

impl App {
    pub async fn setup_status(&self) -> Result<SetupStatus> {
        let signed_in = self.spotify.is_signed_in().await?;
        Ok(SetupStatus {
            has_client_id: self.spotify.has_client_id(),
            signed_in,
            soloist: self.player.status().borrow().clone(),
        })
    }

    pub fn setup_changed(&self) {
        self.setup_changed.notify_one();
    }

    /// Tokens belong to one Client ID, so changing it signs the user out.
    pub async fn save_client_id(&self, client_id: &str) -> Result<()> {
        let client_id = client_id.trim();
        let mut settings = self.settings.lock().await;
        self.spotify.set_client_id(client_id)?;
        if settings.client_id.as_deref() != Some(client_id) {
            self.spotify.sign_out().await?;
            settings.client_id = Some(client_id.to_owned());
            settings.save(&self.settings_path)?;
        }
        self.setup_changed();
        Ok(())
    }

    pub async fn install_soloist(&self) -> Result<()> {
        if !self.manages_soloist {
            return Err(AppError::new(
                ErrorKind::InvalidInput,
                "SOLOIST_PATH is set in .env, so update that copy yourself.",
            ));
        }
        self.player.install().await
    }

    /// Soloist only loads a single URI. Starting partway through an album or
    /// playlist, or playing a list of tracks, goes through the Web API.
    pub async fn play(&self, request: &PlayRequest) -> Result<()> {
        if let Some(uri) = single_uri(request) {
            return self.player.play_uri(uri).await;
        }
        let device = self
            .spotify
            .find_device_by_name(self.player.device_name())
            .await?;
        let device_id = device.and_then(|device| device.id).ok_or_else(|| {
            AppError::new(
                ErrorKind::PlayerUnavailable,
                "Spotify can't see this player yet. Check that it was paired with the account \
                 you signed in with.",
            )
        })?;
        self.spotify.play_on(&device_id, request).await
    }

    pub async fn resume(&self) -> Result<()> {
        let active = self.player.state().borrow().active;
        if !active {
            self.player.activate().await?;
        }
        self.player.resume().await
    }
}

fn single_uri(request: &PlayRequest) -> Option<&str> {
    match request {
        PlayRequest::Context {
            uri,
            offset_uri: None,
        } if !uri.starts_with("spotify:artist:") => Some(uri),
        PlayRequest::Tracks { uris, .. } => match uris.as_slice() {
            [uri] => Some(uri),
            _ => None,
        },
        PlayRequest::Context { .. } => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn context(uri: &str, offset: Option<&str>) -> PlayRequest {
        PlayRequest::Context {
            uri: uri.into(),
            offset_uri: offset.map(Into::into),
        }
    }

    #[test]
    fn only_whole_contexts_and_single_tracks_go_to_soloist() {
        assert!(single_uri(&context("spotify:album:a", None)).is_some());
        assert!(single_uri(&context("spotify:album:a", Some("spotify:track:t"))).is_none());
        assert!(single_uri(&context("spotify:artist:a", None)).is_none());

        let tracks = |uris: &[&str]| PlayRequest::Tracks {
            uris: uris.iter().map(|uri| (*uri).to_owned()).collect(),
            start_index: 0,
        };
        assert_eq!(
            single_uri(&tracks(&["spotify:track:t"])),
            Some("spotify:track:t")
        );
        assert!(single_uri(&tracks(&["spotify:track:t", "spotify:track:u"])).is_none());
        assert!(single_uri(&tracks(&[])).is_none());
    }
}
