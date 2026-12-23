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
use spowify_core::model::ImageSize;
use tokio::runtime::Handle;
use tokio::sync::Notify;

use crate::tint::{self, CoverTint};

const PARALLEL: usize = 8;
/// How many covers that aren't visible yet can load at once. Fewer than `PARALLEL`, so that visible
/// ones never have to wait for them.
const PARALLEL_AHEAD: usize = 6;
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

/// Identifies a loaded cover. `side` is its longest side in pixels. `url` is the picture's usual
/// address, even if another size of it was downloaded.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct CoverKey {
    pub url: String,
    pub side: u32,
    pub shape: Shape,
}

/// A cover to load.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Job {
    pub key: CoverKey,
    /// The address to download from.
    pub source: String,
}

impl Job {
    /// Picks the smallest size that is still sharp at `key.side`, or else the largest one.
    pub fn new(key: CoverKey, offered: &[ImageSize]) -> Self {
        let sharp = offered.iter().filter(|size| size.side >= key.side);
        let source = sharp
            .min_by_key(|size| size.side)
            .or_else(|| offered.iter().max_by_key(|size| size.side))
            .map_or_else(|| key.url.clone(), |size| size.url.clone());
        Self { key, source }
    }
}

pub trait Fetch: Send + Sync + 'static {
    /// Downloads a file, or returns why it couldn't. The reason must not contain the address.
    fn fetch(&self, url: &str) -> impl Future<Output = Result<Vec<u8>, String>> + Send;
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
    async fn fetch(&self, url: &str) -> Result<Vec<u8>, String> {
        let reason = |error: reqwest::Error| error.without_url().to_string();
        let answer = self.0.get(url).send().await.map_err(reason)?;
        let mut response = answer.error_for_status().map_err(reason)?;
        let too_large = |length: usize| length > MAX_DOWNLOAD_BYTES;
        if response
            .content_length()
            .is_some_and(|length| usize::try_from(length).map_or(true, too_large))
        {
            return Err("the file is too large".into());
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(reason)? {
            if too_large(bytes.len() + chunk.len()) {
                return Err("the file is too large".into());
            }
            bytes.extend_from_slice(&chunk);
        }
        Ok(bytes)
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

impl From<Pixels> for Picture {
    fn from(pixels: Pixels) -> Self {
        let tint = tint::from_pixels(pixels.as_slice());
        Self { pixels, tint }
    }
}

/// Downloads and decodes a cover. Fails with the reason.
async fn load<F: Fetch>(fetcher: &F, job: &Job) -> Result<Picture, String> {
    let bytes = fetcher.fetch(&job.source).await?;
    let (side, shape) = (job.key.side, job.key.shape);
    let decoded = tokio::task::spawn_blocking(move || decode(&bytes, side, shape)).await;
    let pixels = decoded.ok().flatten().ok_or("not a readable picture")?;
    Ok(pixels.into())
}

/// Covers that are waiting or loading.
#[derive(Default)]
struct Pending {
    /// Covers that are visible. The newest request loads first.
    waiting: VecDeque<Job>,
    /// Covers that will be visible soon, in the order to load them. They wait for the visible ones.
    ahead: VecDeque<Job>,
    active: HashSet<CoverKey>,
    loading_ahead: usize,
}

impl Pending {
    fn push(&mut self, job: Job) {
        if self.active.contains(&job.key) {
            return;
        }
        self.waiting.retain(|waiting| waiting.key != job.key);
        self.ahead.retain(|ahead| ahead.key != job.key);
        self.waiting.push_back(job);
        if self.waiting.len() > MAX_WAITING {
            self.waiting.pop_front();
        }
    }

    /// Replaces the covers to load ahead, which drops those that are now far away.
    fn look_ahead(&mut self, jobs: Vec<Job>) {
        self.ahead = jobs.into();
        let (waiting, active) = (&self.waiting, &self.active);
        self.ahead.retain(|job| {
            !active.contains(&job.key) && !waiting.iter().any(|other| other.key == job.key)
        });
    }

    /// Returns the next cover to load, and whether it is one to load ahead.
    fn pop(&mut self) -> Option<(Job, bool)> {
        let (job, is_ahead) = match self.waiting.pop_back() {
            Some(job) => (job, false),
            None if self.loading_ahead < PARALLEL_AHEAD => (self.ahead.pop_front()?, true),
            None => return None,
        };
        self.loading_ahead += usize::from(is_ahead);
        self.active.insert(job.key.clone());
        Some((job, is_ahead))
    }
}

/// Loads covers with a few background workers. Clones share the same queue.
#[derive(Clone)]
pub struct Loader {
    pending: Arc<Mutex<Pending>>,
    added: Arc<Notify>,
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
            added: Arc::default(),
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
        loop {
            let next = self.lock().pop();
            let Some((job, is_ahead)) = next else {
                self.added.notified().await;
                continue;
            };
            let picture = load(fetcher, &job)
                .await
                .inspect_err(|reason| tracing::warn!(reason, "could not load a cover"))
                .ok();
            if is_ahead {
                self.lock().loading_ahead -= 1;
            }
            deliver(job.key, picture);
        }
    }

    pub fn request(&self, job: Job) {
        self.lock().push(job);
        self.added.notify_one();
    }

    /// Loads covers that aren't visible yet, once no visible one is waiting. Replaces the ones from
    /// the last call that haven't started.
    pub fn look_ahead(&self, jobs: Vec<Job>) {
        let count = jobs.len().min(PARALLEL_AHEAD);
        self.lock().look_ahead(jobs);
        for _ in 0..count {
            self.added.notify_one();
        }
    }

    pub fn finished(&self, key: &CoverKey) {
        self.lock().active.remove(key);
    }

    pub fn drop_waiting(&self) {
        let mut pending = self.lock();
        pending.waiting.clear();
        pending.ahead.clear();
    }

    #[cfg(test)]
    pub fn waiting(&self) -> usize {
        self.lock().waiting.len()
    }

    #[cfg(test)]
    pub fn waiting_ahead(&self) -> usize {
        self.lock().ahead.len()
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

    fn job(n: usize) -> Job {
        Job::new(key(n), &[])
    }

    fn next(pending: &mut Pending) -> Option<CoverKey> {
        pending.pop().map(|(job, _)| job.key)
    }

    #[test]
    fn picks_the_smallest_size_that_is_sharp() {
        let offered = [640, 300, 64].map(|side| ImageSize {
            url: format!("https://covers.invalid/size/{side}"),
            side,
        });
        let picked = |side: u32| {
            let key = CoverKey { side, ..key(0) };
            Job::new(key, &offered).source
        };

        assert!(picked(40).ends_with("/64"));
        assert!(picked(64).ends_with("/64"));
        assert!(
            picked(80).ends_with("/300"),
            "a small row on a sharp screen"
        );
        assert!(picked(408).ends_with("/640"));
        assert!(picked(900).ends_with("/640"), "nothing is large enough");
        assert_eq!(job(3).source, key(3).url);
    }

    #[test]
    fn serves_the_newest_request_first_and_drops_stale_ones() {
        let mut pending = Pending::default();
        for n in 0..MAX_WAITING + 2 {
            pending.push(job(n));
        }
        pending.push(job(5));
        assert_eq!(pending.waiting.len(), MAX_WAITING, "not added again");

        assert_eq!(next(&mut pending), Some(key(5)));
        assert_eq!(next(&mut pending), Some(key(MAX_WAITING + 1)));
        pending.push(job(5));
        assert!(!pending.waiting.contains(&job(5)), "already loading");
        assert!(!pending.waiting.contains(&job(0)));
        assert!(!pending.waiting.contains(&job(1)));
    }

    #[test]
    fn visible_covers_load_before_the_ones_ahead() {
        let mut pending = Pending::default();
        pending.look_ahead(vec![job(1), job(2), job(3)]);
        pending.push(job(9));
        // Scrolled into view.
        pending.push(job(3));

        let order: Vec<_> = std::iter::from_fn(|| next(&mut pending)).collect();
        assert_eq!(order, [key(3), key(9), key(1), key(2)]);
    }

    #[test]
    fn looking_ahead_again_drops_what_is_far_away() {
        let mut pending = Pending::default();
        pending.push(job(5));
        pending.look_ahead((10..20).map(job).collect());
        pending.look_ahead(vec![job(5), job(19), job(20)]);

        let order: Vec<_> = std::iter::from_fn(|| next(&mut pending)).collect();
        assert_eq!(order, [key(5), key(19), key(20)]);
    }

    #[test]
    fn covers_ahead_leave_room_for_visible_ones() {
        let mut pending = Pending::default();
        pending.look_ahead((0..20).map(job).collect());

        assert_eq!(
            std::iter::from_fn(|| next(&mut pending)).count(),
            PARALLEL_AHEAD
        );
        pending.push(job(30));
        assert_eq!(next(&mut pending), Some(key(30)));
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
        async fn fetch(&self, _url: &str) -> Result<Vec<u8>, String> {
            let running = self.running.fetch_add(1, Ordering::SeqCst) + 1;
            self.most.fetch_max(running, Ordering::SeqCst);
            tokio::time::sleep(Duration::from_millis(10)).await;
            self.running.fetch_sub(1, Ordering::SeqCst);
            Ok(png(8, 8, [9, 9, 9]))
        }
    }

    #[tokio::test]
    async fn fetches_a_few_at_a_time_and_delivers_each_once() {
        const COUNT: usize = 3 * PARALLEL;
        let fetcher = Arc::new(Counting::default());
        let (sender, mut delivered) = mpsc::unbounded_channel();
        let loader = Loader::start(
            &Handle::current(),
            Arc::clone(&fetcher),
            move |key, picture| {
                let _ = sender.send((key, picture.is_some()));
            },
        );

        for n in 0..COUNT {
            loader.request(job(n));
            loader.request(job(n));
        }
        let mut seen = HashSet::new();
        for _ in 0..COUNT {
            let (key, ok) = delivered.recv().await.expect("delivered");
            assert!(ok);
            assert!(seen.insert(key), "delivered twice");
        }

        assert_eq!(fetcher.most.load(Ordering::SeqCst), PARALLEL);
    }

    #[tokio::test]
    async fn plain_http_is_refused() {
        let fetcher = Https::new().expect("client");

        let reason = fetcher
            .fetch("http://127.0.0.1:1/cover.png")
            .await
            .expect_err("refused");
        assert!(!reason.contains("127.0.0.1"), "{reason}");
    }
}
