//! Handles the tray for songs, kept in memory.

use std::cell::RefCell;
use std::rc::Rc;

use slint::{ComponentHandle, ModelRc, SharedString};
use spowify_core::error::Result;
use spowify_core::model::Track;

use super::dialogs::FirstSongs;
use super::shared::Shared;
use super::{Place, Ui};
use crate::controller::Request;
use crate::format::songs;
use crate::library::play_tracks;
use crate::links;
use crate::models::Rows;
use crate::{AppWindow, Burrow, DialogKind, SongRow};

pub struct BurrowState {
    dragged: RefCell<Option<Rc<Track>>>,
    pub songs: Rc<Rows<Track, SongRow>>,
}

impl BurrowState {
    pub fn new(shared: &Rc<Shared>) -> Self {
        let shared = Rc::clone(shared);
        Self {
            dragged: RefCell::default(),
            songs: Rc::new(Rows::new(move |track: &Track| {
                shared.song_row(track, String::new())
            })),
        }
    }

    pub fn track(&self, uri: &str) -> Option<Track> {
        let songs = self.songs.items();
        let track = songs.iter().find(|track| track.uri == uri)?;
        Some(Track::clone(track))
    }

    pub fn holds(&self, uri: &str) -> bool {
        self.songs.items().iter().any(|track| track.uri == uri)
    }

    pub fn uris(&self) -> Vec<String> {
        let songs = self.songs.items();
        songs.iter().map(|track| track.uri.clone()).collect()
    }

    fn change(&self, change: impl FnOnce(&mut Vec<Rc<Track>>)) {
        let mut songs = self.songs.items().clone();
        change(&mut songs);
        self.songs.show(songs);
    }
}

impl Ui {
    pub(super) fn connect_burrow(self: &Rc<Self>, window: &AppWindow) {
        let burrow = window.global::<Burrow>();
        burrow.set_songs(ModelRc::from(Rc::clone(&self.burrow.songs)));
        burrow.on_drag(self.on_value(|ui, uri: SharedString| ui.drag_song(&uri)));
        burrow.on_drop(self.on(|ui| {
            let dragged = ui.burrow.dragged.take();
            let mut over = false;
            ui.with_window(|window| {
                let burrow = window.global::<Burrow>();
                over = burrow.get_over();
                burrow.set_dragging(false);
            });
            if let Some(track) = dragged.filter(|_| over) {
                ui.put_in_burrow(track);
            }
        }));
        burrow.on_toggle(self.on_value(|ui, uri: SharedString| {
            if ui.burrow.holds(&uri) {
                ui.take_out_of_burrow(&[uri.into()]);
            } else if let Some(track) = ui.find_track(&uri) {
                ui.put_in_burrow(Rc::new(track));
            }
        }));
        burrow.on_remove(self.on_index(|ui, index| {
            if let Some(track) = ui.burrow.songs.get(index) {
                ui.take_out_of_burrow(std::slice::from_ref(&track.uri));
            }
        }));
        burrow.on_play_all(self.on(|ui| {
            let request = play_tracks(ui.burrow.songs.items().iter().map(|track| &**track));
            match request {
                Some(request) => ui.play(request),
                None => ui.show_error("There's nothing here that can be played."),
            }
        }));
        burrow.on_make_playlist(self.on(|ui| {
            ui.open_dialog(DialogKind::NewPlaylist, FirstSongs::Burrow);
        }));
    }

    fn drag_song(&self, uri: &str) {
        let track = if uri.is_empty() {
            None
        } else {
            self.find_track(uri).map(Rc::new)
        };
        let duplicate = track.is_some() && self.burrow.holds(uri);
        self.with_window(|window| {
            let burrow = window.global::<Burrow>();
            if let Some(track) = &track {
                burrow.set_dragged(self.shared.song_row(track, String::new()));
            }
            burrow.set_dragging(track.is_some());
            burrow.set_duplicate(duplicate);
        });
        self.burrow.dragged.replace(track);
    }

    fn put_in_burrow(&self, track: Rc<Track>) {
        if links::is_song(&track.uri) && !self.burrow.holds(&track.uri) {
            self.burrow.change(|songs| songs.push(track));
            self.show_burrow();
        }
    }

    fn take_out_of_burrow(&self, uris: &[String]) {
        self.burrow
            .change(|songs| songs.retain(|track| !uris.contains(&track.uri)));
        self.show_burrow();
    }

    pub(super) fn show_burrow(&self) {
        let count = u32::try_from(self.burrow.songs.items().len()).unwrap_or(u32::MAX);
        self.with_window(|window| {
            let burrow = window.global::<Burrow>();
            burrow.set_count(songs(count).into());
        });
    }

    pub(super) fn empty_burrow(&self) {
        self.burrow.dragged.take();
        self.burrow.songs.show(Vec::new());
        self.close_burrow();
        self.show_burrow();
    }

    fn close_burrow(&self) {
        self.with_window(|window| window.global::<Burrow>().set_open(false));
    }

    /// Adds the songs to the new playlist made for them.
    pub(super) fn fill_playlist(&self, playlist: String) {
        self.send(Request::Fill {
            playlist,
            uris: self.burrow.uris(),
        });
    }

    pub(super) fn playlist_filled(&self, playlist: String, uris: &[String], result: Result<()>) {
        if let Err(error) = result {
            let message = format!(
                "The playlist was made, but the songs weren't added. {}",
                error.message
            );
            return self.show_error(&message);
        }
        {
            let mut saved = self.shared.saved.borrow_mut();
            for uri in uris {
                saved.set_in_playlist(&playlist, uri, true);
            }
        }
        self.change_playlist(&playlist, |card| {
            card.song_count = u32::try_from(uris.len()).ok();
        });
        self.take_out_of_burrow(uris);
        if self.burrow.songs.items().is_empty() {
            self.close_burrow();
        }
        self.open_page(Place::Playlist(playlist));
    }
}
