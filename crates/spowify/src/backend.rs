//! Defines what the interface needs from the rest of the app.

use std::future::Future;
use std::sync::Arc;

use spowify_core::error::{AppError, ErrorKind, Result};
use spowify_core::lyrics::{Lyrics, LyricsSource, Song};
use spowify_core::model::{PlayerState, Queue, RepeatMode, Track};
use spowify_core::player::Player;
use spowify_core::spotify::{
    AlbumDetail, ArtistDetail, ArtistFacts, Card, Device, HeardTrack, Page, PlayRequest,
    PlaylistDetail, Profile, SearchResults, TimeRange, TrackRow,
};
use spowify_core::{App, Preferences, SetupStatus};
use tokio::sync::watch;

use crate::links;

/// An action the user asked for. Not `Debug`, because it can hold the Soloist key.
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
    Transfer(String),
    OpenInSpotify(String),
    SavePreferences(Preferences),
}

pub trait Backend: Send + Sync + 'static {
    fn player_state(&self) -> watch::Receiver<PlayerState>;
    fn queue_updates(&self) -> watch::Receiver<Queue>;
    /// Returns setup status updates. Call it only once, inside a tokio runtime.
    fn setup_updates(&self) -> watch::Receiver<Option<SetupStatus>>;
    fn setup_status(&self) -> impl Future<Output = Result<SetupStatus>> + Send;
    fn preferences(&self) -> impl Future<Output = Preferences> + Send;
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
    fn create_playlist(
        &self,
        name: &str,
        description: &str,
    ) -> impl Future<Output = Result<Card>> + Send;
    /// Finds up to ten songs, artists, albums and playlists each.
    fn search(&self, text: &str) -> impl Future<Output = Result<SearchResults>> + Send;
    /// Loads an album and its first page of songs.
    fn album(&self, id: &str) -> impl Future<Output = Result<AlbumDetail>> + Send;
    fn album_tracks(
        &self,
        id: &str,
        offset: u32,
    ) -> impl Future<Output = Result<Page<Track>>> + Send;
    /// Loads an artist and their first page of albums.
    fn artist(&self, id: &str) -> impl Future<Output = Result<ArtistDetail>> + Send;
    fn artist_albums(
        &self,
        id: &str,
        offset: u32,
    ) -> impl Future<Output = Result<Page<Card>>> + Send;
    /// Counts an artist's releases and finds the latest and the oldest.
    fn artist_facts(&self, id: &str) -> impl Future<Output = Result<ArtistFacts>> + Send;
    /// Loads up to 50 artists the user plays most.
    fn top_artists(&self) -> impl Future<Output = Result<Vec<Card>>> + Send;
    /// Checks whether each item is saved or followed, in the same order.
    fn check_saved(&self, uris: &[String]) -> impl Future<Output = Result<Vec<bool>>> + Send;
    fn lyrics(&self, song: &Song) -> impl Future<Output = Result<Lyrics>> + Send;
    fn devices(&self) -> impl Future<Output = Result<Vec<Device>>> + Send;
    fn run(&self, command: Command) -> impl Future<Output = Result<()>> + Send;
}

/// Connects the interface to the real app.
pub struct Live(pub Arc<App>);

fn open_in_browser(address: &str) -> Result<()> {
    open::that_detached(address)
        .map_err(|_| AppError::new(ErrorKind::Internal, "Couldn't open your browser."))
}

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

    async fn preferences(&self) -> Preferences {
        self.0.preferences().await
    }

    async fn profile(&self) -> Result<Profile> {
        self.0.spotify.profile().await
    }

    async fn history(&self) -> Result<Vec<HeardTrack>> {
        self.0.spotify.history().await
    }

    async fn playlists(&self, offset: u32) -> Result<Page<Card>> {
        self.0.spotify.playlists(offset).await
    }

    async fn saved_albums(&self, offset: u32) -> Result<Page<Card>> {
        self.0.spotify.saved_albums(offset).await
    }

    async fn followed_artists(&self) -> Result<Vec<Card>> {
        self.0.spotify.followed_artists().await
    }

    async fn saved_tracks(&self, offset: u32) -> Result<Page<TrackRow>> {
        self.0.spotify.saved_tracks(offset).await
    }

    async fn saved_tracks_in_background(&self, offset: u32) -> Result<Page<TrackRow>> {
        self.0.spotify.in_background().saved_tracks(offset).await
    }

    async fn playlist(&self, id: &str) -> Result<PlaylistDetail> {
        self.0.spotify.playlist(id).await
    }

    async fn playlist_tracks(&self, id: &str, offset: u32) -> Result<Page<TrackRow>> {
        self.0.spotify.playlist_tracks(id, offset).await
    }

    async fn playlist_contains(&self, id: &str, uri: &str) -> Result<bool> {
        self.0.spotify.playlist_contains(id, uri).await
    }

    async fn create_playlist(&self, name: &str, description: &str) -> Result<Card> {
        self.0.spotify.create_playlist(name, description).await
    }

    async fn search(&self, text: &str) -> Result<SearchResults> {
        self.0.spotify.search(text).await
    }

    async fn album(&self, id: &str) -> Result<AlbumDetail> {
        self.0.spotify.album(id).await
    }

    async fn album_tracks(&self, id: &str, offset: u32) -> Result<Page<Track>> {
        self.0.spotify.album_tracks(id, offset).await
    }

    async fn artist(&self, id: &str) -> Result<ArtistDetail> {
        self.0.spotify.artist(id).await
    }

    async fn artist_albums(&self, id: &str, offset: u32) -> Result<Page<Card>> {
        self.0.spotify.artist_albums(id, offset).await
    }

    async fn artist_facts(&self, id: &str) -> Result<ArtistFacts> {
        self.0.spotify.in_background().artist_facts(id).await
    }

    async fn top_artists(&self) -> Result<Vec<Card>> {
        let spotify = self.0.spotify.in_background();
        spotify.top_artists(TimeRange::HalfYear).await
    }

    async fn check_saved(&self, uris: &[String]) -> Result<Vec<bool>> {
        self.0.spotify.check_saved(uris).await
    }

    async fn lyrics(&self, song: &Song) -> Result<Lyrics> {
        self.0.lyrics.find(song).await
    }

    async fn devices(&self) -> Result<Vec<Device>> {
        let this_app = Some(self.0.player.device_name());
        self.0.spotify.devices(this_app).await
    }

    async fn run(&self, command: Command) -> Result<()> {
        let app = &self.0;
        match command {
            Command::SaveClientId(id) => app.save_client_id(&id).await,
            Command::SignIn => app.spotify.sign_in(open_in_browser).await,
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
            Command::Transfer(device_id) => app.spotify.transfer(&device_id).await,
            Command::OpenInSpotify(uri) => match links::web_address(&uri) {
                Some(address) => open_in_browser(&address),
                None => Err(AppError::new(
                    ErrorKind::NotFound,
                    "Spotify has no page for this.",
                )),
            },
        }
    }
}
