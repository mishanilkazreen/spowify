//! Downloads covers and keeps a limited number in memory. Never writes them to disk, because
//! Spotify forbids it.

use std::collections::{HashMap, HashSet, VecDeque};
use std::future::Future;
use std::hash::Hash;
use std::io::Cursor;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use image::imageops::FilterType;
use image::{DynamicImage, ImageReader, Limits};
use slint::{Rgba8Pixel, SharedPixelBuffer};
use tokio::runtime::Handle;
use tokio::sync::Semaphore;

use crate::tint::{self, CoverTint};

const PARALLEL: usize = 4;
/// The most covers that can wait to load. Older requests are dropped.
const MAX_WAITING: usize = 64;
const MAX_DOWNLOAD_BYTES: usize = 4 * 1024 * 1024;
const MAX_SOURCE_SIDE: u32 = 4096;
const MAX_DECODE_BYTES: u64 = 64 * 1024 * 1024;

/// Decoded image pixels. Used because `slint::Image` can't be sent between threads.
pub type Pixels = SharedPixelBuffer<Rgba8Pixel>;

/// A cover and the background colour taken from it.
pub struct Picture {
    pub pixels: Pixels,
    pub tint: Option<CoverTint>,
}

/// How to fit a picture into a square.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Shape {
    /// Keeps the whole picture. Spotify forbids cropping album covers and artist pictures.
    Whole,
    /// Cuts the edges off, for playlist and profile pictures.
    Square,
}

/// Identifies a loaded cover. `side` is its longest side in pixels.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct CoverKey {
    pub url: String,
    pub side: u32,
    pub shape: Shape,
}

pub trait Fetch: Send + Sync + 'static {
    fn fetch(&self, url: &str) -> impl Future<Output = Option<Vec<u8>>> + Send;
}

/// Downloads covers over https and refuses files that are too large.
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

/// Decodes a cover and resizes it to fit `side`. Slint's software renderer scales images badly, so
/// covers must already be the right size.
pub fn decode(bytes: &[u8], side: u32, shape: Shape) -> Option<Pixels> {
    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_SOURCE_SIDE);
    limits.max_image_height = Some(MAX_SOURCE_SIDE);
    limits.max_alloc = Some(MAX_DECODE_BYTES);
    reader.limits(limits);
    let mut decoded = reader.decode().ok()?;
    if shape == Shape::Square {
        decoded = middle_square(&decoded);
    }
    if decoded.width() > side || decoded.height() > side {
        decoded = decoded.thumbnail(side, side);
    } else if decoded.width() < side && decoded.height() < side {
        decoded = decoded.resize(side, side, FilterType::Triangle);
    }
    let rgba = decoded.into_rgba8();
    Some(Pixels::clone_from_slice(
        rgba.as_raw(),
        rgba.width(),
        rgba.height(),
    ))
}

fn middle_square(picture: &DynamicImage) -> DynamicImage {
    let (width, height) = (picture.width(), picture.height());
    let side = width.min(height);
    picture.crop_imm((width - side) / 2, (height - side) / 2, side, side)
}

fn picture(bytes: &[u8], side: u32, shape: Shape) -> Option<Picture> {
    let pixels = decode(bytes, side, shape)?;
    let tint = tint::from_pixels(pixels.as_slice());
    Some(Picture { pixels, tint })
}

/// Covers that are waiting or loading. The newest request loads first.
#[derive(Default)]
struct Pending {
    waiting: VecDeque<CoverKey>,
    active: HashSet<CoverKey>,
}

impl Pending {
    /// Returns true if the cover wasn't already waiting or loading.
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

/// Loads covers with a few background workers. Clones share the same queue.
#[derive(Clone)]
pub struct Loader {
    pending: Arc<Mutex<Pending>>,
    jobs: Arc<Semaphore>,
}

impl Loader {
    /// Starts the workers. `deliver` gets each cover, or `None` if it couldn't be loaded. Call
    /// [`Loader::finished`] after storing it.
    pub fn start<F: Fetch>(
        runtime: &Handle,
        fetcher: Arc<F>,
        deliver: impl Fn(CoverKey, Option<Picture>) + Clone + Send + 'static,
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

    async fn work<F: Fetch>(&self, fetcher: &F, deliver: impl Fn(CoverKey, Option<Picture>)) {
        while let Ok(job) = self.jobs.acquire().await {
            job.forget();
            // The queue is empty if the cover was dropped while waiting.
            let Some(key) = self.lock().pop() else {
                continue;
            };
            let (side, shape) = (key.side, key.shape);
            let picture = match fetcher.fetch(&key.url).await {
                Some(bytes) => tokio::task::spawn_blocking(move || picture(&bytes, side, shape))
                    .await
                    .ok()
                    .flatten(),
                None => None,
            };
            deliver(key, picture);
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

/// A cache with a size limit and an entry limit. Removes the least recently used values first.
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

    /// Finds a value by its key without marking it as recently used.
    pub fn find(&self, matches: impl Fn(&K) -> bool) -> Option<&V> {
        let entry = self.entries.iter().find(|(key, _)| matches(key))?;
        Some(&entry.1.value)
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
            shape: Shape::Whole,
        }
    }

    #[test]
    fn fits_the_size_asked_for_without_cropping() {
        let decode = |bytes: &[u8], side| decode(bytes, side, Shape::Whole);
        let wide = decode(&png(300, 200, [1, 2, 3]), 96).expect("decodes");
        assert_eq!((wide.width(), wide.height()), (96, 64));

        let small = decode(&png(20, 20, [1, 2, 3]), 96).expect("decodes");
        assert_eq!((small.width(), small.height()), (96, 96));

        assert!(decode(b"not an image", 96).is_none());
    }

    #[test]
    fn refuses_an_image_that_would_be_huge() {
        let too_wide = png(MAX_SOURCE_SIDE + 1, 1, [0, 0, 0]);

        assert!(decode(&too_wide, 96, Shape::Whole).is_none());
    }

    #[test]
    fn a_square_shape_keeps_the_middle() {
        // A black picture with a white square in the middle.
        let picture = |width: u32, height: u32| {
            let side = width.min(height);
            let (left, top) = ((width - side) / 2, (height - side) / 2);
            let image = image::RgbImage::from_fn(width, height, |x, y| {
                let inside = (left..left + side).contains(&x) && (top..top + side).contains(&y);
                image::Rgb([if inside { 255 } else { 0 }; 3])
            });
            let mut bytes = Cursor::new(Vec::new());
            image
                .write_to(&mut bytes, image::ImageFormat::Png)
                .expect("encodes");
            bytes.into_inner()
        };

        for (width, height) in [(300, 100), (100, 300), (40, 20), (200, 200)] {
            let square = decode(&picture(width, height), 64, Shape::Square).expect("decodes");
            assert_eq!((square.width(), square.height()), (64, 64));
            assert!(square.as_slice().iter().all(|pixel| pixel.r == 255));
        }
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

    /// Counts how many downloads run at the same time.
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
            move |key, picture| {
                let _ = sender.send((key, picture.is_some()));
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
