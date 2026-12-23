//! Combines the player, the Web API client and the settings.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde::Serialize;
use tokio::sync::{Mutex, Notify, watch};

use crate::dev_env::DevEnv;
use crate::error::{AppError, ErrorKind, Result};
use crate::lyrics::Lrclib;
use crate::model::SoloistStatus;
use crate::paths::Paths;
use crate::player::{self, Player, Soloist};
use crate::settings::{self, Preferences, Settings};
use crate::spotify::{PlayRequest, SpotifyClient};

const PLAYER_CACHE_MB: u32 = 1024;
/// How often to check whether Soloist needs an update. Spotify is asked at most once a day.
const UPDATE_POLL: Duration = Duration::from_secs(60 * 60);

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SetupStatus {
    pub has_client_id: bool,
    pub signed_in: bool,
    pub soloist: SoloistStatus,
}

pub struct App {
    pub spotify: SpotifyClient,
    pub player: Soloist,
    /// Only ask it for lyrics while the user has them turned on.
    pub lyrics: Lrclib,
    settings: Mutex<Settings>,
    settings_path: PathBuf,
    setup_changed: Notify,
    client_id_from_env: bool,
    /// False if the developer uses their own Soloist, which the app must not replace.
    manages_soloist: bool,
}

async fn send_setup_status(updates: watch::Sender<Option<SetupStatus>>, app: Arc<App>) {
    let mut soloist = app.player.status();
    let mut sign_in = app.spotify.sign_in_changes();
    loop {
        soloist.mark_unchanged();
        sign_in.mark_unchanged();
        match app.setup_status().await {
            Ok(status) => {
                updates.send_replace(Some(status));
            }
            Err(error) => tracing::warn!(%error, "could not read the setup status"),
        }
        tokio::select! {
            changed = soloist.changed() => if changed.is_err() { return },
            changed = sign_in.changed() => if changed.is_err() { return },
            () = app.setup_changed.notified() => {}
            () = updates.closed() => return,
        }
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

/// Updates Soloist before it expires. Each build stops working after 90 days.
async fn keep_soloist_updated(player: Soloist) {
    loop {
        if let Err(error) = player.update_if_due().await {
            tracing::warn!(%error, "could not update Soloist");
        }
        tokio::time::sleep(UPDATE_POLL).await;
    }
}

/// Sets the Client ID. Returns true if it comes from `.env`, because the interface can't change it
/// then.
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

/// Changes the Client ID and signs the user out, because tokens only work with one Client ID.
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
    /// Starts the app. Call it inside a tokio runtime, and shut the player down before exiting.
    ///
    /// # Errors
    ///
    /// Fails if the settings can't be saved or the HTTP client can't be set up.
    pub async fn start(paths: &Paths) -> Result<Arc<Self>> {
        let env = DevEnv::load();
        let settings_path = paths.settings_file();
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
        let folder = paths.soloist_folder();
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
        let player = Soloist::start(config).await;

        let app = Arc::new(Self {
            spotify,
            player,
            lyrics: Lrclib::new()?,
            settings: Mutex::new(settings),
            settings_path,
            setup_changed: Notify::new(),
            client_id_from_env,
            manages_soloist,
        });

        if let Some(key) = env.soloist_key {
            tokio::spawn(save_dev_key(app.player.clone(), key));
        }
        if manages_soloist {
            tokio::spawn(keep_soloist_updated(app.player.clone()));
        }
        Ok(app)
    }

    /// Returns the setup status and its updates. It is `None` until first read. Call it only once,
    /// inside a tokio runtime.
    pub fn setup_updates(self: &Arc<Self>) -> watch::Receiver<Option<SetupStatus>> {
        let (updates, receiver) = watch::channel(None);
        tokio::spawn(send_setup_status(updates, Arc::clone(self)));
        receiver
    }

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

    pub async fn preferences(&self) -> Preferences {
        self.settings.lock().await.preferences
    }

    pub async fn save_preferences(&self, preferences: Preferences) -> Result<()> {
        let mut settings = self.settings.lock().await;
        let changed = Settings {
            preferences,
            ..settings.clone()
        };
        changed.save(&self.settings_path)?;
        *settings = changed;
        Ok(())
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

    /// Plays an album, playlist or list of tracks. Soloist can only load a single URI, so anything
    /// else goes through the Web API.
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
        let folder = std::env::temp_dir().join(format!("spowify-{:x}", rand::random::<u64>()));
        std::fs::create_dir_all(&folder).expect("folder");
        std::fs::write(folder.join("file"), "").expect("file");
        // Saving fails because a file is where the folder should be.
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
