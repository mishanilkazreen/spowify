//! Finds the user's Liked songs by an artist, by loading the whole list slowly into memory.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use slint::{Timer, TimerMode};
use spowify_core::error::{ErrorKind, Result};
use spowify_core::spotify::{Page, TrackRow};

use super::Ui;
use crate::controller::Request;

/// Lets the page that needs the count load first.
const START: Duration = Duration::from_secs(10);
const PAUSE: Duration = Duration::from_secs(3);
/// How long to wait after an error if Spotify doesn't say.
const REST: Duration = Duration::from_secs(120);
/// How many errors to accept before giving up until the next sign-in.
const MAX_ERRORS: u32 = 5;

#[derive(Default)]
pub struct LikedState {
    /// Newest first.
    songs: RefCell<Vec<Rc<TrackRow>>>,
    /// The length of the list, to notice songs that were added or removed elsewhere.
    total: Cell<Option<u32>>,
    next_offset: Cell<u32>,
    is_complete: Cell<bool>,
    /// True once something on show has needed the list.
    is_wanted: Cell<bool>,
    errors: Cell<u32>,
    epoch: Cell<u32>,
    next: Timer,
}

impl LikedState {
    /// Counts an artist's Liked songs. Returns `None` until all of them are known.
    pub fn count_by(&self, artist_id: &str) -> Option<usize> {
        let songs = self.songs.borrow();
        let is_known = self.is_complete.get();
        is_known.then(|| songs.iter().filter(|row| is_by(row, artist_id)).count())
    }

    /// Lists an artist's Liked songs. Returns `None` until all of them are known.
    pub fn songs_by(&self, artist_id: &str) -> Option<Vec<Rc<TrackRow>>> {
        let songs = self.songs.borrow();
        let theirs = songs.iter().filter(|row| is_by(row, artist_id));
        self.is_complete.get().then(|| theirs.cloned().collect())
    }

    fn start_over(&self) {
        self.next.stop();
        self.epoch.set(self.epoch.get() + 1);
        self.songs.borrow_mut().clear();
        self.total.set(None);
        self.next_offset.set(0);
        self.is_complete.set(false);
    }

    pub fn clear(&self) {
        self.start_over();
        self.errors.set(0);
        self.is_wanted.set(false);
    }
}

fn is_by(row: &TrackRow, artist_id: &str) -> bool {
    let mut artists = row.track.artists.iter();
    artists.any(|artist| artist.id.as_deref() == Some(artist_id))
}

impl Ui {
    /// Starts loading the list, unless something has asked for it before.
    pub(super) fn need_liked(&self) {
        if self.is_signed_in() && !self.liked.is_wanted.replace(true) {
            self.load_liked_after(START);
        }
    }

    pub(crate) fn load_liked_after(&self, wait: Duration) {
        self.liked.is_wanted.set(true);
        let ui = self.myself.clone();
        let (offset, epoch) = (self.liked.next_offset.get(), self.liked.epoch.get());
        self.liked.next.start(TimerMode::SingleShot, wait, move || {
            if let Some(ui) = ui.upgrade() {
                ui.send(Request::LikedPage { offset, epoch });
            }
        });
    }

    pub(super) fn liked_page_arrived(&self, epoch: u32, page: Result<Page<TrackRow>>) {
        let liked = &self.liked;
        if epoch != liked.epoch.get() {
            return;
        }
        let page = match page {
            Ok(page) => page,
            Err(error) => {
                liked.errors.set(liked.errors.get() + 1);
                if error.kind == ErrorKind::QuotaExceeded {
                    liked.errors.set(MAX_ERRORS);
                }
                if liked.errors.get() < MAX_ERRORS {
                    let wait = error.retry_after_secs.map_or(REST, Duration::from_secs);
                    self.load_liked_after(wait.max(PAUSE));
                }
                return;
            }
        };
        if liked.total.get().is_some_and(|total| total != page.total) {
            liked.start_over();
            return self.load_liked_after(PAUSE);
        }
        liked.total.set(Some(page.total));
        liked
            .songs
            .borrow_mut()
            .extend(page.items.into_iter().map(Rc::new));
        match page.next_offset {
            Some(offset) => {
                liked.next_offset.set(offset);
                self.load_liked_after(PAUSE);
            }
            None => {
                liked.is_complete.set(true);
                self.show_lead_liked();
                self.show_artist_liked();
            }
        }
    }

    /// Updates the counts after the user liked or unliked a song.
    pub(super) fn recount_liked(&self, uri: &str, is_liked: bool) {
        let liked = &self.liked;
        if !liked.is_complete.get() {
            // The loaded pages no longer fit the list.
            if liked.total.get().is_some() {
                liked.start_over();
                self.load_liked_after(PAUSE);
            }
            return;
        }
        if !is_liked {
            liked.songs.borrow_mut().retain(|row| row.track.uri != uri);
        } else if let Some(track) = self.find_track(uri) {
            let row = TrackRow {
                track,
                added_at: None,
                position: 0,
            };
            liked.songs.borrow_mut().insert(0, Rc::new(row));
        } else {
            liked.start_over();
            self.load_liked_after(PAUSE);
        }
        self.show_lead_liked();
        self.show_artist_liked();
    }
}
