//! Defines what the interface needs from the rest of the app.

use std::collections::HashMap;
use std::future::Future;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use spowify_core::error::{AppError, ErrorKind, Result};
use spowify_core::lyrics::{Lyrics, LyricsSource, Song};
use spowify_core::model::{PlayerState, Queue, RepeatMode, Track};
use spowify_core::player::{AudioOutput, Player, audio_outputs};
use spowify_core::releases::GitHub;
use spowify_core::spotify::{
    AccountProblem, AlbumDetail, ArtistDetail, Card, ConnectDevice, HeardTrack, Page, PlayRequest,
    Playback, PlaylistCover, PlaylistDetail, PlaylistEdit, PlaylistMove, PlaylistSettings, Profile,
    Release, ReleaseGroup, RemoteCommand, SearchKind, SearchResults, TimeRange, TrackRow,
};
use spowify_core::{App, ExtrasChoice, PlaylistLayout, Preferences, SetupStatus, Themes};
use spowify_extras::{Artist, Extras, Failure, Source, SpotifyLyrics, Status};
use tokio::sync::watch;

use crate::updates::{UpdateState, Updates, run_installer};
use crate::{autostart, links};

/// How long to wait for the extra features before going on without them.
const EXTRAS_PATIENCE: Duration = Duration::from_secs(5);

/// Play counts by song URI.
pub type Plays = HashMap<String, u64>;

/// The lyrics found for a song.
pub struct FoundLyrics {
    pub lyrics: Lyrics,
    /// Names the source, to be shown under the lyrics.
    pub credit: String,
}

impl FoundLyrics {
    pub fn from_lrclib(lyrics: Lyrics) -> Self {
        Self {
            lyrics,
            credit: "Lyrics from LRCLIB".to_owned(),
        }
    }

    /// Returns `None` if Spotify has no lyrics for the song.
    fn from_spotify(found: &SpotifyLyrics) -> Option<Self> {
        if matches!(found.lyrics, Lyrics::Missing) {
            return None;
        }
        let credit = match &found.provider {
            Some(provider) => format!("Lyrics from Spotify, provided by {provider}"),
            None => "Lyrics from Spotify".to_owned(),
        };
        Some(Self {
            lyrics: found.lyrics.clone(),
            credit,
        })
    }
}

/// An action the user asked for. Not `Debug`, because it can hold the Soloist key.
pub enum Command {
    SaveClientId(String),
    SignIn,
    /// Signs in with Spotify's consent page shown, so that the user can switch accounts.
    SignInAsking,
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
    SetSaved {
        uri: String,
        saved: bool,
    },
    AddToPlaylist {
        playlist: String,
        uris: Vec<String>,
    },
    RemoveFromPlaylist {
        playlist: String,
        uri: String,
    },
    UpdatePlaylist {
        playlist: String,
        name: String,
        description: String,
    },
    RemovePlaylist(String),
    /// Moves playback to a device.
    Transfer(ConnectDevice),
    /// Controls what plays on another device.
    Remote {
        device: String,
        command: RemoteCommand,
    },
    RemoteVolume {
        device: String,
        volume: u8,
    },
    /// Starts playback on another device.
    PlayOn {
        device: String,
        request: PlayRequest,
    },
    OpenInSpotify(String),
    OpenHelp(HelpPage),
    SavePreferences(Preferences),
    SavePlaylistLayout(PlaylistLayout),
    RenameDevice(String),
    /// Chooses the sound output. `None` is the system's default.
    SetAudioDevice(Option<String>),
    SaveThemes(Themes),
    SetAutostart(bool),
    CheckForUpdate,
    InstallUpdate,
}

/// A page of Spotify's website.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HelpPage {
    Dashboard,
    SoloistKey,
    Premium,
    MissingDevice,
    SupportedDevices,
    Author,
    Contributors,
}

/// What the settings page asks the computer and the saved settings.
#[derive(Debug, Default)]
pub struct SystemOptions {
    pub device_name: String,
    pub outputs: Vec<AudioOutput>,
    pub audio_device: Option<String>,
    /// Whether the app opens at sign-in, or `None` where that can't be set.
    pub autostart: Option<bool>,
}

/// A change to the order of a playlist's songs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SongEdit {
    Move(PlaylistMove),
    /// Removes one copy of a song. `copies` says how many there are, if known.
    Remove {
        uri: String,
        position: u32,
        copies: Option<u32>,
    },
}

pub trait Backend: Send + Sync + 'static {
    fn player_state(&self) -> watch::Receiver<PlayerState>;
    fn queue_updates(&self) -> watch::Receiver<Queue>;
    /// Returns setup status updates. Call it only once, inside a tokio runtime.
    fn setup_updates(&self) -> watch::Receiver<Option<SetupStatus>>;
    fn setup_status(&self) -> impl Future<Output = Result<SetupStatus>> + Send;
    /// Returns why the signed-in account can't be used, if something shows that it can't.
    fn account_problem(&self) -> impl Future<Output = Option<AccountProblem>> + Send;
    fn preferences(&self) -> impl Future<Output = Preferences> + Send;
    fn playlist_layout(&self) -> impl Future<Output = PlaylistLayout> + Send;
    fn themes(&self) -> impl Future<Output = Themes> + Send;
    /// Returns the Client ID that was saved in the app.
    fn client_id(&self) -> impl Future<Output = Option<String>> + Send;
    fn update_state(&self) -> watch::Receiver<UpdateState>;
    fn system_options(&self) -> impl Future<Output = SystemOptions> + Send;
    fn profile(&self) -> impl Future<Output = Result<Profile>> + Send;
    fn history(&self) -> impl Future<Output = Result<Vec<HeardTrack>>> + Send;
    fn playlists(&self, offset: u32) -> impl Future<Output = Result<Page<Card>>> + Send;
    fn saved_albums(&self, offset: u32) -> impl Future<Output = Result<Page<Card>>> + Send;
    fn followed_artists(&self) -> impl Future<Output = Result<Vec<Card>>> + Send;
    fn saved_tracks(&self, offset: u32) -> impl Future<Output = Result<Page<TrackRow>>> + Send;
    /// Loads a page of saved songs while nothing else is loading.
    fn saved_tracks_in_background(
        &self,
        offset: u32,
    ) -> impl Future<Output = Result<Page<TrackRow>>> + Send;
    /// Loads a playlist and its first page of songs.
    fn playlist(&self, id: &str) -> impl Future<Output = Result<PlaylistDetail>> + Send;
    fn playlist_tracks(
        &self,
        id: &str,
        offset: u32,
    ) -> impl Future<Output = Result<Page<TrackRow>>> + Send;
    fn playlist_contains(&self, id: &str, uri: &str) -> impl Future<Output = Result<bool>> + Send;
    /// Returns how many other copies of a removed song had to be added again.
    fn edit_songs(
        &self,
        playlist: &str,
        edit: &SongEdit,
    ) -> impl Future<Output = Result<u32>> + Send;
    /// Changes a playlist's details and returns what Spotify saved, if that can be read.
    fn edit_playlist(
        &self,
        id: &str,
        edit: &PlaylistEdit,
    ) -> impl Future<Output = Result<Option<PlaylistSettings>>> + Send;
    /// Checks whether the sign-in allows changing playlist pictures.
    fn can_upload_covers(&self) -> impl Future<Output = Result<bool>> + Send;
    fn upload_cover(
        &self,
        playlist: &str,
        cover: &PlaylistCover,
    ) -> impl Future<Output = Result<()>> + Send;
    fn create_playlist(
        &self,
        name: &str,
        description: &str,
    ) -> impl Future<Output = Result<Card>> + Send;
    /// Finds up to ten songs, artists, albums and playlists each.
    fn search(&self, text: &str) -> impl Future<Output = Result<SearchResults>> + Send;
    /// Loads more results of one kind and returns them with the offset of the next ones.
    fn search_more(
        &self,
        text: &str,
        kind: SearchKind,
        offset: u32,
    ) -> impl Future<Output = Result<(SearchResults, Option<u32>)>> + Send;
    /// Loads an album and its first page of songs.
    fn album(&self, id: &str) -> impl Future<Output = Result<AlbumDetail>> + Send;
    fn album_tracks(
        &self,
        id: &str,
        offset: u32,
    ) -> impl Future<Output = Result<Page<Track>>> + Send;
    /// Loads an artist and their first page of albums.
    fn artist(&self, id: &str) -> impl Future<Output = Result<ArtistDetail>> + Send;
    /// Loads an artist's name and picture.
    fn artist_card(&self, id: &str) -> impl Future<Output = Result<Card>> + Send;
    fn artist_releases(
        &self,
        id: &str,
        group: ReleaseGroup,
        offset: u32,
    ) -> impl Future<Output = Result<Page<Release>>> + Send;
    /// Finds up to ten songs by an artist.
    fn artist_songs(&self, id: &str, name: &str)
    -> impl Future<Output = Result<Vec<Track>>> + Send;
    /// Loads up to 50 artists the user plays most.
    fn top_artists(&self) -> impl Future<Output = Result<Vec<Card>>> + Send;
    /// Loads up to 50 songs the user plays most.
    fn top_tracks(&self, range: TimeRange) -> impl Future<Output = Result<Vec<Track>>> + Send;
    /// Loads new albums and singles by artists the user likes, newest first.
    fn recent_releases(&self) -> impl Future<Output = Result<Vec<Release>>> + Send;
    fn new_albums(&self) -> impl Future<Output = Result<Vec<Card>>> + Send;
    /// Loads an artist's albums while nothing else is loading.
    fn more_by(&self, artist_id: &str) -> impl Future<Output = Result<Vec<Card>>> + Send;
    /// Finds playlists named after an artist.
    fn artist_playlists(&self, name: &str) -> impl Future<Output = Result<Vec<Card>>> + Send;
    /// Checks whether each item is saved or followed, in the same order.
    fn check_saved(&self, uris: &[String]) -> impl Future<Output = Result<Vec<bool>>> + Send;
    /// Finds a song's lyrics on Spotify if the extra features are on, or else on LRCLIB.
    fn lyrics(&self, uri: &str, song: &Song) -> impl Future<Output = Result<FoundLyrics>> + Send;
    /// Loads the devices, including this one.
    fn devices(&self) -> impl Future<Output = Result<Vec<ConnectDevice>>> + Send;
    /// Loads what plays on any device.
    fn playback(&self) -> impl Future<Output = Result<Option<Playback>>> + Send;
    fn run(&self, command: Command) -> impl Future<Output = Result<()>> + Send;
    /// Loads an artist's listeners, popular songs and related artists. `None` if the extra
    /// features can't.
    fn extras_artist(&self, id: &str) -> impl Future<Output = Option<Arc<Artist>>> + Send;
    /// Loads another user's name and picture. `None` if the extra features can't.
    fn extras_profile(&self, user: &str) -> impl Future<Output = Option<Arc<Profile>>> + Send;

    /// Loads an album's play counts by song URI. `None` if the extra features can't.
    fn extras_album_plays(&self, id: &str) -> impl Future<Output = Option<Arc<Plays>>> + Send;
    /// Returns the saved choice about the extra features, or `None` if they can't run.
    fn extras_choice(&self) -> impl Future<Output = Option<ExtrasChoice>> + Send;
    /// Sets the signed-in account of the extra features. `None` disconnects them.
    fn set_extras_account(&self, account: Option<&str>);
    /// Turns the extra features on and waits until they are connected.
    fn accept_extras(&self) -> impl Future<Output = Result<()>> + Send;
    fn decline_extras(&self) -> impl Future<Output = Result<()>> + Send;
    /// Stops the extra features and forgets the choice, so that setup asks again.
    fn forget_extras(&self) -> impl Future<Output = Result<()>> + Send;
}

/// Connects the interface to the real app.
pub struct Live {
    app: Arc<App>,
    /// `None` if the extra features couldn't start.
    extras: Option<Extras>,
    /// True while the user has asked for the extra features and they haven't connected yet.
    unconnected: AtomicBool,
    updates: Updates<GitHub>,
}

impl Live {
    /// Call this inside a tokio runtime.
    pub fn new(app: Arc<App>, extras: Option<Extras>, github: GitHub) -> Self {
        if let Some(extras) = &extras {
            tokio::spawn(log_failures(extras.status()));
        }
        Self {
            app,
            extras,
            unconnected: AtomicBool::new(false),
            updates: Updates::new(github, std::env::temp_dir().join("spowify-update")),
        }
    }

    /// Stops the extra features. Setup asks again if they were never connected.
    pub async fn shutdown(&self) {
        let Some(extras) = &self.extras else { return };
        // A failed connection can still succeed by itself later.
        let connected = *extras.status().borrow() == Status::Ready;
        if self.unconnected.load(Ordering::SeqCst)
            && !connected
            && let Err(error) = extras.sign_out().await
        {
            tracing::warn!(%error, "could not reset the extra features");
        }
        extras.shutdown().await;
    }
}

impl Live {
    async fn spotify_lyrics(&self, uri: &str) -> Option<FoundLyrics> {
        let extras = self.extras.as_ref()?;
        let id = uri.strip_prefix("spotify:track:")?;
        let found = optional("Spotify's lyrics", extras.lyrics(id)).await?;
        FoundLyrics::from_spotify(&found)
    }
}

/// Returns what the extra features read, and logs why they couldn't.
async fn optional<T>(
    what: &str,
    read: impl Future<Output = spowify_extras::Result<T>>,
) -> Option<T> {
    match tokio::time::timeout(EXTRAS_PATIENCE, read).await {
        Ok(Ok(found)) => Some(found),
        Ok(Err(spowify_extras::Error::NotAvailable)) => None,
        Ok(Err(error)) => {
            tracing::warn!(%error, "could not load {what}");
            None
        }
        Err(_) => {
            tracing::debug!("loading {what} took too long");
            None
        }
    }
}

async fn log_failures(mut status: watch::Receiver<Status>) {
    while status.changed().await.is_ok() {
        if let Status::Failed(failure) = *status.borrow_and_update() {
            tracing::warn!(%failure, "the extra features failed");
        }
    }
}

/// Returns how connecting ended, or `None` while it goes on.
fn connection_result(status: Status) -> Option<Result<()>> {
    let message = match status {
        Status::Approving | Status::Connecting => return None,
        Status::Ready => return Some(Ok(())),
        Status::Failed(failure) => failure.to_string(),
        Status::Declined | Status::SignedOut | Status::NeedsApproval => {
            "Couldn't turn on the extra features. Try again.".into()
        }
    };
    Some(Err(AppError::new(ErrorKind::Internal, message)))
}

fn extras_stopped() -> AppError {
    AppError::new(ErrorKind::Internal, "The extra features have stopped.")
}

/// Connects, asking for approval in the browser unless the last one can still be used.
async fn connect_extras(extras: &Extras) -> Result<()> {
    let mut status = extras.status();
    let can_retry = matches!(
        *status.borrow_and_update(),
        Status::Failed(Failure::Network | Failure::Unfinished)
    );
    if can_retry {
        extras.retry();
        // The old failure stays until the new attempt starts.
        status.changed().await.map_err(|_| extras_stopped())?;
    } else {
        extras.accept(open_in_browser).await?;
    }
    let ended = status.wait_for(|status| connection_result(*status).is_some());
    let ended = *ended.await.map_err(|_| extras_stopped())?;
    connection_result(ended).unwrap_or_else(|| Err(extras_stopped()))
}

fn open_in_browser(address: &str) -> Result<()> {
    open::that_detached(address)
        .map_err(|_| AppError::new(ErrorKind::Internal, "Couldn't open your browser."))
}

impl Backend for Live {
    fn player_state(&self) -> watch::Receiver<PlayerState> {
        self.app.player.state()
    }

    fn queue_updates(&self) -> watch::Receiver<Queue> {
        self.app.player.queue_updates()
    }

    fn setup_updates(&self) -> watch::Receiver<Option<SetupStatus>> {
        self.app.setup_updates()
    }

    async fn setup_status(&self) -> Result<SetupStatus> {
        self.app.setup_status().await
    }

    async fn account_problem(&self) -> Option<AccountProblem> {
        self.app.spotify.account_problem().await
    }

    async fn preferences(&self) -> Preferences {
        self.app.preferences().await
    }

    async fn playlist_layout(&self) -> PlaylistLayout {
        self.app.playlist_layout().await
    }

    async fn themes(&self) -> Themes {
        self.app.themes().await
    }

    async fn client_id(&self) -> Option<String> {
        self.app.saved_client_id().await
    }

    fn update_state(&self) -> watch::Receiver<UpdateState> {
        self.updates.watch()
    }

    async fn system_options(&self) -> SystemOptions {
        let player = self.app.player_options().await;
        // These only fail if reading them panicked.
        let outputs = tokio::task::spawn_blocking(audio_outputs).await;
        let autostart = tokio::task::spawn_blocking(autostart::is_enabled).await;
        SystemOptions {
            device_name: player.device_name,
            outputs: outputs.unwrap_or_default(),
            audio_device: player.audio_device,
            autostart: autostart.unwrap_or_default(),
        }
    }

    async fn profile(&self) -> Result<Profile> {
        self.app.spotify.profile().await
    }

    async fn history(&self) -> Result<Vec<HeardTrack>> {
        self.app.spotify.history().await
    }

    async fn playlists(&self, offset: u32) -> Result<Page<Card>> {
        self.app.spotify.playlists(offset).await
    }

    async fn saved_albums(&self, offset: u32) -> Result<Page<Card>> {
        self.app.spotify.saved_albums(offset).await
    }

    async fn followed_artists(&self) -> Result<Vec<Card>> {
        self.app.spotify.followed_artists().await
    }

    async fn saved_tracks(&self, offset: u32) -> Result<Page<TrackRow>> {
        self.app.spotify.saved_tracks(offset).await
    }

    async fn saved_tracks_in_background(&self, offset: u32) -> Result<Page<TrackRow>> {
        self.app.spotify.in_background().saved_tracks(offset).await
    }

    async fn playlist(&self, id: &str) -> Result<PlaylistDetail> {
        self.app.spotify.playlist(id).await
    }

    async fn playlist_tracks(&self, id: &str, offset: u32) -> Result<Page<TrackRow>> {
        self.app.spotify.playlist_tracks(id, offset).await
    }

    async fn playlist_contains(&self, id: &str, uri: &str) -> Result<bool> {
        self.app.spotify.playlist_contains(id, uri).await
    }

    async fn edit_songs(&self, playlist: &str, edit: &SongEdit) -> Result<u32> {
        let spotify = &self.app.spotify;
        match edit {
            SongEdit::Move(change) => {
                spotify.move_playlist_tracks(playlist, *change).await?;
                Ok(0)
            }
            SongEdit::Remove {
                uri,
                position,
                copies,
            } => spotify.remove_copy(playlist, uri, *position, *copies).await,
        }
    }

    async fn edit_playlist(
        &self,
        id: &str,
        edit: &PlaylistEdit,
    ) -> Result<Option<PlaylistSettings>> {
        self.app.spotify.edit_playlist(id, edit).await
    }

    async fn can_upload_covers(&self) -> Result<bool> {
        self.app.spotify.can_upload_covers().await
    }

    async fn upload_cover(&self, playlist: &str, cover: &PlaylistCover) -> Result<()> {
        self.app
            .spotify
            .upload_playlist_cover(playlist, cover)
            .await
    }

    async fn create_playlist(&self, name: &str, description: &str) -> Result<Card> {
        self.app.spotify.create_playlist(name, description).await
    }

    async fn search(&self, text: &str) -> Result<SearchResults> {
        self.app.spotify.search(text).await
    }

    async fn search_more(
        &self,
        text: &str,
        kind: SearchKind,
        offset: u32,
    ) -> Result<(SearchResults, Option<u32>)> {
        self.app.spotify.search_more(text, kind, offset).await
    }

    async fn album(&self, id: &str) -> Result<AlbumDetail> {
        self.app.spotify.album(id).await
    }

    async fn album_tracks(&self, id: &str, offset: u32) -> Result<Page<Track>> {
        self.app.spotify.album_tracks(id, offset).await
    }

    async fn artist(&self, id: &str) -> Result<ArtistDetail> {
        self.app.spotify.artist(id).await
    }

    async fn artist_card(&self, id: &str) -> Result<Card> {
        self.app.spotify.artist_card(id).await
    }

    async fn artist_releases(
        &self,
        id: &str,
        group: ReleaseGroup,
        offset: u32,
    ) -> Result<Page<Release>> {
        self.app.spotify.artist_releases(id, group, offset).await
    }

    async fn artist_songs(&self, id: &str, name: &str) -> Result<Vec<Track>> {
        self.app.spotify.artist_songs(id, name).await
    }

    async fn top_artists(&self) -> Result<Vec<Card>> {
        let spotify = self.app.spotify.in_background();
        spotify.top_artists(TimeRange::HalfYear).await
    }

    async fn top_tracks(&self, range: TimeRange) -> Result<Vec<Track>> {
        self.app.spotify.in_background().top_tracks(range).await
    }

    async fn recent_releases(&self) -> Result<Vec<Release>> {
        self.app.spotify.in_background().recent_releases().await
    }

    async fn new_albums(&self) -> Result<Vec<Card>> {
        let page = self.app.spotify.in_background().new_albums(0).await?;
        Ok(page.items)
    }

    async fn more_by(&self, artist_id: &str) -> Result<Vec<Card>> {
        let spotify = self.app.spotify.in_background();
        Ok(spotify.artist_albums(artist_id, 0).await?.items)
    }

    async fn artist_playlists(&self, name: &str) -> Result<Vec<Card>> {
        self.app
            .spotify
            .in_background()
            .artist_playlists(name)
            .await
    }

    async fn check_saved(&self, uris: &[String]) -> Result<Vec<bool>> {
        self.app.spotify.check_saved(uris).await
    }

    async fn lyrics(&self, uri: &str, song: &Song) -> Result<FoundLyrics> {
        if let Some(found) = self.spotify_lyrics(uri).await {
            return Ok(found);
        }
        let lyrics = self.app.lyrics.find(song).await?;
        Ok(FoundLyrics::from_lrclib(lyrics))
    }

    async fn devices(&self) -> Result<Vec<ConnectDevice>> {
        self.app.devices().await
    }

    async fn playback(&self) -> Result<Option<Playback>> {
        self.app.playback().await
    }

    async fn run(&self, command: Command) -> Result<()> {
        let app = &self.app;
        match command {
            Command::SaveClientId(id) => app.save_client_id(&id).await,
            Command::SignIn => app.spotify.sign_in(open_in_browser).await,
            Command::SignInAsking => app.spotify.sign_in_choosing_account(open_in_browser).await,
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
            Command::AddToPlaylist { playlist, uris } => {
                app.spotify.add_to_playlist(&playlist, &uris).await
            }
            Command::RemoveFromPlaylist { playlist, uri } => {
                app.spotify.remove_from_playlist(&playlist, &[uri]).await
            }
            Command::UpdatePlaylist {
                playlist,
                name,
                description,
            } => {
                app.spotify
                    .update_playlist(&playlist, &name, &description)
                    .await
            }
            Command::SavePreferences(preferences) => app.save_preferences(preferences).await,
            Command::SavePlaylistLayout(layout) => app.save_playlist_layout(layout).await,
            Command::RemovePlaylist(id) => app.spotify.remove_playlist(&id).await,
            Command::Transfer(device) => app.transfer_to(&device).await,
            Command::Remote { device, command } => app.spotify.control(&device, command).await,
            Command::RemoteVolume { device, volume } => {
                app.spotify.set_device_volume(&device, volume).await
            }
            Command::PlayOn { device, request } => app.spotify.play_on(&device, &request).await,
            Command::RenameDevice(name) => app.rename_device(&name).await,
            Command::SetAudioDevice(id) => app.set_audio_device(id).await,
            Command::SaveThemes(themes) => app.save_themes(themes).await,
            Command::CheckForUpdate => {
                self.updates.check().await;
                Ok(())
            }
            Command::InstallUpdate => self.updates.install(open_in_browser, run_installer).await,
            Command::SetAutostart(enabled) => autostart::set(enabled),
            Command::OpenHelp(page) => open_in_browser(links::help_address(page)),
            Command::OpenInSpotify(uri) => match links::web_address(&uri) {
                Some(address) => open_in_browser(&address),
                None => Err(AppError::new(
                    ErrorKind::NotFound,
                    "Spotify has no page for this.",
                )),
            },
        }
    }

    async fn extras_artist(&self, id: &str) -> Option<Arc<Artist>> {
        let extras = self.extras.as_ref()?;
        optional("an artist's extras", extras.artist(id)).await
    }

    async fn extras_profile(&self, user: &str) -> Option<Arc<Profile>> {
        let extras = self.extras.as_ref()?;
        optional("a user's profile", Source::profile(extras, user)).await
    }

    async fn extras_album_plays(&self, id: &str) -> Option<Arc<Plays>> {
        let extras = self.extras.as_ref()?;
        optional("an album's play counts", extras.album_plays(id)).await
    }

    async fn extras_choice(&self) -> Option<ExtrasChoice> {
        self.extras.as_ref()?;
        Some(self.app.extras_choice().await)
    }

    fn set_extras_account(&self, account: Option<&str>) {
        if let Some(extras) = &self.extras {
            extras.set_account(account);
        }
    }

    async fn accept_extras(&self) -> Result<()> {
        let extras = self.extras.as_ref().ok_or_else(extras_stopped)?;
        self.unconnected.store(true, Ordering::SeqCst);
        connect_extras(extras).await?;
        self.unconnected.store(false, Ordering::SeqCst);
        Ok(())
    }

    async fn decline_extras(&self) -> Result<()> {
        self.unconnected.store(false, Ordering::SeqCst);
        match &self.extras {
            Some(extras) => extras.decline().await,
            None => Ok(()),
        }
    }

    async fn forget_extras(&self) -> Result<()> {
        self.unconnected.store(false, Ordering::SeqCst);
        match &self.extras {
            Some(extras) => extras.sign_out().await,
            None => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spotify_lyrics_name_their_provider() {
        let credit = |lyrics, provider: Option<&str>| {
            let provider = provider.map(str::to_owned);
            FoundLyrics::from_spotify(&SpotifyLyrics { lyrics, provider }).map(|found| found.credit)
        };
        assert_eq!(credit(Lyrics::Missing, Some("Someone")), None);
        assert_eq!(
            credit(Lyrics::Instrumental, Some("Someone")).as_deref(),
            Some("Lyrics from Spotify, provided by Someone")
        );
        assert_eq!(
            credit(Lyrics::Instrumental, None).as_deref(),
            Some("Lyrics from Spotify")
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_read_that_fails_or_hangs_gives_nothing() {
        use spowify_extras::Error;

        assert_eq!(optional("it", async { Ok(1) }).await, Some(1));
        for error in [Error::NotAvailable, Error::Network, Error::BadAnswer] {
            assert_eq!(optional::<u8>("it", async { Err(error) }).await, None);
        }
        let hangs = std::future::pending::<spowify_extras::Result<u8>>();
        assert_eq!(optional("it", hangs).await, None);
    }

    #[test]
    fn connecting_ends_only_once_it_works_or_fails() {
        for status in [Status::Approving, Status::Connecting] {
            assert!(connection_result(status).is_none(), "{status:?}");
        }
        assert!(matches!(connection_result(Status::Ready), Some(Ok(()))));
        let failed = connection_result(Status::Failed(Failure::WrongAccount));
        let message = failed.expect("ended").expect_err("failed").message;
        assert_eq!(message, Failure::WrongAccount.to_string());
        assert!(matches!(
            connection_result(Status::NeedsApproval),
            Some(Err(_))
        ));
    }
}
