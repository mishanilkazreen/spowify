//! Keeps data in memory for a short time. Spotify forbids writing it to disk.

use std::collections::HashMap;
use std::sync::Arc;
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
    pub(super) artist_cards: Shelf<Card>,
    pub(super) top_artists: Shelf<Vec<Card>>,
    pub(super) top_tracks: Shelf<Vec<Track>>,
    pub(super) releases: Shelf<Page<Release>>,
    pub(super) new_albums: Shelf<Page<Card>>,
    pub(super) artist_songs: Shelf<Vec<Track>>,
    pub(super) artist_playlists: Shelf<Vec<Card>>,
    /// The playlist versions that edits are applied to.
    pub(super) snapshots: HashMap<String, String>,
}

pub(super) struct Shelf<T> {
    values: HashMap<String, (Instant, T)>,
    /// Held while a value loads, so that the same request isn't sent twice at once.
    loading: HashMap<String, Arc<tokio::sync::Mutex<()>>>,
}

impl<T> Default for Shelf<T> {
    fn default() -> Self {
        Self {
            values: HashMap::new(),
            loading: HashMap::new(),
        }
    }
}

impl<T: Clone> Shelf<T> {
    fn get(&self, key: &str, lifetime: Duration) -> Option<T> {
        self.values
            .get(key)
            .filter(|(stored, _)| stored.elapsed() < lifetime)
            .map(|(_, value)| value.clone())
    }

    fn put(&mut self, key: &str, value: T) {
        if self.values.len() >= CAPACITY && !self.values.contains_key(key) {
            let oldest = self.values.iter().min_by_key(|(_, (stored, _))| *stored);
            if let Some(oldest) = oldest.map(|(key, _)| key.clone()) {
                self.values.remove(&oldest);
            }
        }
        self.values.insert(key.to_owned(), (Instant::now(), value));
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
        let turn = {
            let mut cache = lock(&self.inner.cache);
            if let Some(value) = shelf(&mut cache).get(key, lifetime) {
                return Ok(value);
            }
            let loading = &mut shelf(&mut cache).loading;
            Arc::clone(loading.entry(key.to_owned()).or_default())
        };
        // A background request mustn't make a user's request wait for its turn.
        let _turn = if self.background {
            None
        } else {
            Some(turn.lock().await)
        };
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

#[cfg(test)]
mod tests {
    use super::super::testing::{Reply, Server, signed_in};

    #[tokio::test]
    async fn the_same_value_is_not_loaded_twice_at_once() {
        let server = Server::api(|_| Reply::json(r#"{"id":"me"}"#)).await;
        let client = signed_in(&server);

        let (first, second) = tokio::join!(client.profile(), client.profile());

        assert_eq!(first.unwrap().id, "me");
        assert_eq!(second.unwrap().id, "me");
        assert_eq!(server.api_requests().len(), 1);
    }
}
