//! Handles the dialogs for playlists.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use slint::{ComponentHandle, ModelRc, SharedString};
use spowify_core::error::Result;
use spowify_core::model::Track;
use spowify_core::spotify::Card;

use super::shared::Shared;
use super::{Place, Ui};
use crate::controller::Request;
use crate::format::clock;
use crate::models::Rows;
use crate::{AppWindow, DialogKind, Dialogs, Saved, SongRow};

/// What to put in a new playlist once it exists.
#[derive(Default)]
pub enum FirstSongs {
    #[default]
    Nothing,
    /// Holds the song's URI.
    One(String),
    Burrow,
}

pub struct DialogState {
    first_songs: RefCell<FirstSongs>,
    /// Increases with every search, so that older results are ignored.
    search: Cell<u32>,
    /// The id of the playlist that songs are added to.
    pub playlist: Rc<RefCell<String>>,
    pub found: Rc<Rows<Track, SongRow>>,
}

impl DialogState {
    pub fn new(shared: &Rc<Shared>) -> Self {
        let shared = Rc::clone(shared);
        let playlist: Rc<RefCell<String>> = Rc::default();
        let target = Rc::clone(&playlist);
        Self {
            first_songs: RefCell::default(),
            search: Cell::new(0),
            playlist,
            found: Rc::new(Rows::new(move |track: &Track| {
                let inside = shared
                    .saved
                    .borrow()
                    .is_in_playlist(&target.borrow(), &track.uri);
                SongRow {
                    saved: if inside { Saved::Yes } else { Saved::No },
                    ..shared.song_row(track, clock(track.duration_ms))
                }
            })),
        }
    }
}

impl DialogState {
    fn is_inside(&self, shared: &Shared, uri: &str) -> bool {
        let playlist = self.playlist.borrow();
        shared.saved.borrow().is_in_playlist(&playlist, uri)
    }
}

impl Ui {
    pub(super) fn connect_dialogs(self: &Rc<Self>, window: &AppWindow) {
        let dialogs = window.global::<Dialogs>();
        dialogs.set_found(ModelRc::from(Rc::clone(&self.dialogs.found)));
        dialogs.on_open(self.on_value(|ui, kind: DialogKind| {
            ui.open_dialog(kind, FirstSongs::Nothing);
        }));
        let ui = Rc::clone(self);
        dialogs.on_submit(move |name, description| ui.submit_playlist(name, description));
        dialogs.on_search(self.on_value(|ui, text: SharedString| ui.find_songs(text)));
        dialogs.on_add(self.on_index(|ui, index| {
            if let Some(track) = ui.dialogs.found.get(index) {
                let playlist = ui.dialogs.playlist.borrow().clone();
                let is_duplicate = ui.dialogs.is_inside(&ui.shared, &track.uri);
                ui.send_place(playlist, track.uri.clone(), true, is_duplicate);
            }
        }));
        dialogs.on_remove(self.on(|ui| {
            ui.with_window(|window| window.global::<Dialogs>().set_busy(true));
            let playlist = ui.dialogs.playlist.borrow().clone();
            ui.send(Request::RemovePlaylist(playlist));
        }));
        dialogs.on_closed(self.on(|ui| ui.picture.clear()));
    }

    /// Opens a dialog about the open playlist.
    pub(super) fn open_dialog(&self, kind: DialogKind, first_songs: FirstSongs) {
        let playlist = self.songs.playlist_id().unwrap_or_default();
        let (name, description) = match kind {
            DialogKind::Details => self.songs.details(),
            _ => Default::default(),
        };
        self.open_playlist_dialog(kind, &playlist, &name, &description);
        *self.dialogs.first_songs.borrow_mut() = first_songs;
    }

    pub(super) fn open_playlist_dialog(
        &self,
        kind: DialogKind,
        playlist: &str,
        name: &str,
        description: &str,
    ) {
        self.dialogs.first_songs.take();
        *self.dialogs.playlist.borrow_mut() = playlist.to_owned();
        self.dialogs.search.set(self.dialogs.search.get() + 1);
        self.dialogs.found.show(Vec::new());
        self.with_window(|window| {
            let dialogs = window.global::<Dialogs>();
            dialogs.set_kind(kind);
            dialogs.set_name(name.into());
            dialogs.set_description(description.into());
            dialogs.set_error(SharedString::default());
            dialogs.set_found_note(SharedString::default());
            dialogs.set_busy(false);
            dialogs.set_opened(dialogs.get_opened() + 1);
        });
    }

    fn submit_playlist(&self, name: SharedString, description: SharedString) {
        self.with_window(|window| {
            let dialogs = window.global::<Dialogs>();
            dialogs.set_busy(true);
            dialogs.set_error(SharedString::default());
            let (name, description) = (name.into(), description.into());
            self.send(match dialogs.get_kind() {
                DialogKind::Details => Request::UpdatePlaylist {
                    playlist: self.dialogs.playlist.borrow().clone(),
                    name,
                    description,
                },
                _ => Request::CreatePlaylist { name, description },
            });
        });
    }

    /// Closes the dialog, or shows the error in it.
    pub(super) fn dialog_ended(&self, error: Option<&str>) {
        self.with_window(|window| {
            let dialogs = window.global::<Dialogs>();
            dialogs.set_busy(false);
            match error {
                Some(message) => dialogs.set_error(message.into()),
                None => dialogs.set_finished(dialogs.get_finished() + 1),
            }
        });
    }

    pub(super) fn playlist_created(&self, card: Result<Card>) {
        let card = match card {
            Ok(card) => card,
            Err(error) => return self.dialog_ended(Some(&error.message)),
        };
        self.dialog_ended(None);
        let id = card.id.clone();
        self.add_playlist(card);
        match self.dialogs.first_songs.take() {
            FirstSongs::Nothing => self.open_page(Place::Playlist(id)),
            FirstSongs::One(uri) => self.send_place(id, uri, true, false),
            FirstSongs::Burrow => self.fill_playlist(id),
        }
    }

    pub(super) fn playlist_updated(
        &self,
        id: &str,
        name: &str,
        description: &str,
        result: Result<()>,
    ) {
        if let Err(error) = result {
            return self.dialog_ended(Some(&error.message));
        }
        self.dialog_ended(None);
        self.change_playlist(id, |card| {
            card.name = name.trim().to_owned();
            if let Some(about) = &mut card.playlist {
                about.description = description.to_owned();
            }
        });
        self.rename_opened_playlist(id, name.trim(), description);
    }

    fn find_songs(&self, text: SharedString) {
        if text.trim().is_empty() {
            return;
        }
        let epoch = self.dialogs.search.get() + 1;
        self.dialogs.search.set(epoch);
        self.show_search_state(true, "Searching...");
        self.send(Request::FindSongs {
            text: text.into(),
            epoch,
        });
    }

    pub(super) fn songs_found(&self, epoch: u32, songs: Result<Vec<Track>>) {
        if epoch != self.dialogs.search.get() {
            return;
        }
        match songs {
            Ok(songs) => {
                let note = if songs.is_empty() {
                    "No songs found."
                } else {
                    ""
                };
                self.note_songs_already_there(&songs);
                self.dialogs
                    .found
                    .show(songs.into_iter().map(Rc::new).collect());
                self.show_search_state(false, note);
            }
            Err(error) => {
                self.show_search_state(false, "");
                self.dialog_ended(Some(&error.message));
            }
        }
    }

    /// Marks search results that are already in the playlist.
    fn note_songs_already_there(&self, songs: &[Track]) {
        let playlist = self.dialogs.playlist.borrow();
        if self.songs.playlist_id().as_deref() != Some(playlist.as_str()) {
            return;
        }
        let mut saved = self.shared.saved.borrow_mut();
        for song in songs.iter().filter(|song| self.songs.holds(&song.uri)) {
            saved.set_in_playlist(&playlist, &song.uri, true);
        }
    }

    fn show_search_state(&self, busy: bool, note: &str) {
        self.with_window(|window| {
            let dialogs = window.global::<Dialogs>();
            dialogs.set_busy(busy);
            dialogs.set_found_note(note.into());
            dialogs.set_error(SharedString::default());
        });
    }

    pub(super) fn refresh_found_songs(&self) {
        self.dialogs.found.refresh(|_| true);
    }
}
