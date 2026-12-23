//! Fetches cover art, keeps a bounded amount of it in memory and writes none to disk.

use std::collections::{HashMap, HashSet, VecDeque};
use std::future::Future;
use std::hash::Hash;
use std::io::Cursor;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use image::{ImageReader, Limits};
use slint::{Rgba8Pixel, SharedPixelBuffer};
use tokio::runtime::Handle;
use tokio::sync::Semaphore;

const PARALLEL: usize = 4;
/// Far more than fit on screen, so anything older than these has been scrolled past.
const MAX_WAITING: usize = 64;
const MAX_DOWNLOAD_BYTES: usize = 4 * 1024 * 1024;
const MAX_SOURCE_SIDE: u32 = 4096;
const MAX_DECODE_BYTES: u64 = 64 * 1024 * 1024;

/// Decoded art. Unlike `slint::Image`, it can cross threads.
pub type Pixels = SharedPixelBuffer<Rgba8Pixel>;

/// An address and the longest side it is wanted at.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct CoverKey {
    pub url: String,
    pub side: u32,
}

pub trait Fetch: Send + Sync + 'static {
    fn fetch(&self, url: &str) -> impl Future<Output = Option<Vec<u8>>> + Send;
}

/// Downloads over https only, giving up on anything too large.
pub struct Https(reqwest::Client);

impl Https {
    pub fn new() -> reqwest::Result<Self> {
        reqwest::Client::builder()
            .https_only(true)
            .timeout(Duration::from_secs(15))
            .redirect(reqwest::redirect::Policy::limited(3))
            .build()
            .map(Self)
    }
}

impl Fetch for Https {
    async fn fetch(&self, url: &str) -> Option<Vec<u8>> {
        let mut response = self.0.get(url).send().await.ok()?.error_for_status().ok()?;
        let too_large = |length: usize| length > MAX_DOWNLOAD_BYTES;
        if response
            .content_length()
            .is_some_and(|length| usize::try_from(length).map_or(true, too_large))
        {
            return None;
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await.ok()? {
            if too_large(bytes.len() + chunk.len()) {
                return None;
            }
            bytes.extend_from_slice(&chunk);
        }
        Some(bytes)
    }
}

/// Shrinks to fit `side` without cropping. Never enlarges.
pub fn decode(bytes: &[u8], side: u32) -> Option<Pixels> {
    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_SOURCE_SIDE);
    limits.max_image_height = Some(MAX_SOURCE_SIDE);
    limits.max_alloc = Some(MAX_DECODE_BYTES);
    reader.limits(limits);
    let mut decoded = reader.decode().ok()?;
    if decoded.width() > side || decoded.height() > side {
        decoded = decoded.thumbnail(side, side);
    }
    let rgba = decoded.into_rgba8();
    Some(Pixels::clone_from_slice(
        rgba.as_raw(),
        rgba.width(),
        rgba.height(),
    ))
}

/// Covers wanted and being fetched. The newest request is served first.
#[derive(Default)]
struct Pending {
    waiting: VecDeque<CoverKey>,
    active: HashSet<CoverKey>,
}

impl Pending {
    /// Returns whether this added a job.
    fn push(&mut self, key: CoverKey) -> bool {
        if self.active.contains(&key) {
            return false;
        }
        let already = self.waiting.iter().position(|waiting| *waiting == key);
        if let Some(at) = already {
            self.waiting.remove(at);
        }
        self.waiting.push_back(key);
        if self.waiting.len() > MAX_WAITING {
            self.waiting.pop_front();
        }
        already.is_none()
    }

    fn pop(&mut self) -> Option<CoverKey> {
        let key = self.waiting.pop_back()?;
        self.active.insert(key.clone());
        Some(key)
    }
}

/// A queue served by a few workers. Clones share it.
#[derive(Clone)]
pub struct Loader {
    pending: Arc<Mutex<Pending>>,
    jobs: Arc<Semaphore>,
}

impl Loader {
    /// `deliver` receives every finished cover, `None` for one that couldn't be
    /// had. Call [`Loader::finished`] once it has been stored.
    pub fn start<F: Fetch>(
        runtime: &Handle,
        fetcher: Arc<F>,
        deliver: impl Fn(CoverKey, Option<Pixels>) + Clone + Send + 'static,
    ) -> Self {
        let loader = Self {
            pending: Arc::default(),
            jobs: Arc::new(Semaphore::new(0)),
        };
        for _ in 0..PARALLEL {
            let loader = loader.clone();
            let fetcher = Arc::clone(&fetcher);
            let deliver = deliver.clone();
            runtime.spawn(async move { loader.work(&*fetcher, deliver).await });
        }
        loader
    }

    async fn work<F: Fetch>(&self, fetcher: &F, deliver: impl Fn(CoverKey, Option<Pixels>)) {
        while let Ok(job) = self.jobs.acquire().await {
            job.forget();
            // Empty when the job's cover was dropped as stale.
            let Some(key) = self.lock().pop() else {
                continue;
            };
            let side = key.side;
            let pixels = match fetcher.fetch(&key.url).await {
                Some(bytes) => tokio::task::spawn_blocking(move || decode(&bytes, side))
                    .await
                    .ok()
                    .flatten(),
                None => None,
            };
            deliver(key, pixels);
        }
    }

    pub fn request(&self, key: CoverKey) {
        if self.lock().push(key) {
            self.jobs.add_permits(1);
        }
    }

    pub fn finished(&self, key: &CoverKey) {
        self.lock().active.remove(key);
    }

    pub fn drop_waiting(&self) {
        self.lock().waiting.clear();
    }

    #[cfg(test)]
    pub fn waiting(&self) -> usize {
        self.lock().waiting.len()
    }

    fn lock(&self) -> MutexGuard<'_, Pending> {
        self.pending.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Keeps the most recently used values within a byte limit and an entry limit.
pub struct ByteCache<K, V> {
    entries: HashMap<K, Entry<V>>,
    used_bytes: usize,
    max_bytes: usize,
    max_entries: usize,
    clock: u64,
}

struct Entry<V> {
    value: V,
    bytes: usize,
    used_at: u64,
}

impl<K: Clone + Eq + Hash, V> ByteCache<K, V> {
    pub fn new(max_bytes: usize, max_entries: usize) -> Self {
        Self {
            entries: HashMap::new(),
            used_bytes: 0,
            max_bytes,
            max_entries,
            clock: 0,
        }
    }

    pub fn get(&mut self, key: &K) -> Option<&V> {
        self.clock += 1;
        let entry = self.entries.get_mut(key)?;
        entry.used_at = self.clock;
        Some(&entry.value)
    }

    pub fn insert(&mut self, key: K, value: V, bytes: usize) {
        self.clock += 1;
        let entry = Entry {
            value,
            bytes,
            used_at: self.clock,
        };
        self.used_bytes += bytes;
        if let Some(old) = self.entries.insert(key, entry) {
            self.used_bytes -= old.bytes;
        }
        while self.used_bytes > self.max_bytes || self.entries.len() > self.max_entries {
            let Some(oldest) = self
                .entries
                .iter()
                .min_by_key(|(_, entry)| entry.used_at)
                .map(|(key, _)| key.clone())
            else {
                break;
            };
            if let Some(old) = self.entries.remove(&oldest) {
                self.used_bytes -= old.bytes;
            }
        }
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.used_bytes = 0;
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use tokio::sync::mpsc;

    use super::*;
    use crate::mock::png;

    fn key(n: usize) -> CoverKey {
        CoverKey {
            url: format!("https://covers.invalid/{n}"),
            side: 96,
        }
    }

    #[test]
    fn shrinks_without_cropping_and_never_enlarges() {
        let wide = decode(&png(300, 200, [1, 2, 3]), 96).expect("decodes");
        assert_eq!((wide.width(), wide.height()), (96, 64));

        let small = decode(&png(20, 20, [1, 2, 3]), 96).expect("decodes");
        assert_eq!((small.width(), small.height()), (20, 20));

        assert!(decode(b"not an image", 96).is_none());
    }

    #[test]
    fn refuses_an_image_that_would_be_huge() {
        let too_wide = png(MAX_SOURCE_SIDE + 1, 1, [0, 0, 0]);

        assert!(decode(&too_wide, 96).is_none());
    }

    #[test]
    fn serves_the_newest_request_first_and_drops_stale_ones() {
        let mut pending = Pending::default();
        for n in 0..MAX_WAITING + 2 {
            assert!(pending.push(key(n)));
        }
        assert!(!pending.push(key(5)), "asked for again, not added again");

        assert_eq!(pending.pop(), Some(key(5)));
        assert_eq!(pending.pop(), Some(key(MAX_WAITING + 1)));
        assert!(!pending.push(key(5)), "already being fetched");
        assert!(!pending.waiting.contains(&key(0)));
        assert!(!pending.waiting.contains(&key(1)));
    }

    #[test]
    fn the_cache_drops_what_was_used_longest_ago() {
        let mut cache = ByteCache::new(100, 10);
        cache.insert("a", 1, 40);
        cache.insert("b", 2, 40);
        cache.get(&"a");

        cache.insert("c", 3, 40);

        assert!(cache.get(&"b").is_none());
        assert!(cache.get(&"a").is_some() && cache.get(&"c").is_some());
        assert_eq!(cache.used_bytes, 80);
    }

    /// Records how many fetches run at once.
    #[derive(Default)]
    struct Counting {
        running: AtomicUsize,
        most: AtomicUsize,
    }

    impl Fetch for Counting {
        async fn fetch(&self, _url: &str) -> Option<Vec<u8>> {
            let running = self.running.fetch_add(1, Ordering::SeqCst) + 1;
            self.most.fetch_max(running, Ordering::SeqCst);
            tokio::time::sleep(Duration::from_millis(10)).await;
            self.running.fetch_sub(1, Ordering::SeqCst);
            Some(png(8, 8, [9, 9, 9]))
        }
    }

    #[tokio::test]
    async fn fetches_a_few_at_a_time_and_delivers_each_once() {
        let fetcher = Arc::new(Counting::default());
        let (sender, mut delivered) = mpsc::unbounded_channel();
        let loader = Loader::start(
            &Handle::current(),
            Arc::clone(&fetcher),
            move |key, pixels| {
                let _ = sender.send((key, pixels.is_some()));
            },
        );

        for n in 0..12 {
            loader.request(key(n));
            loader.request(key(n));
        }
        let mut seen = HashSet::new();
        for _ in 0..12 {
            let (key, ok) = delivered.recv().await.expect("delivered");
            assert!(ok);
            assert!(seen.insert(key), "delivered twice");
        }

        assert_eq!(fetcher.most.load(Ordering::SeqCst), PARALLEL);
    }

    #[tokio::test]
    async fn plain_http_is_refused() {
        let fetcher = Https::new().expect("client");

        assert!(
            fetcher
                .fetch("http://127.0.0.1:1/cover.png")
                .await
                .is_none()
        );
    }
}
