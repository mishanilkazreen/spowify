//! Handles Liked songs and the popup for adding songs to playlists.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::Duration;

use slint::{ComponentHandle, ModelRc, SharedString, Timer, TimerMode};
use spowify_core::error::{ErrorKind, Result};
use spowify_core::spotify::Card;

use super::Ui;
use super::dialogs::FirstSongs;
use super::shared::Shared;
use super::toast::Duplicate;
use crate::backend::Command;
use crate::controller::{Placed, Request};
use crate::filters::matches;
use crate::links;
use crate::models::Rows;
use crate::{AppWindow, DialogKind, PlaceRow, Saving};

/// How long to collect items, so that one request checks them all.
const BATCH: Duration = Duration::from_millis(100);
/// How long to wait after a limit if Spotify doesn't say.
const REST: Duration = Duration::from_secs(60);

/// Liked songs or a playlist in the save popup.
#[derive(PartialEq)]
pub struct Spot {
    pub card: Rc<Card>,
    inside: bool,
    /// True while a change is in progress.
    busy: bool,
}

pub struct SavingState {
    /// The URI of the song the popup is open for.
    uri: RefCell<String>,
    text: RefCell<String>,
    /// The ticks the user changed, by the URI of Liked songs or the playlist.
    changes: RefCell<HashMap<String, bool>>,
    /// Playlist ids and song URIs with a change in progress.
    busy: RefCell<HashSet<(String, String)>>,
    /// URIs that wait to be checked.
    unchecked: RefCell<Vec<String>>,
    check: Timer,
    pub rows: Rc<Rows<Spot, PlaceRow>>,
}

impl SavingState {
    pub fn new(shared: &Rc<Shared>) -> Self {
        let shared = Rc::clone(shared);
        Self {
            uri: RefCell::default(),
            text: RefCell::default(),
            changes: RefCell::default(),
            busy: RefCell::default(),
            unchecked: RefCell::default(),
            check: Timer::default(),
            rows: Rc::new(Rows::new(move |spot: &Spot| PlaceRow {
                name: (&spot.card.name).into(),
                cover: shared.card_art(&spot.card, |sizes| sizes.row).image,
                is_liked_songs: spot.card.uri == links::LIKED,
                inside: spot.inside,
                busy: spot.busy,
            })),
        }
    }

    pub fn clear(&self) {
        self.uri.take();
        self.changes.take();
        self.busy.take();
        self.unchecked.take();
        self.check.stop();
        self.rows.show(Vec::new());
    }
}

impl Ui {
    pub(super) fn connect_saving(self: &Rc<Self>, window: &AppWindow) {
        let saving = window.global::<Saving>();
        saving.set_rows(ModelRc::from(Rc::clone(&self.saving.rows)));
        saving.on_like(self.on_value(|ui, uri: SharedString| ui.set_saved(uri.into(), true)));
        saving.on_toggle(self.on_value(|ui, uri: SharedString| ui.toggle_saved(uri.into())));
        let ui = Rc::clone(self);
        saving.on_open(move |uri, title| ui.open_save_menu(uri.into(), title));
        saving.on_pick(self.on_index(|ui, index| ui.pick_place(index)));
        saving.on_search(self.on_value(|ui, text: SharedString| {
            ui.saving.text.replace(text.into());
            ui.show_save_menu();
            ui.with_window(|window| window.global::<Saving>().set_selected(0));
        }));
        saving.on_done(self.on(|ui| ui.apply_ticks()));
        saving.on_new_playlist(self.on(|ui| {
            let uri = ui.saving.uri.borrow().clone();
            ui.open_dialog(DialogKind::NewPlaylist, FirstSongs::One(uri));
        }));
    }

    pub(super) fn set_saved(&self, uri: String, saved: bool) {
        self.run(Command::SetSaved { uri, saved });
    }

    /// Saves an album or follows an artist, or the opposite.
    pub(super) fn toggle_saved(&self, uri: String) {
        if let Some(saved) = self.shared.saved.borrow().is_liked(&uri) {
            self.set_saved(uri, !saved);
        }
    }

    /// Checks what is saved, once for each item.
    pub(crate) fn check_saved<'a>(&self, uris: impl Iterator<Item = &'a str>) {
        if !self.is_signed_in() {
            return;
        }
        let unknown = self.shared.saved.borrow_mut().take_unknown(uris);
        if !unknown.is_empty() {
            self.saving.unchecked.borrow_mut().extend(unknown);
            if !self.saving.check.running() {
                self.check_after(BATCH);
            }
        }
    }

    fn check_after(&self, wait: Duration) {
        let ui = self.myself.clone();
        self.saving
            .check
            .start(TimerMode::SingleShot, wait, move || {
                if let Some(ui) = ui.upgrade() {
                    ui.saving.check.stop();
                    ui.send(Request::CheckSaved(ui.saving.unchecked.take()));
                }
            });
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
            // The URIs stay marked, so that they aren't asked about again during the limit.
            Err(error) if error.kind == ErrorKind::RateLimited => {
                self.saving.unchecked.borrow_mut().extend(uris);
                let wait = error.retry_after_secs.map_or(REST, Duration::from_secs);
                self.check_after(wait);
            }
            Err(error) if error.kind == ErrorKind::QuotaExceeded => {}
            Err(_) => self.shared.saved.borrow_mut().forget_unanswered(&uris),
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

    pub(super) fn open_save_menu(&self, uri: String, title: SharedString) {
        *self.saving.uri.borrow_mut() = uri;
        self.saving.text.take();
        self.saving.changes.take();
        self.load_all_playlists();
        self.show_save_menu();
        self.with_window(|window| {
            let saving = window.global::<Saving>();
            saving.set_title(title);
            saving.set_selected(0);
            saving.set_opened(saving.get_opened() + 1);
        });
    }

    fn is_inside(&self, playlist: &str, uri: &str) -> bool {
        self.shared.saved.borrow().is_in_playlist(playlist, uri)
            || (self.songs.playlist_id().as_deref() == Some(playlist) && self.songs.holds(uri))
    }

    /// Returns whether Liked songs or a playlist is known to hold a song.
    fn is_ticked(&self, card: &Card, uri: &str) -> bool {
        if card.uri == links::LIKED {
            return self.shared.saved.borrow().is_liked(uri) == Some(true);
        }
        self.is_inside(&card.id, uri)
    }

    /// Updates the save popup, which only ticks playlists known to hold the song.
    pub(super) fn show_save_menu(&self) {
        let uri = self.saving.uri.borrow();
        if uri.is_empty() {
            return;
        }
        let text = self.saving.text.borrow();
        let busy = self.saving.busy.borrow();
        let changes = self.saving.changes.borrow();
        let playlists = self.library.playlists();
        let rows = std::iter::once(self.library.liked_songs())
            .chain(playlists.into_iter().filter(|card| card.editable))
            .filter(|card| matches(&card.name, &text))
            .map(|card| {
                let changed = changes.get(&card.uri).copied();
                Rc::new(Spot {
                    inside: changed.unwrap_or_else(|| self.is_ticked(&card, &uri)),
                    busy: busy.contains(&(card.id.clone(), uri.clone())),
                    card,
                })
            });
        self.saving.rows.update(rows.collect());
        self.with_window(|window| {
            let saving = window.global::<Saving>();
            saving.set_has_changes(!changes.is_empty());
        });
    }

    fn pick_place(&self, index: i32) {
        let Some(spot) = self.saving.rows.get(index) else {
            return;
        };
        let uri = self.saving.uri.borrow().clone();
        let inside = !spot.inside;
        {
            let mut changes = self.saving.changes.borrow_mut();
            if inside == self.is_ticked(&spot.card, &uri) {
                changes.remove(&spot.card.uri);
            } else {
                changes.insert(spot.card.uri.clone(), inside);
            }
        }
        self.show_save_menu();
    }

    /// Sends the changed ticks of the popup.
    fn apply_ticks(&self) {
        let uri = self.saving.uri.borrow().clone();
        for (place, inside) in self.saving.changes.take() {
            match place.strip_prefix("spotify:playlist:") {
                Some(playlist) => self.send_place(playlist.to_owned(), uri.clone(), inside, false),
                None => self.set_saved(uri.clone(), inside),
            }
        }
    }

    /// Adds a song that a playlist already has.
    pub(super) fn place_again(&self, playlist: String, uri: String) {
        self.send_place(playlist, uri, true, true);
    }

    /// Adds a song to a playlist or removes it, unless that is already in progress.
    ///
    /// Without `anyway`, a song that is already there isn't added again.
    pub(super) fn send_place(&self, playlist: String, uri: String, inside: bool, anyway: bool) {
        let change = (playlist.clone(), uri.clone());
        if !self.saving.busy.borrow_mut().insert(change) {
            return;
        }
        self.send(Request::Place {
            playlist,
            uri,
            inside,
            anyway,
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
                self.say_placed(&playlist, &uri, outcome);
                if outcome != Placed::AlreadyThere {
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
            Err(error) => self.report(&error),
        }
        self.show_save_menu();
        self.refresh_found_songs();
    }

    fn say_placed(&self, playlist: &str, uri: &str, outcome: Placed) {
        let Some(card) = self.library.playlist(playlist) else {
            return;
        };
        let name = &card.name;
        match outcome {
            Placed::Added => self.toast(&format!("Added to {name}")),
            Placed::Removed => self.toast(&format!("Removed from {name}")),
            Placed::AlreadyThere => {
                let song = self.find_track(uri);
                let song = song.map_or_else(|| "This song".to_owned(), |track| track.name);
                self.offer_duplicate(
                    &format!("{song} is already in {name}"),
                    Duplicate {
                        playlist: playlist.to_owned(),
                        uri: uri.to_owned(),
                    },
                );
            }
        }
    }

    pub(super) fn show_liked_count(&self, count: u32) {
        self.shared.liked_count.set(Some(count));
        self.library.refresh(|card| card.uri == links::LIKED);
    }
}
