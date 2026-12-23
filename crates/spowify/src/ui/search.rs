//! Handles the search field at the top and the results page.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use slint::{ComponentHandle, Image, ModelRc, SharedString, TimerMode};
use spowify_core::error::Result;
use spowify_core::model::Track;
use spowify_core::spotify::{Card, SearchResults};

use super::shared::{Shared, Sizes, artists};
use super::{Place, Ui};
use crate::controller::Request;
use crate::covers::Shape;
use crate::format::clock;
use crate::models::Rows;
use crate::{AppWindow, CardRow, Search, SongRow};

/// How long to wait after the last key before searching.
const TYPING_PAUSE: Duration = Duration::from_millis(300);

#[derive(Debug, Clone, PartialEq)]
enum Best {
    Song(Rc<Track>),
    Card(Rc<Card>),
}

pub struct SearchState {
    /// The text that was last searched for.
    text: RefCell<String>,
    /// Increases with every change to the text, so that older results are ignored.
    epoch: Cell<u32>,
    typing: slint::Timer,
    loading: Cell<bool>,
    failed: Cell<bool>,
    /// True if the results on show are for `text`.
    loaded: Cell<bool>,
    best: RefCell<Option<Best>>,
    pub songs: Rc<Rows<Track, SongRow>>,
    artists: Rc<Rows<Card, CardRow>>,
    albums: Rc<Rows<Card, CardRow>>,
    playlists: Rc<Rows<Card, CardRow>>,
}

impl SearchState {
    pub fn new(shared: &Rc<Shared>) -> Self {
        let cards = || {
            let shared = Rc::clone(shared);
            Rc::new(Rows::new(move |card: &Card| {
                shared.card_row(card, |sizes| sizes.card)
            }))
        };
        let songs = Rc::clone(shared);
        Self {
            text: RefCell::default(),
            epoch: Cell::new(0),
            typing: slint::Timer::default(),
            loading: Cell::new(false),
            failed: Cell::new(false),
            loaded: Cell::new(false),
            best: RefCell::default(),
            songs: Rc::new(Rows::new(move |track: &Track| {
                songs.song_row(track, clock(track.duration_ms))
            })),
            artists: cards(),
            albums: cards(),
            playlists: cards(),
        }
    }

    fn cards(&self) -> [&Rc<Rows<Card, CardRow>>; 3] {
        [&self.artists, &self.albums, &self.playlists]
    }

    pub fn track(&self, uri: &str) -> Option<Track> {
        let songs = self.songs.items();
        let track = songs.iter().find(|track| track.uri == uri)?;
        Some(Track::clone(track))
    }

    pub fn card(&self, uri: &str) -> Option<Rc<Card>> {
        self.cards().into_iter().find_map(|rows| {
            let cards = rows.items();
            cards.iter().find(|card| card.uri == uri).cloned()
        })
    }

    pub fn refresh_cards(&self, matches: impl Fn(&Card) -> bool + Copy) {
        for rows in self.cards() {
            rows.refresh(matches);
        }
    }

    /// Cancels the search that would start after a pause in typing.
    pub fn stop_typing(&self) {
        self.typing.stop();
    }

    /// Ignores the results that are still on their way.
    fn drop_pending(&self) {
        self.epoch.set(self.epoch.get() + 1);
        self.loading.set(false);
    }

    fn show(&self, results: SearchResults) {
        fn shared<T>(items: Vec<T>) -> Vec<Rc<T>> {
            items.into_iter().map(Rc::new).collect()
        }
        self.songs.show(shared(results.tracks));
        self.artists.show(shared(results.artists));
        self.albums.show(shared(results.albums));
        self.playlists.show(shared(results.playlists));
        *self.best.borrow_mut() = best_match(
            &self.text.borrow(),
            &self.songs.items(),
            &self.cards().map(|rows| rows.items().clone()),
        );
    }

    pub fn clear(&self) {
        self.typing.stop();
        self.drop_pending();
        self.text.take();
        self.loaded.set(false);
        self.failed.set(false);
        self.show(SearchResults::default());
    }
}

/// Picks the result with exactly the searched name, or else the first one. Songs come first in
/// that case.
fn best_match(text: &str, songs: &[Rc<Track>], cards: &[Vec<Rc<Card>>]) -> Option<Best> {
    let wanted = text.to_lowercase();
    let cards = || cards.iter().flatten();
    let same = |name: &str| name.to_lowercase() == wanted;
    let named_card = cards().find(|card| same(&card.name));
    let named_song = songs.iter().find(|song| same(&song.name) && song.playable);
    let any_song = || songs.iter().find(|song| song.playable);

    let card = |card: &Rc<Card>| Best::Card(Rc::clone(card));
    let song = |song: &Rc<Track>| Best::Song(Rc::clone(song));
    named_card
        .map(card)
        .or_else(|| named_song.or_else(any_song).map(song))
        .or_else(|| cards().next().map(card))
}

impl Ui {
    pub(super) fn connect_search(self: &Rc<Self>, window: &AppWindow) {
        let search = window.global::<Search>();
        search.set_songs(ModelRc::from(Rc::clone(&self.search.songs)));
        search.set_artists(ModelRc::from(Rc::clone(&self.search.artists)));
        search.set_albums(ModelRc::from(Rc::clone(&self.search.albums)));
        search.set_playlists(ModelRc::from(Rc::clone(&self.search.playlists)));
        let ui = Rc::downgrade(self);
        search.on_edited(move |text| {
            let Some(strong) = ui.upgrade() else { return };
            strong.search_edited(&text);
            if text.trim().is_empty() {
                return;
            }
            let ui = ui.clone();
            strong
                .search
                .typing
                .start(TimerMode::SingleShot, TYPING_PAUSE, move || {
                    if let Some(ui) = ui.upgrade() {
                        ui.open_search(text.trim());
                    }
                });
        });
        search.on_accepted(self.on_value(|ui, text: SharedString| ui.search_accepted(text.trim())));
        search.on_open_best(self.on(|ui| ui.open_best()));
        search.on_play(self.on_index(|ui, index| {
            if let Some(track) = ui.search.songs.get(index) {
                ui.play_in_album(&track, None);
            }
        }));
        search.on_retry(self.on(|ui| ui.find()));
    }

    fn search_edited(&self, text: &str) {
        self.search.typing.stop();
        self.search.drop_pending();
        if text.trim().is_empty() && self.is_searching() {
            self.open_search("");
        }
        self.show_search_page();
    }

    fn is_searching(&self) -> bool {
        matches!(self.places.borrow().current(), Place::Search(_))
    }

    /// Opens the results for a text. While typing, only the last text goes into the history.
    fn open_search(&self, text: &str) {
        let place = Place::Search(text.to_owned());
        if self.is_searching() {
            self.places.borrow_mut().replace(place);
            self.show_place();
        } else {
            self.open_page(place);
        }
    }

    /// Opens the best result if it is on show. Otherwise shows the results first.
    fn search_accepted(&self, text: &str) {
        if text.is_empty() {
            return;
        }
        self.search.typing.stop();
        let on_show = *self.places.borrow().current() == Place::Search(text.to_owned());
        if on_show && self.search.loaded.get() {
            self.open_best();
        } else {
            self.open_search(text);
        }
    }

    fn open_best(&self) {
        let best = self.search.best.borrow().clone();
        match best {
            Some(Best::Song(track)) => self.play_in_album(&track, None),
            Some(Best::Card(card)) => self.open_item(&card.uri),
            None => {}
        }
    }

    /// Shows the results for a text, and loads them if they aren't on show already.
    pub(super) fn show_search(&self, text: String) {
        self.with_window(|window| {
            let search = window.global::<Search>();
            // Setting the text while the user types would remove a space at the end.
            if search.get_text().trim() != text {
                search.set_text((&text).into());
            }
        });
        let same = *self.search.text.borrow() == text;
        if text.is_empty() {
            self.search.clear();
        } else if !same || !(self.search.loaded.get() || self.search.loading.get()) {
            *self.search.text.borrow_mut() = text;
            self.find();
        }
        self.show_search_page();
    }

    fn find(&self) {
        self.search.drop_pending();
        self.search.loaded.set(false);
        self.search.failed.set(false);
        let text = self.search.text.borrow().clone();
        if self.is_signed_in() && !text.is_empty() {
            self.search.loading.set(true);
            self.send(Request::Search {
                text,
                epoch: self.search.epoch.get(),
            });
        }
        self.show_search_page();
    }

    pub(super) fn search_arrived(&self, epoch: u32, results: Result<Box<SearchResults>>) {
        if epoch != self.search.epoch.get() {
            return;
        }
        self.search.loading.set(false);
        match results {
            Ok(results) => {
                self.check_saved(results.tracks.iter().map(|track| track.uri.as_str()));
                self.search.loaded.set(true);
                self.search.show(*results);
            }
            Err(error) => {
                self.search.failed.set(true);
                self.search.show(SearchResults::default());
                self.show_error(&error.message);
            }
        }
        self.show_search_page();
    }

    fn show_search_page(&self) {
        let state = &self.search;
        let text = state.text.borrow();
        let empty = state.best.borrow().is_none();
        let note = if !self.is_signed_in() {
            "Sign in to search.".into()
        } else if text.is_empty() {
            "Search for songs, artists, albums and playlists.".into()
        } else if state.loading.get() && empty {
            "Searching...".into()
        } else if state.loaded.get() && empty {
            format!("Nothing on Spotify matches \"{text}\".")
        } else {
            String::new()
        };
        self.with_window(|window| {
            let search = window.global::<Search>();
            search.set_note(note.into());
            search.set_failed(state.failed.get());
        });
        self.show_best();
    }

    pub(super) fn show_best(&self) {
        let best = self.search.best.borrow();
        let side = |sizes: &Sizes| sizes.portrait;
        let (name, detail, cover) = match &*best {
            Some(Best::Song(track)) => (
                track.name.as_str(),
                format!("Song \u{b7} {}", artists(track)),
                self.shared
                    .art(
                        track.image_url.as_deref(),
                        &track.image_sizes,
                        side,
                        Shape::Whole,
                    )
                    .image,
            ),
            Some(Best::Card(card)) => (
                card.name.as_str(),
                self.shared.card_detail(card),
                self.shared.card_art(card, side).image,
            ),
            None => ("", String::new(), Image::default()),
        };
        self.with_window(|window| {
            let search = window.global::<Search>();
            search.set_has_best(best.is_some());
            search.set_best_plays(matches!(*best, Some(Best::Song(_))));
            search.set_best_name(name.into());
            search.set_best_detail(detail.into());
            search.set_best_cover(cover);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mock::{album, artist, playlist, track_row};

    #[test]
    fn an_exact_name_beats_the_first_song() {
        let songs = [Rc::new(track_row(0).track)];
        let cards = [vec![Rc::new(artist(0))], vec![Rc::new(album(3))], vec![]];
        let find = |text: &str| best_match(text, &songs, &cards);

        assert_eq!(
            find(&album(3).name.to_uppercase()),
            Some(Best::Card(Rc::new(album(3))))
        );
        assert_eq!(find("else"), Some(Best::Song(Rc::clone(&songs[0]))));
    }

    #[test]
    fn songs_that_cannot_be_played_are_never_the_best_match() {
        let song = track_row(13).track;
        let cards = [vec![], vec![], vec![Rc::new(playlist(2))]];

        let best = best_match(&song.name.clone(), &[Rc::new(song)], &cards);

        assert_eq!(best, Some(Best::Card(Rc::new(playlist(2)))));
        assert_eq!(best_match("x", &[], &[]), None);
    }
}
