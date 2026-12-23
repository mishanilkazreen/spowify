//! Puts the player, the Web API client and the settings together.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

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
/// How often to ask the player whether an update is due. It checks once a day at most.
const UPDATE_POLL: Duration = Duration::from_secs(60 * 60);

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
    client_id_from_env: bool,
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
    let client_id_from_env = apply_client_id(
        &spotify,
        env.client_id.as_deref(),
        settings.client_id.as_deref(),
    );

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
    let player = tauri::async_runtime::block_on(Soloist::start(config));

    let app = Arc::new(App {
        spotify,
        player,
        settings: Mutex::new(settings),
        settings_path,
        setup_changed: Notify::new(),
        client_id_from_env,
        manages_soloist,
    });

    forward(handle, "player://state", app.player.state());
    forward(handle, "player://queue", app.player.queue_updates());
    tauri::async_runtime::spawn(send_setup_status(handle.clone(), Arc::clone(&app)));
    if let Some(key) = env.soloist_key {
        tauri::async_runtime::spawn(save_dev_key(app.player.clone(), key));
    }
    if manages_soloist {
        tauri::async_runtime::spawn(keep_soloist_updated(app.player.clone()));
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
    let mut sign_in = app.spotify.sign_in_changes();
    loop {
        soloist.mark_unchanged();
        sign_in.mark_unchanged();
        match app.setup_status().await {
            Ok(status) => emit(&handle, "setup://status", status),
            Err(error) => tracing::warn!(%error, "could not read the setup status"),
        }
        tokio::select! {
            changed = soloist.changed() => if changed.is_err() { return },
            changed = sign_in.changed() => if changed.is_err() { return },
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
async fn keep_soloist_updated(player: Soloist) {
    loop {
        if let Err(error) = player.update_if_due().await {
            tracing::warn!(%error, "could not update Soloist");
        }
        tokio::time::sleep(UPDATE_POLL).await;
    }
}

/// Returns whether `.env` supplies the Client ID, which the interface then can't change.
fn apply_client_id(spotify: &SpotifyClient, env: Option<&str>, saved: Option<&str>) -> bool {
    if let Some(client_id) = env {
        match spotify.set_client_id(client_id) {
            Ok(()) => return true,
            Err(error) => tracing::warn!(%error, "ignoring SPOTIFY_CLIENT_ID from .env"),
        }
    }
    if let Some(client_id) = saved
        && let Err(error) = spotify.set_client_id(client_id)
    {
        tracing::warn!(%error, "ignoring the saved Client ID");
    }
    false
}

/// Tokens belong to one Client ID, so changing it signs the user out.
async fn change_client_id(
    spotify: &SpotifyClient,
    settings: &mut Settings,
    settings_path: &Path,
    client_id: &str,
) -> Result<()> {
    let client_id = client_id.trim();
    SpotifyClient::check_client_id(client_id)?;
    if settings.client_id.as_deref() != Some(client_id) {
        spotify.sign_out().await?;
        let mut changed = settings.clone();
        changed.client_id = Some(client_id.to_owned());
        changed.save(settings_path)?;
        *settings = changed;
    }
    spotify.set_client_id(client_id)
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

    pub async fn save_client_id(&self, client_id: &str) -> Result<()> {
        if self.client_id_from_env {
            return Err(AppError::new(
                ErrorKind::InvalidInput,
                "SPOTIFY_CLIENT_ID is set in .env. Change it there, or remove it and restart.",
            ));
        }
        let mut settings = self.settings.lock().await;
        change_client_id(&self.spotify, &mut settings, &self.settings_path, client_id).await?;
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

    fn spotify() -> SpotifyClient {
        let store = Arc::new(crate::spotify::MemoryStore::default());
        SpotifyClient::with_store(store).expect("client")
    }

    #[test]
    fn a_bad_client_id_in_env_falls_back_to_the_saved_one() {
        let (valid, saved) = ("a".repeat(32), "b".repeat(32));

        let client = spotify();
        assert!(apply_client_id(&client, Some(&valid), Some(&saved)));

        let client = spotify();
        assert!(!apply_client_id(&client, Some("nonsense"), Some(&saved)));
        assert!(client.has_client_id());

        let client = spotify();
        assert!(!apply_client_id(&client, Some("nonsense"), None));
        assert!(!client.has_client_id());
    }

    #[tokio::test]
    async fn a_client_id_that_cannot_be_saved_is_not_kept() {
        let folder = std::env::temp_dir().join(format!("undertone-{:x}", rand::random::<u64>()));
        std::fs::create_dir_all(&folder).expect("folder");
        std::fs::write(folder.join("file"), "").expect("file");
        // A file where the settings folder should be makes saving fail.
        let unwritable = folder.join("file").join("settings.json");
        let client = spotify();
        let mut settings = Settings::default();
        let id = "a".repeat(32);

        let failed = change_client_id(&client, &mut settings, &unwritable, &id).await;

        assert!(failed.is_err());
        assert_eq!(settings.client_id, None);
        assert!(!client.has_client_id());

        let path = folder.join("settings.json");
        change_client_id(&client, &mut settings, &path, &id)
            .await
            .expect("saves");
        assert_eq!(Settings::load(&path).client_id, Some(id));
        assert!(client.has_client_id());
        std::fs::remove_dir_all(folder).expect("cleanup");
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
