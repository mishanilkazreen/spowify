//! Paging through long lists, and choosing what a song in one of them plays.

use undertone_core::error::Result;
use undertone_core::spotify::{Page, PlayRequest, TrackRow};

/// The most songs handed to Spotify in one request.
const PLAY_LIMIT: usize = 100;

/// Where loading a list has got to. The rows themselves live in the list's model.
#[derive(Debug)]
pub struct Pager {
    next: Option<u32>,
    loading: bool,
    failed: bool,
    /// Goes up on every reset, so that answers to older requests are dropped.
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
    /// The offset and epoch to ask for, unless a page is on its way, the last one
    /// failed or there are no more.
    pub fn request(&mut self) -> Option<(u32, u32)> {
        if self.loading || self.failed {
            return None;
        }
        let offset = self.next?;
        self.loading = true;
        Some((offset, self.epoch))
    }

    /// The new rows, or `None` for an answer from before a reset.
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

/// Plays the chosen song and the ones after it. `None` if it can't be played.
pub fn play_from(rows: &[TrackRow], index: usize) -> Option<PlayRequest> {
    let chosen = rows.get(index)?;
    if !chosen.track.playable {
        return None;
    }
    let uris = rows[index..]
        .iter()
        .filter(|row| row.track.playable)
        .take(PLAY_LIMIT)
        .map(|row| row.track.uri.clone())
        .collect();
    Some(PlayRequest::Tracks {
        uris,
        start_index: 0,
    })
}

#[cfg(test)]
mod tests {
    use undertone_core::error::{AppError, ErrorKind};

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
