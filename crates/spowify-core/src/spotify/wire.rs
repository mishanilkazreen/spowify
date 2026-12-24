//! The Web API's responses. Spotify can leave most fields out.

use serde::Deserialize;

#[derive(Deserialize)]
pub(super) struct Paging<T> {
    pub items: Option<Vec<Option<T>>>,
    pub total: Option<u32>,
    pub next: Option<String>,
}

impl<T> Default for Paging<T> {
    fn default() -> Self {
        Self {
            items: None,
            total: None,
            next: None,
        }
    }
}

#[derive(Deserialize)]
pub(super) struct Image {
    pub url: Option<String>,
    pub width: Option<u32>,
    pub height: Option<u32>,
}

#[derive(Deserialize)]
pub(super) struct User {
    pub id: String,
    pub display_name: Option<String>,
    pub images: Option<Vec<Image>>,
}

#[derive(Deserialize)]
pub(super) struct Artist {
    pub id: Option<String>,
    pub uri: Option<String>,
    pub name: Option<String>,
    pub images: Option<Vec<Image>>,
}

#[derive(Deserialize)]
pub(super) struct Album {
    pub id: Option<String>,
    pub uri: Option<String>,
    pub name: Option<String>,
    pub images: Option<Vec<Image>>,
    pub artists: Option<Vec<Option<Artist>>>,
    pub album_type: Option<String>,
    pub release_date: Option<String>,
    pub tracks: Option<Paging<Track>>,
}

/// A track, or a podcast episode in a playlist.
#[derive(Deserialize)]
pub(super) struct Track {
    pub id: Option<String>,
    pub uri: Option<String>,
    pub name: Option<String>,
    pub duration_ms: Option<u64>,
    pub explicit: Option<bool>,
    pub is_playable: Option<bool>,
    pub is_local: Option<bool>,
    pub artists: Option<Vec<Option<Artist>>>,
    pub album: Option<Box<Album>>,
    /// Only episodes have their own images.
    pub images: Option<Vec<Image>>,
}

#[derive(Deserialize)]
pub(super) struct Playlist {
    pub id: Option<String>,
    pub uri: Option<String>,
    pub name: Option<String>,
    pub description: Option<String>,
    pub public: Option<bool>,
    pub collaborative: Option<bool>,
    pub snapshot_id: Option<String>,
    pub images: Option<Vec<Image>>,
    pub owner: Option<Owner>,
    /// Missing if the tracks can't be read.
    pub items: Option<Paging<PlaylistEntry>>,
}

#[derive(Deserialize)]
pub(super) struct Owner {
    pub id: Option<String>,
    pub display_name: Option<String>,
}

#[derive(Deserialize)]
pub(super) struct PlaylistEntry {
    pub added_at: Option<String>,
    pub is_local: Option<bool>,
    pub item: Option<Track>,
    /// The old name for `item`.
    pub track: Option<Track>,
}

#[derive(Deserialize)]
pub(super) struct SavedTrack {
    pub added_at: Option<String>,
    pub track: Option<Track>,
}

#[derive(Deserialize)]
pub(super) struct SavedAlbum {
    pub album: Option<Album>,
}

#[derive(Deserialize)]
pub(super) struct FollowedArtists {
    pub artists: CursorPage,
}

#[derive(Deserialize)]
pub(super) struct CursorPage {
    pub items: Option<Vec<Option<Artist>>>,
    pub next: Option<String>,
    pub cursors: Option<Cursors>,
}

#[derive(Deserialize)]
pub(super) struct Cursors {
    pub after: Option<String>,
}

#[derive(Deserialize)]
pub(super) struct RecentlyPlayed {
    pub items: Option<Vec<Option<PlayHistory>>>,
}

#[derive(Deserialize)]
pub(super) struct PlayHistory {
    pub track: Option<Track>,
    pub played_at: Option<String>,
    pub context: Option<PlayContext>,
}

#[derive(Deserialize)]
pub(super) struct PlayContext {
    pub uri: Option<String>,
}

#[derive(Deserialize)]
pub(super) struct Search {
    pub tracks: Option<Paging<Track>>,
    pub albums: Option<Paging<Album>>,
    pub artists: Option<Paging<Artist>>,
    pub playlists: Option<Paging<Playlist>>,
}

#[derive(Deserialize)]
pub(super) struct Devices {
    pub devices: Option<Vec<Option<Device>>>,
}

#[derive(Deserialize)]
pub(super) struct Device {
    pub id: Option<String>,
    pub name: Option<String>,
    #[serde(rename = "type")]
    pub kind: Option<String>,
    pub is_active: Option<bool>,
    pub is_restricted: Option<bool>,
    pub is_private_session: Option<bool>,
    pub volume_percent: Option<u8>,
    pub supports_volume: Option<bool>,
}

#[derive(Deserialize)]
pub(super) struct Playback {
    pub device: Option<Device>,
    pub is_playing: Option<bool>,
    pub progress_ms: Option<u64>,
    pub item: Option<Track>,
    pub context: Option<PlayContext>,
    pub shuffle_state: Option<bool>,
    pub repeat_state: Option<String>,
}

#[derive(Deserialize)]
pub(super) struct Snapshot {
    pub snapshot_id: Option<String>,
}
