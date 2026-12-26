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
use crate::player::{self, AudioOutput, Launch, Player, Soloist};
use crate::settings::{self, ExtrasChoice, PlaylistLayout, Preferences, Settings, Themes};
use crate::spotify::{ConnectDevice, PlayRequest, Playback, SpotifyClient};

/// How often to check whether Soloist needs an update.
const UPDATE_POLL: Duration = Duration::from_secs(60 * 60);
const ACTIVATE_TIMEOUT: Duration = Duration::from_secs(5);
const DEVICE_POLL: Duration = Duration::from_millis(500);
const DEVICE_POLLS: u32 = 6;

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SetupStatus {
    pub has_client_id: bool,
    pub signed_in: bool,
    pub soloist: SoloistStatus,
}

/// What the settings show about the player besides the preferences.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PlayerOptions {
    pub device_name: String,
    pub audio_device: Option<String>,
}

/// Returns the saved preferences, for choices that are made before the app starts.
pub fn saved_preferences(paths: &Paths) -> Preferences {
    Settings::load(&paths.settings_file()).preferences
}

pub struct App {
    pub spotify: SpotifyClient,
    pub player: Soloist,
    /// Only use this while the user has lyrics turned on.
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

/// Returns how to start Soloist. An output that isn't plugged in gives the default one.
fn launch_for(settings: &Settings, outputs: &[AudioOutput]) -> Launch {
    let is_present = |id: &String| outputs.iter().any(|output| output.id == *id);
    Launch {
        device_name: settings.device_name.clone().unwrap_or_default(),
        audio_device: settings.audio_device.clone().filter(is_present),
        normalization: settings.preferences.normalization,
        cache_size_mb: settings.preferences.cache_limit_mb,
    }
}

async fn launch(settings: &Settings) -> Launch {
    let outputs = match settings.audio_device {
        Some(_) => list_outputs().await,
        None => Vec::new(),
    };
    launch_for(settings, &outputs)
}

async fn list_outputs() -> Vec<AudioOutput> {
    // This only fails if listing panicked.
    let listed = tokio::task::spawn_blocking(player::audio_outputs).await;
    listed.unwrap_or_default()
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

/// Updates Soloist before it expires, 90 days after its build date.
async fn keep_soloist_updated(player: Soloist) {
    loop {
        if let Err(error) = player.update_if_due().await {
            tracing::warn!(%error, "could not update Soloist");
        }
        tokio::time::sleep(UPDATE_POLL).await;
    }
}

/// Sets the Client ID and returns true if it comes from `.env`.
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

/// Finds this app's device. If several devices share the name, it can only be found while active.
fn find_this_device(devices: &[ConnectDevice], name: &str, is_active: bool) -> Option<usize> {
    let same_name = |device: &&ConnectDevice| device.name == name;
    let is_unique = devices.iter().filter(same_name).count() == 1;
    if !is_unique && !is_active {
        return None;
    }
    devices
        .iter()
        .position(|device| device.name == name && (is_unique || device.active))
}

/// Returns this device's ID. If the name isn't enough, runs `activate` and finds the device that
/// becomes active.
async fn this_device_id(
    spotify: &SpotifyClient,
    name: &str,
    is_active: bool,
    activate: impl Future<Output = Result<()>>,
) -> Result<String> {
    let mut devices = spotify.connect_devices().await?;
    if let Some(index) = find_this_device(&devices, name, is_active)
        && let Some(id) = devices.swap_remove(index).id
    {
        return Ok(id);
    }
    if !is_active {
        let was_active = |id: &str| {
            let mut before = devices.iter().filter(|device| device.active);
            before.any(|device| device.id.as_deref() == Some(id))
        };
        activate.await?;
        for _ in 0..DEVICE_POLLS {
            let mut active = spotify.connect_devices().await?.into_iter();
            let id = active.find(|device| device.active).and_then(|d| d.id);
            if let Some(id) = id
                && !was_active(&id)
            {
                return Ok(id);
            }
            tokio::time::sleep(DEVICE_POLL).await;
        }
    }
    Err(AppError::new(
        ErrorKind::PlayerUnavailable,
        "Spotify can't see this player yet. Check that it was paired with the account you signed \
         in with.",
    ))
}

/// Makes this the active device and waits until Soloist confirms it.
async fn activate(player: &impl Player) -> Result<()> {
    let mut state = player.state();
    player.activate().await?;
    let active = tokio::time::timeout(ACTIVATE_TIMEOUT, state.wait_for(|state| state.active));
    match active.await {
        Ok(Ok(_)) => Ok(()),
        _ => Err(AppError::new(
            ErrorKind::PlayerUnavailable,
            "This player didn't start. Try again.",
        )),
    }
}

impl App {
    /// Starts the app. Shut the player down before exiting.
    pub async fn start(paths: &Paths) -> Result<Arc<Self>> {
        let env = DevEnv::load();
        let settings_path = paths.settings_file();
        let mut settings = Settings::load(&settings_path);
        let computer = gethostname::gethostname();
        let device_name = settings::device_name(
            settings.device_name.as_deref(),
            settings.device_name_chosen,
            &computer.to_string_lossy(),
        );
        if settings.device_name.as_ref() != Some(&device_name) {
            settings.device_name = Some(device_name);
            // `save` logs the error.
            let _ = settings.save(&settings_path);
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
            launch: launch(&settings).await,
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

    /// Returns the setup status and its updates. Call this only once.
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
        let before = settings.preferences;
        let changed = Settings {
            preferences,
            ..settings.clone()
        };
        changed.save(&self.settings_path)?;
        *settings = changed;
        if before.normalization != preferences.normalization
            || before.cache_limit_mb != preferences.cache_limit_mb
        {
            self.player.relaunch(launch(&settings).await).await?;
        }
        Ok(())
    }

    pub async fn player_options(&self) -> PlayerOptions {
        let settings = self.settings.lock().await;
        PlayerOptions {
            device_name: settings.device_name.clone().unwrap_or_default(),
            audio_device: settings.audio_device.clone(),
        }
    }

    /// Renames this device and restarts the player.
    pub async fn rename_device(&self, name: &str) -> Result<()> {
        let name = settings::clean_device_name(name)?;
        let mut settings = self.settings.lock().await;
        let changed = Settings {
            device_name: Some(name),
            device_name_chosen: true,
            ..settings.clone()
        };
        changed.save(&self.settings_path)?;
        *settings = changed;
        self.player.relaunch(launch(&settings).await).await
    }

    /// Chooses the sound output, or the default one for `None`, and restarts the player.
    pub async fn set_audio_device(&self, audio_device: Option<String>) -> Result<()> {
        let mut settings = self.settings.lock().await;
        let changed = Settings {
            audio_device,
            ..settings.clone()
        };
        changed.save(&self.settings_path)?;
        *settings = changed;
        self.player.relaunch(launch(&settings).await).await
    }

    /// Returns the Client ID that was saved in the app.
    pub async fn saved_client_id(&self) -> Option<String> {
        self.settings.lock().await.client_id.clone()
    }

    pub async fn themes(&self) -> Themes {
        self.settings.lock().await.themes.clone()
    }

    pub async fn save_themes(&self, themes: Themes) -> Result<()> {
        let mut settings = self.settings.lock().await;
        let changed = Settings {
            themes,
            ..settings.clone()
        };
        changed.save(&self.settings_path)?;
        *settings = changed;
        Ok(())
    }

    /// Returns the pinned playlists and the user's own playlist order.
    pub async fn playlist_layout(&self) -> PlaylistLayout {
        self.settings.lock().await.playlist_layout.clone()
    }

    /// Saves the playlist lists without invalid or repeated IDs.
    pub async fn save_playlist_layout(&self, layout: PlaylistLayout) -> Result<()> {
        let mut settings = self.settings.lock().await;
        let changed = Settings {
            playlist_layout: layout.cleaned(),
            ..settings.clone()
        };
        changed.save(&self.settings_path)?;
        *settings = changed;
        Ok(())
    }

    pub async fn extras_choice(&self) -> ExtrasChoice {
        self.settings.lock().await.extras
    }

    pub async fn save_extras_choice(&self, extras: ExtrasChoice) -> Result<()> {
        let mut settings = self.settings.lock().await;
        let changed = Settings {
            extras,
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

    /// Plays through Soloist if it's a single URI, and through the Web API otherwise.
    pub async fn play(&self, request: &PlayRequest) -> Result<()> {
        if let Some(uri) = single_uri(request) {
            return self.player.play_uri(uri).await;
        }
        self.check_ready()?;
        let device_id = this_device_id(
            &self.spotify,
            &self.player.visible_name(),
            self.is_active(),
            activate(&self.player),
        )
        .await?;
        self.spotify.play_on(&device_id, request).await
    }

    /// Loads the Spotify Connect devices. Adds this app if Spotify doesn't list it, or if several
    /// devices share its name.
    pub async fn devices(&self) -> Result<Vec<ConnectDevice>> {
        let mut devices = self.spotify.connect_devices().await?;
        let name = self.player.visible_name();
        if let Some(index) = find_this_device(&devices, &name, self.is_active()) {
            devices[index].is_this_app = true;
        } else {
            let state = self.player.state();
            let state = state.borrow();
            devices.push(ConnectDevice {
                id: None,
                name,
                kind: "Computer".into(),
                active: state.active,
                restricted: false,
                private_session: false,
                volume: Some(state.volume),
                supports_volume: true,
                is_this_app: true,
            });
        }
        Ok(devices)
    }

    /// Loads what plays on any device, including this one.
    pub async fn playback(&self) -> Result<Option<Playback>> {
        let mut playback = self.spotify.playback().await?;
        if let Some(playback) = &mut playback {
            let is_this_app =
                self.is_active() && playback.device.name == self.player.visible_name();
            playback.device.is_this_app = is_this_app;
            playback.state.active = is_this_app;
        }
        Ok(playback)
    }

    /// Moves playback to a device from [`Self::devices`].
    pub async fn transfer_to(&self, device: &ConnectDevice) -> Result<()> {
        if device.is_this_app {
            return self.player.activate().await;
        }
        match &device.id {
            Some(id) if !device.restricted => self.spotify.transfer(id).await,
            _ => Err(AppError::new(
                ErrorKind::Forbidden,
                "Spotify doesn't let other apps control this device.",
            )),
        }
    }

    fn check_ready(&self) -> Result<()> {
        match *self.player.status().borrow() {
            // Soloist keeps playing while an update downloads.
            SoloistStatus::Ready { .. } | SoloistStatus::Installing { .. } => Ok(()),
            _ => Err(AppError::new(
                ErrorKind::PlayerUnavailable,
                "The player isn't ready yet.",
            )),
        }
    }

    fn is_active(&self) -> bool {
        self.player.state().borrow().active
    }

    pub async fn resume(&self) -> Result<()> {
        if !self.is_active() {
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
    use std::sync::atomic::{AtomicBool, Ordering};

    use serde_json::json;

    use crate::spotify::testing::{Reply, Server, signed_in};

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

    /// Starts a server with two devices called "Same". Setting the flag makes the second one
    /// active.
    async fn twins() -> (Server, Arc<AtomicBool>) {
        let activated = Arc::new(AtomicBool::new(false));
        let moved = Arc::clone(&activated);
        let server = Server::api(move |_| {
            let moved = moved.load(Ordering::Relaxed);
            let twin = |id, active| json!({"id": id, "name": "Same", "is_active": active});
            let devices = json!({"devices": [twin("other", !moved), twin("this", moved)]});
            Reply::json(&devices.to_string())
        })
        .await;
        (server, activated)
    }

    #[test]
    fn an_unplugged_output_gives_the_default_one() {
        let settings = Settings {
            device_name: Some("Kitchen".into()),
            audio_device: Some("dac".into()),
            ..Settings::default()
        };
        let dac = AudioOutput {
            id: "dac".into(),
            name: "DAC".into(),
        };

        assert_eq!(
            launch_for(&settings, &[dac]).audio_device.as_deref(),
            Some("dac")
        );
        let unplugged = launch_for(&settings, &[]);
        assert_eq!(unplugged.audio_device, None);
        assert_eq!(unplugged.device_name, "Kitchen");
        assert_eq!(unplugged.cache_size_mb, Some(1024));
    }

    #[tokio::test]
    async fn playback_goes_to_this_device_when_another_has_its_name() {
        let (server, activated) = twins().await;
        let client = signed_in(&server);

        let id = this_device_id(&client, "Same", false, async {
            activated.store(true, Ordering::Relaxed);
            Ok(())
        });

        assert_eq!(id.await.unwrap(), "this");
        let id = this_device_id(&client, "Same", true, async { unreachable!() });
        assert_eq!(id.await.unwrap(), "this");
    }

    #[tokio::test]
    async fn playback_never_goes_to_another_device_by_mistake() {
        let (server, _) = twins().await;

        let id = this_device_id(&signed_in(&server), "Same", false, async { Ok(()) }).await;

        assert_eq!(id.unwrap_err().kind, ErrorKind::PlayerUnavailable);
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
