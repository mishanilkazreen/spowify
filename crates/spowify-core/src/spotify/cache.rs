//! Keeps data in memory for a short time. Spotify forbids writing it to disk.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use crate::error::Result;
use crate::model::Track;

use super::discover::Release;
use super::views::{AlbumDetail, ArtistDetail, Card, Page, Profile};
use super::{SpotifyClient, lock};

const LIFETIME: Duration = Duration::from_secs(5 * 60);
/// For lists that change about once a day.
pub(super) const LONG_LIFETIME: Duration = Duration::from_secs(6 * 60 * 60);
const CAPACITY: usize = 64;

#[derive(Default)]
pub(super) struct Cache {
    /// Increases when the cache is cleared, so that older requests can't store old data.
    generation: u64,
    pub(super) profile: Shelf<Profile>,
    pub(super) albums: Shelf<AlbumDetail>,
    pub(super) artists: Shelf<ArtistDetail>,
    pub(super) top_artists: Shelf<Vec<Card>>,
    pub(super) top_tracks: Shelf<Vec<Track>>,
    pub(super) releases: Shelf<Page<Release>>,
    pub(super) new_albums: Shelf<Page<Card>>,
    pub(super) artist_songs: Shelf<Vec<Track>>,
    pub(super) artist_playlists: Shelf<Vec<Card>>,
    /// The playlist versions that edits are applied to.
    pub(super) snapshots: HashMap<String, String>,
}

pub(super) struct Shelf<T>(HashMap<String, (Instant, T)>);

impl<T> Default for Shelf<T> {
    fn default() -> Self {
        Self(HashMap::new())
    }
}

impl<T: Clone> Shelf<T> {
    fn get(&self, key: &str, lifetime: Duration) -> Option<T> {
        self.0
            .get(key)
            .filter(|(stored, _)| stored.elapsed() < lifetime)
            .map(|(_, value)| value.clone())
    }

    fn put(&mut self, key: &str, value: T) {
        if self.0.len() >= CAPACITY && !self.0.contains_key(key) {
            let oldest = self.0.iter().min_by_key(|(_, (stored, _))| *stored);
            if let Some(oldest) = oldest.map(|(key, _)| key.clone()) {
                self.0.remove(&oldest);
            }
        }
        self.0.insert(key.to_owned(), (Instant::now(), value));
    }
}

impl SpotifyClient {
    pub(super) fn clear_cache(&self) {
        let mut cache = lock(&self.inner.cache);
        *cache = Cache {
            generation: cache.generation + 1,
            ..Cache::default()
        };
    }

    /// Returns a value cached in the last few minutes, or loads and caches it.
    pub(super) async fn cached<T: Clone>(
        &self,
        shelf: fn(&mut Cache) -> &mut Shelf<T>,
        key: &str,
        load: impl Future<Output = Result<T>>,
    ) -> Result<T> {
        self.cached_for(LIFETIME, shelf, key, load).await
    }

    /// Returns a value cached less than `lifetime` ago, or loads and caches it.
    pub(super) async fn cached_for<T: Clone>(
        &self,
        lifetime: Duration,
        shelf: fn(&mut Cache) -> &mut Shelf<T>,
        key: &str,
        load: impl Future<Output = Result<T>>,
    ) -> Result<T> {
        let generation = {
            let mut cache = lock(&self.inner.cache);
            if let Some(value) = shelf(&mut cache).get(key, lifetime) {
                return Ok(value);
            }
            cache.generation
        };
        let value = load.await?;
        let mut cache = lock(&self.inner.cache);
        if cache.generation == generation {
            shelf(&mut cache).put(key, value.clone());
        }
        Ok(value)
    }
}
