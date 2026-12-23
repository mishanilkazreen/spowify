//! Keeps data that rarely changes in memory for a short time. Never writes it to disk, because
//! Spotify forbids it.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use crate::error::Result;

use super::views::{AlbumDetail, ArtistDetail, Profile};
use super::{SpotifyClient, lock};

const LIFETIME: Duration = Duration::from_secs(5 * 60);
const CAPACITY: usize = 32;

#[derive(Default)]
pub(super) struct Cache {
    /// Increases when the cache is cleared, so that older requests can't store old data.
    generation: u64,
    pub(super) profile: Shelf<Profile>,
    pub(super) albums: Shelf<AlbumDetail>,
    pub(super) artists: Shelf<ArtistDetail>,
    /// The playlist versions the interface has loaded. Edits are applied to these versions.
    pub(super) snapshots: HashMap<String, String>,
}

pub(super) struct Shelf<T>(HashMap<String, (Instant, T)>);

impl<T> Default for Shelf<T> {
    fn default() -> Self {
        Self(HashMap::new())
    }
}

impl<T: Clone> Shelf<T> {
    fn get(&self, key: &str) -> Option<T> {
        self.0
            .get(key)
            .filter(|(stored, _)| stored.elapsed() < LIFETIME)
            .map(|(_, value)| value.clone())
    }

    fn put(&mut self, key: &str, value: T) {
        if self.0.len() >= CAPACITY {
            self.0.clear();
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

    /// Returns a cached value, or loads and caches it.
    pub(super) async fn cached<T: Clone>(
        &self,
        shelf: fn(&mut Cache) -> &mut Shelf<T>,
        key: &str,
        load: impl Future<Output = Result<T>>,
    ) -> Result<T> {
        let generation = {
            let mut cache = lock(&self.inner.cache);
            if let Some(value) = shelf(&mut cache).get(key) {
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
