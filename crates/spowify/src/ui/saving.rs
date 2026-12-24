//! Handles Liked songs and the menu for adding songs to playlists.

use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;

use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};
use spowify_core::error::Result;
use spowify_core::spotify::Card;

use super::Ui;
use super::dialogs::FirstSongs;
use crate::backend::Command;
use crate::controller::{Placed, Request};
use crate::links;
use crate::{AppWindow, DialogKind, PlaceRow, Saving};

#[derive(Default)]
pub struct SavingState {
    /// The URI of the song the menu is open for.
    uri: RefCell<String>,
    /// The playlists in the menu, below Liked songs.
    playlists: RefCell<Vec<Rc<Card>>>,
    /// Playlist ids and song URIs with a change in progress.
    busy: RefCell<HashSet<(String, String)>>,
    rows: Rc<VecModel<PlaceRow>>,
}

impl SavingState {
    pub fn clear(&self) {
        self.uri.take();
        self.playlists.take();
        self.busy.take();
        self.rows.clear();
    }
}

impl Ui {
    pub(super) fn connect_saving(self: &Rc<Self>, window: &AppWindow) {
        let saving = window.global::<Saving>();
        saving.set_rows(ModelRc::from(Rc::clone(&self.saving.rows)));
        saving.on_like(self.on_value(|ui, uri: SharedString| {
            ui.run(Command::SetSaved {
                uri: uri.into(),
                saved: true,
            });
        }));
        saving.on_toggle(self.on_value(|ui, uri: SharedString| ui.toggle_saved(uri.into())));
        let ui = Rc::clone(self);
        saving.on_open(move |uri, title| ui.open_save_menu(uri.into(), title));
        saving.on_pick(self.on_index(|ui, index| ui.pick_place(index)));
        saving.on_new_playlist(self.on(|ui| {
            let uri = ui.saving.uri.borrow().clone();
            ui.open_dialog(DialogKind::NewPlaylist, FirstSongs::One(uri));
        }));
    }

    /// Saves an album or follows an artist, or the opposite.
    fn toggle_saved(&self, uri: String) {
        if let Some(saved) = self.shared.saved.borrow().is_liked(&uri) {
            self.run(Command::SetSaved { uri, saved: !saved });
        }
    }

    /// Checks what is saved, once for each item.
    pub(super) fn check_saved<'a>(&self, uris: impl Iterator<Item = &'a str>) {
        if !self.is_signed_in() {
            return;
        }
        let unknown = self.shared.saved.borrow_mut().take_unknown(uris);
        if !unknown.is_empty() {
            self.send(Request::CheckSaved(unknown));
        }
    }

    pub(super) fn saved_checked(&self, uris: Vec<String>, saved: Result<Vec<bool>>) {
        match saved {
            Ok(saved) => {
                let changed: HashSet<String> = uris.iter().cloned().collect();
                {
                    let mut known = self.shared.saved.borrow_mut();
                    for (uri, saved) in uris.into_iter().zip(saved) {
                        known.set_liked(uri, saved);
                    }
                }
                self.refresh_songs(|uri| changed.contains(uri));
                self.show_saved_pages();
            }
            Err(error) => {
                self.shared.saved.borrow_mut().forget_unanswered(&uris);
                self.show_error(&error.message);
            }
        }
    }

    pub(super) fn saved_changed(self: &Rc<Self>, uri: String, saved: bool) {
        if links::is_song(&uri) {
            return self.liked_changed(uri, saved);
        }
        self.shared.saved.borrow_mut().set_liked(uri.clone(), saved);
        self.shelve(&uri, saved);
        self.show_saved_pages();
    }

    /// Updates the save button on the album page and the follow buttons.
    pub(super) fn show_saved_pages(&self) {
        self.show_album_saved();
        self.show_followed();
        self.search.offers.refresh(|_| true);
        self.show_people_followed();
    }

    fn liked_changed(self: &Rc<Self>, uri: String, liked: bool) {
        let before = self.shared.saved.borrow().is_liked(&uri);
        if before != Some(liked)
            && let Some(count) = self.shared.liked_count.get()
        {
            let count = if liked {
                count + 1
            } else {
                count.saturating_sub(1)
            };
            self.show_liked_count(count);
        }
        self.shared.saved.borrow_mut().set_liked(uri.clone(), liked);
        if before != Some(liked) {
            self.liked_songs_changed(&uri, liked);
            self.recount_liked(&uri, liked);
        }
        self.refresh_songs(|other| other == uri);
        self.show_save_menu();
    }

    fn open_save_menu(&self, uri: String, title: SharedString) {
        self.with_window(|window| {
            let saving = window.global::<Saving>();
            saving.set_uri((&uri).into());
            saving.set_in_burrow(self.burrow.holds(&uri));
            saving.set_title(title);
            saving.set_note(SharedString::default());
            saving.set_selected(0);
        });
        *self.saving.uri.borrow_mut() = uri;
        self.load_all_playlists();
        self.show_save_menu();
    }

    fn is_inside(&self, playlist: &str, uri: &str) -> bool {
        self.shared.saved.borrow().is_in_playlist(playlist, uri)
            || (self.songs.playlist_id().as_deref() == Some(playlist) && self.songs.holds(uri))
    }

    /// Updates the save menu, which only ticks playlists known to hold the song.
    pub(super) fn show_save_menu(&self) {
        let uri = self.saving.uri.borrow();
        if uri.is_empty() {
            return;
        }
        let mut playlists = self.library.playlists();
        playlists.retain(|card| card.editable);
        let liked = PlaceRow {
            name: "Liked songs".into(),
            inside: self.shared.saved.borrow().is_liked(&uri) == Some(true),
            busy: false,
        };
        let busy = self.saving.busy.borrow();
        let rows: Vec<_> = std::iter::once(liked)
            .chain(playlists.iter().map(|card| PlaceRow {
                name: (&card.name).into(),
                inside: self.is_inside(&card.id, &uri),
                busy: busy.contains(&(card.id.clone(), uri.clone())),
            }))
            .collect();
        *self.saving.playlists.borrow_mut() = playlists;

        // Updating rows in place keeps the scroll position.
        let shown = &self.saving.rows;
        if shown.row_count() != rows.len() {
            shown.set_vec(rows);
            return;
        }
        for (index, row) in rows.into_iter().enumerate() {
            if shown.row_data(index).as_ref() != Some(&row) {
                shown.set_row_data(index, row);
            }
        }
    }

    fn pick_place(&self, index: i32) {
        let uri = self.saving.uri.borrow().clone();
        self.show_save_note(SharedString::default());
        if index == 0 {
            let saved = self.shared.saved.borrow().is_liked(&uri) != Some(true);
            return self.run(Command::SetSaved { uri, saved });
        }
        let playlist = usize::try_from(index - 1)
            .ok()
            .and_then(|index| Some(self.saving.playlists.borrow().get(index)?.id.clone()));
        if let Some(playlist) = playlist {
            let inside = !self.is_inside(&playlist, &uri);
            self.place(playlist, uri, inside);
        }
    }

    /// Adds a song to a playlist or removes it, unless that is already in progress.
    pub(super) fn place(&self, playlist: String, uri: String, inside: bool) {
        let change = (playlist.clone(), uri.clone());
        if !self.saving.busy.borrow_mut().insert(change) {
            return;
        }
        self.send(Request::Place {
            playlist,
            uri,
            inside,
        });
        self.show_save_menu();
    }

    pub(super) fn placed(&self, playlist: String, uri: String, outcome: Result<Placed>) {
        let change = (playlist, uri);
        self.saving.busy.borrow_mut().remove(&change);
        let (playlist, uri) = change;
        match outcome {
            Ok(outcome) => {
                let inside = outcome != Placed::Removed;
                self.shared
                    .saved
                    .borrow_mut()
                    .set_in_playlist(&playlist, &uri, inside);
                if outcome == Placed::AlreadyThere {
                    self.note_already_there(&playlist);
                } else {
                    self.playlist_songs_changed(&playlist, &uri, inside);
                    self.change_playlist(&playlist, |card| {
                        card.song_count = card.song_count.map(|count| {
                            if inside {
                                count + 1
                            } else {
                                count.saturating_sub(1)
                            }
                        });
                    });
                }
            }
            Err(error) => self.show_error(&error.message),
        }
        self.show_save_menu();
        self.refresh_found_songs();
    }

    fn note_already_there(&self, playlist: &str) {
        if let Some(card) = self.library.playlist(playlist) {
            self.show_save_note(format!("It was already in {}.", card.name).into());
        }
    }

    fn show_save_note(&self, note: SharedString) {
        self.with_window(|window| window.global::<Saving>().set_note(note));
    }

    pub(super) fn show_liked_count(&self, count: u32) {
        self.shared.liked_count.set(Some(count));
        self.library.refresh(|card| card.uri == links::LIKED);
    }
}
