//! Moves songs within the open playlist and removes single copies.
//!
//! Changes show at once and go to Spotify one at a time.

use std::collections::VecDeque;
use std::rc::Rc;

use slint::ComponentHandle;
use spowify_core::error::Result;
use spowify_core::spotify::TrackRow;

use super::Ui;
use super::songs::List;
use crate::backend::SongEdit;
use crate::controller::{Request, Source};
use crate::positions::{move_row, put_back, remove_row};
use crate::{Order, Songs};

/// The changes to a playlist that Spotify hasn't confirmed.
#[derive(Default)]
pub struct Edits {
    waiting: VecDeque<Edit>,
    /// True after a failed change, until the playlist has loaded again.
    pub is_stale: bool,
    /// True if the next page of songs has to wait for the changes.
    pub held_page: bool,
}

struct Edit {
    change: SongEdit,
    undo: Undo,
}

enum Undo {
    /// Moves the row at `now` back in front of row `before`.
    Move { now: usize, before: usize },
    /// Puts a removed row back.
    Remove { index: usize, row: Rc<TrackRow> },
}

impl Edits {
    pub fn is_empty(&self) -> bool {
        self.waiting.is_empty()
    }

    /// Returns true if the next page would start at the wrong song.
    pub fn moves_pages(&self) -> bool {
        let is_removal = |edit: &Edit| matches!(edit.undo, Undo::Remove { .. });
        self.waiting.iter().any(is_removal)
    }
}

impl List {
    /// Checks whether songs of this list can be moved or removed one by one.
    pub fn can_edit(&self) -> bool {
        self.about.editable
            && !self.edits.is_stale
            && self.checking.is_none()
            && self.newer.is_none()
            && self.pages.has_loaded()
    }

    pub fn can_move(&self) -> bool {
        self.can_edit() && self.filter.order == Order::Playlist && !self.filter.needs_everything()
    }

    fn undo_edits(&mut self) {
        while let Some(edit) = self.edits.waiting.pop_back() {
            match edit.undo {
                Undo::Move { now, before } => {
                    move_row(&mut self.all, now, before);
                }
                Undo::Remove { index, row } => {
                    put_back(&mut self.all, index, row);
                    self.pages.inserted_at_start();
                }
            }
        }
    }
}

impl Ui {
    /// Moves a song of the open playlist up or down by one.
    pub(super) fn shift_song(&self, index: usize, by: i32) {
        let to = if by < 0 {
            index.checked_sub(1)
        } else {
            Some(index + 2)
        };
        if let Some(to) = to {
            self.move_song(index, to);
        }
    }

    /// Moves a song of the open playlist in front of another row.
    pub(super) fn move_song(&self, from: usize, to: usize) {
        let now = if to > from { to.saturating_sub(1) } else { to };
        let before = if to > from { from } else { from + 1 };
        let changed = {
            let mut list = self.songs.list.borrow_mut();
            let can_move = list.can_move();
            let change = can_move.then(|| move_row(&mut list.all, from, to));
            change.flatten().map(|change| Edit {
                change: SongEdit::Move(change),
                undo: Undo::Move { now, before },
            })
        };
        let Some(edit) = changed else { return };
        self.songs.show();
        self.with_window(|window| {
            let row = i32::try_from(now).unwrap_or(-1);
            window.global::<Songs>().set_shown_row(row);
        });
        self.edit_songs(edit);
    }

    /// Removes one copy of a song from the open playlist.
    pub(super) fn remove_song(&self, index: i32) {
        let Some(row) = self.songs.rows.get(index) else {
            return;
        };
        let edit = {
            let mut list = self.songs.list.borrow_mut();
            let place = list.all.iter().position(|other| Rc::ptr_eq(other, &row));
            let Some(place) = place.filter(|_| list.can_edit()) else {
                return;
            };
            let copies = {
                let copies = list.all.iter().filter(|r| r.track.uri == row.track.uri);
                let copies = u32::try_from(copies.count()).ok();
                copies.filter(|_| !list.pages.has_more())
            };
            if list.pages.is_loading() {
                list.pages.interrupt(self.songs.next_epoch());
                list.edits.held_page = true;
            }
            list.pages.shrank(1);
            remove_row(&mut list.all, place).map(|removed| Edit {
                change: SongEdit::Remove {
                    uri: removed.track.uri.clone(),
                    position: removed.position,
                    copies,
                },
                undo: Undo::Remove {
                    index: place,
                    row: removed,
                },
            })
        };
        if let Some(edit) = edit {
            self.songs.show();
            self.edit_songs(edit);
        }
    }

    fn edit_songs(&self, edit: Edit) {
        let Some(playlist) = self.songs.playlist_id() else {
            return;
        };
        let mut list = self.songs.list.borrow_mut();
        if list.edits.is_empty() {
            self.send(Request::EditSongs {
                playlist,
                edit: edit.change.clone(),
            });
        }
        list.edits.waiting.push_back(edit);
        drop(list);
        self.show_songs_page();
    }

    pub(super) fn songs_edited(&self, playlist: String, result: Result<u32>) {
        let source = Source::Playlist(playlist.clone());
        let mut removed = None;
        let mut failed = false;
        let mut moved_back = false;
        self.change_list(&source, |list| match &result {
            Ok(_) => {
                if let Some(edit) = list.edits.waiting.pop_front()
                    && let Undo::Remove { row, .. } = edit.undo
                {
                    removed = Some((row, list.holds(&edit.change)));
                }
                if let Some(next) = list.edits.waiting.front() {
                    self.send(Request::EditSongs {
                        playlist: playlist.clone(),
                        edit: next.change.clone(),
                    });
                }
            }
            Err(_) => {
                failed = !list.edits.is_empty();
                let first = list.edits.waiting.front();
                moved_back = first.is_some_and(|edit| matches!(edit.undo, Undo::Move { .. }));
                list.undo_edits();
                list.edits.is_stale = true;
            }
        });
        if let Some((row, holds_more)) = removed {
            self.copy_removed(&playlist, &row.track.uri, holds_more);
        }
        if let Err(error) = &result {
            // A failed removal may still have changed the playlist.
            let ending = if moved_back {
                " The change was undone."
            } else {
                ""
            };
            self.show_error(&format!("{}{ending}", error.message));
        }
        if self.songs.source().as_ref() != Some(&source) {
            return;
        }
        // Copies that had to be added again may be somewhere else now.
        let has_moved = result.is_ok_and(|added_again| added_again > 0);
        if failed || has_moved {
            self.check_songs();
        }
        let held_page = {
            let mut list = self.songs.list.borrow_mut();
            list.edits.is_empty() && std::mem::take(&mut list.edits.held_page)
        };
        if held_page {
            self.load_songs();
        }
        self.show_songs_page();
    }

    fn copy_removed(&self, playlist: &str, uri: &str, holds_more: bool) {
        if !holds_more {
            let mut saved = self.shared.saved.borrow_mut();
            saved.set_in_playlist(playlist, uri, false);
        }
        self.change_playlist(playlist, |card| {
            card.song_count = card.song_count.map(|count| count.saturating_sub(1));
        });
    }
}

impl List {
    /// Returns true if another copy of an edited song is loaded.
    fn holds(&self, change: &SongEdit) -> bool {
        let SongEdit::Remove { uri, .. } = change else {
            return false;
        };
        self.all.iter().any(|row| row.track.uri == *uri)
    }
}
