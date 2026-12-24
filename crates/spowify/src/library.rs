//! Loads long lists page by page, and builds play requests from them.

use std::rc::Rc;

use spowify_core::error::Result;
use spowify_core::model::Track;
use spowify_core::spotify::{Page, PlayRequest, TrackRow};

/// The most songs to send to Spotify in one play request.
const PLAY_LIMIT: usize = 100;

/// Keeps track of which pages of a list have loaded.
#[derive(Debug)]
pub struct Pager {
    next: Option<u32>,
    loading: bool,
    failed: bool,
    /// Increases on every reset, so that answers to older requests are ignored.
    epoch: u32,
    total: u32,
}

impl Default for Pager {
    fn default() -> Self {
        Self {
            next: Some(0),
            loading: false,
            failed: false,
            epoch: 0,
            total: 0,
        }
    }
}

impl Pager {
    /// Starts a list with its own epoch.
    pub fn starting_at(epoch: u32) -> Self {
        Self {
            epoch,
            ..Self::default()
        }
    }

    /// Makes a list whose items before `offset` are known.
    pub fn continuing(epoch: u32, offset: u32) -> Self {
        Self {
            next: Some(offset),
            ..Self::starting_at(epoch)
        }
    }

    /// Makes a list that has loaded everything.
    pub fn complete(epoch: u32, total: u32) -> Self {
        Self {
            next: None,
            total,
            ..Self::starting_at(epoch)
        }
    }

    /// Ignores the page that is loading and allows a failed one again.
    pub fn interrupt(&mut self, epoch: u32) {
        self.epoch = epoch;
        self.loading = false;
        self.failed = false;
    }

    /// Returns true once the first page has loaded.
    pub fn has_loaded(&self) -> bool {
        self.next != Some(0)
    }

    /// Returns the next offset and epoch to load, if a page can be loaded now.
    pub fn request(&mut self) -> Option<(u32, u32)> {
        if self.loading || self.failed {
            return None;
        }
        let offset = self.next?;
        self.loading = true;
        Some((offset, self.epoch))
    }

    /// Returns the items of a loaded page, or `None` if the list was reset.
    pub fn accept<T>(&mut self, epoch: u32, page: Result<Page<T>>) -> Option<Result<Vec<T>>> {
        if epoch != self.epoch {
            return None;
        }
        self.loading = false;
        Some(match page {
            Ok(page) => {
                self.next = page.next_offset;
                self.total = page.total;
                Ok(page.items)
            }
            Err(error) => {
                self.failed = true;
                Err(error)
            }
        })
    }

    pub fn retry(&mut self) {
        self.failed = false;
    }

    pub fn reset(&mut self) {
        *self = Self {
            epoch: self.epoch + 1,
            ..Self::default()
        };
    }

    /// Returns true if the list hasn't been reset since `epoch`.
    pub fn is_current(&self, epoch: u32) -> bool {
        epoch == self.epoch
    }

    /// Updates the total after songs were added at the end.
    pub fn grew(&mut self, count: u32) {
        self.total += count;
    }

    /// Updates the total and the next offset after an item was added at the start.
    pub fn inserted_at_start(&mut self) {
        self.total += 1;
        self.next = self.next.map(|next| next + 1);
    }

    /// Updates the total and the next offset after loaded songs were removed.
    pub fn shrank(&mut self, count: u32) {
        self.total = self.total.saturating_sub(count);
        self.next = self.next.map(|next| next.saturating_sub(count));
    }

    pub fn is_loading(&self) -> bool {
        self.loading
    }

    pub fn has_failed(&self) -> bool {
        self.failed
    }

    pub fn has_more(&self) -> bool {
        self.next.is_some()
    }

    pub fn total(&self) -> u32 {
        self.total
    }
}

/// Plays songs in order. Returns `None` if none of them can be played.
pub fn play_tracks<'a>(tracks: impl Iterator<Item = &'a Track>) -> Option<PlayRequest> {
    let uris: Vec<_> = tracks
        .filter(|track| track.playable)
        .take(PLAY_LIMIT)
        .map(|track| track.uri.clone())
        .collect();
    (!uris.is_empty()).then_some(PlayRequest::Tracks {
        uris,
        start_index: 0,
    })
}

/// Plays the chosen song and the ones after it. Returns `None` if it can't be played.
pub fn play_from(rows: &[Rc<TrackRow>], index: usize) -> Option<PlayRequest> {
    let chosen = rows.get(index)?;
    if !chosen.track.playable {
        return None;
    }
    play_tracks(rows[index..].iter().map(|row| &row.track))
}

#[cfg(test)]
mod tests {
    use spowify_core::error::{AppError, ErrorKind};

    use super::*;
    use crate::mock::track_row;

    fn page(items: Vec<u32>, next_offset: Option<u32>) -> Result<Page<u32>> {
        Ok(Page {
            items,
            total: 3,
            next_offset,
        })
    }

    #[test]
    fn asks_for_one_page_at_a_time_until_the_last() {
        let mut pager = Pager::default();
        assert_eq!(pager.request(), Some((0, 0)));
        assert_eq!(pager.request(), None);

        let rows = pager.accept(0, page(vec![1, 2], Some(2))).unwrap();
        assert_eq!(rows.unwrap(), [1, 2]);
        assert_eq!(pager.request(), Some((2, 0)));
        pager.accept(0, page(vec![3], None));

        assert_eq!(pager.request(), None);
        assert_eq!(pager.total(), 3);
    }

    #[test]
    fn drops_answers_from_before_a_reset() {
        let mut pager = Pager::default();
        pager.request();
        pager.reset();

        assert!(pager.accept(0, page(vec![1], None)).is_none());
        assert_eq!(pager.request(), Some((0, 1)));
    }

    #[test]
    fn removed_songs_move_the_next_page_up() {
        let mut pager = Pager::default();
        pager.request();
        pager.accept(0, page(vec![1, 2], Some(2)));

        pager.shrank(1);

        assert_eq!(pager.total(), 2);
        assert_eq!(pager.request(), Some((1, 0)));
    }

    #[test]
    fn a_failed_page_waits_for_a_retry() {
        let mut pager = Pager::default();
        pager.request();
        let failed: Result<Page<u32>> = Err(AppError::new(ErrorKind::Network, "offline"));

        assert!(pager.accept(0, failed).unwrap().is_err());
        assert_eq!(pager.request(), None);
        pager.retry();

        assert_eq!(pager.request(), Some((0, 0)));
    }

    #[test]
    fn playing_a_song_queues_the_playable_ones_after_it() {
        let mut rows: Vec<_> = (0..150).map(track_row).collect();
        rows[11].track.playable = false;
        let rows: Vec<_> = rows.into_iter().map(Rc::new).collect();

        let Some(PlayRequest::Tracks { uris, start_index }) = play_from(&rows, 10) else {
            panic!("plays");
        };

        assert_eq!(start_index, 0);
        assert_eq!(uris.len(), 100);
        assert_eq!(uris[0], rows[10].track.uri);
        assert_eq!(uris[1], rows[12].track.uri);
        assert!(play_from(&rows, 11).is_none());
        assert!(play_from(&rows, 150).is_none());
    }
}
