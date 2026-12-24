//! The reads, and the types they return.

mod artist;
mod home;
mod json;
mod lyrics;
mod people;
mod songs;

use std::collections::HashMap;
use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use spowify_core::error::Result as CoreResult;
use spowify_core::model::Track;
use spowify_core::spotify::{Card, Page, Profile, Release};

use crate::cache::{Limits, Shelf};
use crate::error::{Error, Result};
use crate::extras::{Connected, Extras};
use crate::link::{Call, Connector, Link};

pub use artist::{Artist, City, PopularSong};
pub use home::Home;
pub use lyrics::SpotifyLyrics;
pub use people::Friend;

const MINUTE: Duration = Duration::from_secs(60);
const HOUR: Duration = Duration::from_secs(60 * 60);

/// The reads the interface can ask for. Every one fails with `Error::NotAvailable` while the
/// session isn't connected.
pub trait Source: Send + Sync + 'static {
    /// Loads the numbers, popular songs and related artists of an artist.
    fn artist(&self, id: &str) -> impl Future<Output = Result<Arc<Artist>>> + Send;

    /// Returns how often each song of an album was played, by song URI.
    fn album_plays(
        &self,
        id: &str,
    ) -> impl Future<Output = Result<Arc<HashMap<String, u64>>>> + Send;

    /// Loads a user's name and picture.
    fn profile(&self, user: &str) -> impl Future<Output = Result<Arc<Profile>>> + Send;

    /// Loads several users, in the order given.
    fn profiles(&self, users: &[String]) -> impl Future<Output = Vec<Result<Arc<Profile>>>> + Send;

    /// Loads Spotify's lyrics for a song.
    fn lyrics(&self, track: &str) -> impl Future<Output = Result<Arc<SpotifyLyrics>>> + Send;

    /// Loads any playlist, including Spotify's own, without its songs.
    fn playlist(&self, id: &str) -> impl Future<Output = Result<Card>> + Send;

    /// Loads a page of a playlist's songs.
    fn playlist_songs(
        &self,
        id: &str,
        offset: u32,
    ) -> impl Future<Output = Result<Arc<Page<Track>>>> + Send;

    /// Loads Made for you and the top mixes. `web_token` supplies a Web API token.
    fn home(
        &self,
        web_token: impl Future<Output = CoreResult<String>> + Send,
    ) -> impl Future<Output = Result<Arc<Home>>> + Send;

    /// Loads recent releases by the artists the user follows, newest first.
    fn new_releases(&self) -> impl Future<Output = Result<Arc<Vec<Release>>>> + Send;

    /// Loads what friends are listening to, newest first.
    fn friends(&self) -> impl Future<Output = Result<Arc<Vec<Friend>>>> + Send;

    /// Loads the songs of the radio for a song, artist, album or playlist URI.
    fn radio(&self, uri: &str) -> impl Future<Output = Result<Arc<Vec<Track>>>> + Send;
}

/// What the session has loaded. Kept only in memory.
pub struct Memory {
    limits: Limits,
    artists: Shelf<Artist>,
    album_plays: Shelf<HashMap<String, u64>>,
    profiles: Shelf<Profile>,
    lyrics: Shelf<SpotifyLyrics>,
    playlists: Shelf<songs::Playlist>,
    pages: Shelf<Page<Track>>,
    home: Shelf<Home>,
    releases: Shelf<Vec<Release>>,
    friends: Shelf<Vec<Friend>>,
    radios: Shelf<Vec<Track>>,
}

impl Default for Memory {
    fn default() -> Self {
        Self {
            limits: Limits::default(),
            artists: Shelf::new(30 * MINUTE, 30),
            album_plays: Shelf::new(6 * HOUR, 50),
            profiles: Shelf::new(6 * HOUR, 200),
            lyrics: Shelf::new(6 * HOUR, 40),
            playlists: Shelf::new(5 * MINUTE, 5),
            pages: Shelf::new(5 * MINUTE, 20),
            home: Shelf::new(10 * MINUTE, 1),
            releases: Shelf::new(HOUR, 1),
            friends: Shelf::new(Duration::ZERO, 1),
            radios: Shelf::new(5 * MINUTE, 5),
        }
    }
}

impl<L: Link> Connected<L> {
    async fn call(&self, call: Call) -> Result<Vec<u8>> {
        self.memory.limits.call(&self.link, &call).await
    }
}

impl<C: Connector> Extras<C> {
    fn live(&self) -> Result<Arc<Connected<C::Link>>> {
        self.connected().ok_or(Error::NotAvailable)
    }
}

impl<C: Connector> Source for Extras<C> {
    async fn artist(&self, id: &str) -> Result<Arc<Artist>> {
        let id = json::id(id)?;
        let live = self.live()?;
        let load = artist::artist(&live, id);
        live.memory.artists.get(id, load).await
    }

    async fn album_plays(&self, id: &str) -> Result<Arc<HashMap<String, u64>>> {
        let id = json::id(id)?;
        let live = self.live()?;
        let load = artist::album_plays(&live, id);
        live.memory.album_plays.get(id, load).await
    }

    async fn profile(&self, user: &str) -> Result<Arc<Profile>> {
        let live = self.live()?;
        let load = people::profile(&live, user);
        live.memory.profiles.get(user, load).await
    }

    async fn profiles(&self, users: &[String]) -> Vec<Result<Arc<Profile>>> {
        people::in_turns(users.iter().map(|user| self.profile(user)).collect()).await
    }

    async fn lyrics(&self, track: &str) -> Result<Arc<SpotifyLyrics>> {
        let track = json::id(track)?;
        let live = self.live()?;
        let load = lyrics::lyrics(&live, track);
        live.memory.lyrics.get(track, load).await
    }

    async fn playlist(&self, id: &str) -> Result<Card> {
        let id = json::id(id)?;
        let live = self.live()?;
        let load = songs::playlist(&live, id);
        let playlist = live.memory.playlists.get(id, load).await?;
        let mut card = playlist.card.clone();
        if let Some(about) = &mut card.playlist
            && !about.owner_id.is_empty()
        {
            // The ID stands in if the owner's name can't be loaded.
            if let Ok(owner) = self.profile(&about.owner_id).await {
                about.owner.clone_from(&owner.name);
                card.subtitle.clone_from(&owner.name);
            }
        }
        Ok(card)
    }

    async fn playlist_songs(&self, id: &str, offset: u32) -> Result<Arc<Page<Track>>> {
        let id = json::id(id)?;
        let live = self.live()?;
        let load = async {
            let load = songs::playlist(&live, id);
            let playlist = live.memory.playlists.get(id, load).await?;
            songs::page(&live, &playlist, offset).await
        };
        let key = format!("{id}:{offset}");
        live.memory.pages.get(&key, load).await
    }

    async fn home(
        &self,
        web_token: impl Future<Output = CoreResult<String>> + Send,
    ) -> Result<Arc<Home>> {
        let live = self.live()?;
        let load = home::home(&live, web_token);
        live.memory.home.get("", load).await
    }

    async fn new_releases(&self) -> Result<Arc<Vec<Release>>> {
        let live = self.live()?;
        let load = home::new_releases(&live);
        live.memory.releases.get("", load).await
    }

    async fn friends(&self) -> Result<Arc<Vec<Friend>>> {
        let live = self.live()?;
        let load = people::friends(&live);
        live.memory.friends.get("", load).await
    }

    async fn radio(&self, uri: &str) -> Result<Arc<Vec<Track>>> {
        let seed = songs::seed(uri)?;
        let live = self.live()?;
        let load = songs::radio(&live, seed);
        live.memory.radios.get(uri, load).await
    }
}

#[cfg(test)]
mod tests;
