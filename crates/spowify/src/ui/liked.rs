//! Counts the user's Liked songs by artist, slowly and in memory.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

use slint::{Timer, TimerMode};
use spowify_core::error::Result;
use spowify_core::spotify::{Page, TrackRow};

use super::Ui;
use crate::controller::Request;

/// Lets the pages load first.
const START: Duration = Duration::from_secs(20);
const PAUSE: Duration = Duration::from_secs(1);
/// How long to wait after an error if Spotify doesn't say.
const REST: Duration = Duration::from_secs(120);
/// How many errors to accept before giving up until the next sign-in.
const MAX_ERRORS: u32 = 5;

#[derive(Default)]
pub struct LikedState {
    /// The artist ids of each song, by the song's URI.
    songs: RefCell<HashMap<String, Vec<String>>>,
    /// The length of the list, to notice songs that were added or removed elsewhere.
    total: Cell<Option<u32>>,
    next_offset: Cell<u32>,
    is_complete: Cell<bool>,
    errors: Cell<u32>,
    epoch: Cell<u32>,
    next: Timer,
}

impl LikedState {
    /// Counts an artist's Liked songs. Returns `None` until all of them are known.
    pub fn count_by(&self, artist_id: &str) -> Option<usize> {
        let songs = self.songs.borrow();
        let by_artist = |ids: &&Vec<String>| ids.iter().any(|id| id == artist_id);
        self.is_complete
            .get()
            .then(|| songs.values().filter(by_artist).count())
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
    }
}

impl Ui {
    pub(super) fn count_liked_by_artist(self: &Rc<Self>) {
        self.liked.clear();
        self.load_liked_after(START);
    }

    pub(crate) fn load_liked_after(self: &Rc<Self>, wait: Duration) {
        let ui = Rc::downgrade(self);
        let (offset, epoch) = (self.liked.next_offset.get(), self.liked.epoch.get());
        self.liked.next.start(TimerMode::SingleShot, wait, move || {
            if let Some(ui) = ui.upgrade() {
                ui.send(Request::LikedPage { offset, epoch });
            }
        });
    }

    pub(super) fn liked_page_arrived(self: &Rc<Self>, epoch: u32, page: Result<Page<TrackRow>>) {
        let liked = &self.liked;
        if epoch != liked.epoch.get() {
            return;
        }
        let page = match page {
            Ok(page) => page,
            Err(error) => {
                liked.errors.set(liked.errors.get() + 1);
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
            .extend(page.items.into_iter().map(|row| {
                let artists = row.track.artists.into_iter();
                (row.track.uri, artists.filter_map(|a| a.id).collect())
            }));
        match page.next_offset {
            Some(offset) => {
                liked.next_offset.set(offset);
                self.load_liked_after(PAUSE);
            }
            None => {
                liked.is_complete.set(true);
                self.show_stats();
            }
        }
    }

    /// Updates the counts after the user liked or unliked a song.
    pub(super) fn recount_liked(self: &Rc<Self>, uri: &str, is_liked: bool) {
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
            liked.songs.borrow_mut().remove(uri);
        } else if let Some(track) = self.find_track(uri) {
            let artists = track.artists.into_iter().filter_map(|a| a.id).collect();
            liked.songs.borrow_mut().insert(uri.to_owned(), artists);
        } else {
            liked.start_over();
            self.load_liked_after(PAUSE);
        }
        self.show_stats();
    }
}
