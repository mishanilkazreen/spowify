//! Handles the search field at the top, its suggestions and the results page.

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::Rc;
use std::time::{Duration, Instant};

use slint::{ComponentHandle, Image, ModelRc, SharedString, TimerMode};
use spowify_core::error::{ErrorKind, Result};
use spowify_core::model::Track;
use spowify_core::spotify::{Card, CardKind, Page, SearchKind, SearchResults};

use super::shared::{Shared, Sizes, artists};
use super::{Place, Ui};
use crate::controller::Request;
use crate::covers::Shape;
use crate::format::clock;
use crate::library::Pager;
use crate::matching;
use crate::models::Rows;
use crate::recent::Recent;
use crate::{AppWindow, CardRow, Finding, Saved, Search, SongRow, Suggestion, SuggestionKind};

/// How long to wait after the last key before asking Spotify.
const TYPING_PAUSE: Duration = Duration::from_millis(180);
/// How long to stop asking after a rate limit if Spotify doesn't say.
const LIMIT_PAUSE: Duration = Duration::from_secs(5);
/// How many results of each kind the first search asks for.
const FIRST_RESULTS: u32 = 10;
const SUGGESTIONS: usize = 8;
const RECENT_SEARCHES: usize = 20;
/// The most earlier searches, library items and known songs to suggest for a text.
const MATCHING_SEARCHES: usize = 2;
const MATCHING_CARDS: usize = 3;
const MATCHING_SONGS: usize = 2;

#[derive(Debug, Clone, PartialEq)]
enum Best {
    Song(Rc<Track>),
    Card(Rc<Card>),
}

/// What Spotify found for a text.
#[derive(Default)]
struct Answer {
    songs: Vec<Rc<Track>>,
    artists: Vec<Rc<Card>>,
    albums: Vec<Rc<Card>>,
    playlists: Vec<Rc<Card>>,
}

impl From<SearchResults> for Answer {
    fn from(results: SearchResults) -> Self {
        fn shared<T>(items: Vec<T>) -> Vec<Rc<T>> {
            items.into_iter().map(Rc::new).collect()
        }
        Self {
            songs: shared(results.tracks),
            artists: shared(results.artists),
            albums: shared(results.albums),
            playlists: shared(results.playlists),
        }
    }
}

/// The loaded results of one kind. Either `songs` or `cards` is empty.
#[derive(Default)]
struct Listing {
    pages: Pager,
    songs: Vec<Rc<Track>>,
    cards: Vec<Rc<Card>>,
}

impl Listing {
    /// Starts with the results of the first search, so that they aren't loaded again.
    fn new(answer: &Answer, kind: SearchKind, epoch: u32) -> Self {
        let (mut songs, mut cards) = (Vec::new(), Vec::new());
        match kind {
            SearchKind::Songs => songs.clone_from(&answer.songs),
            SearchKind::Artists => cards.clone_from(&answer.artists),
            SearchKind::Albums => cards.clone_from(&answer.albums),
            SearchKind::Playlists => cards.clone_from(&answer.playlists),
        }
        let pages = if songs.is_empty() && cards.is_empty() {
            Pager::complete(epoch, 0)
        } else {
            Pager::continuing(epoch, FIRST_RESULTS)
        };
        Self {
            pages,
            songs,
            cards,
        }
    }

    /// Adds results, without those that an earlier page had too.
    fn add(&mut self, results: SearchResults) {
        let known: HashSet<_> = self.songs.iter().map(|song| song.uri.clone()).collect();
        let songs = results.tracks.into_iter();
        let songs = songs.filter(|song| !known.contains(&song.uri));
        self.songs.extend(songs.map(Rc::new));

        let known: HashSet<_> = self.cards.iter().map(|card| card.uri.clone()).collect();
        let cards = [results.artists, results.albums, results.playlists];
        let cards = cards.into_iter().flatten();
        let cards = cards.filter(|card| !known.contains(&card.uri));
        self.cards.extend(cards.map(Rc::new));
    }
}

fn kind_of(finding: Finding) -> Option<SearchKind> {
    match finding {
        Finding::All => None,
        Finding::Songs => Some(SearchKind::Songs),
        Finding::Artists => Some(SearchKind::Artists),
        Finding::Albums => Some(SearchKind::Albums),
        Finding::Playlists => Some(SearchKind::Playlists),
    }
}

#[derive(Clone)]
enum Found {
    Search(String),
    Song(Rc<Track>),
    Card(Rc<Card>),
}

/// A suggestion and the text it was found for.
pub struct Offer {
    found: Found,
    typed: Rc<str>,
}

impl Offer {
    pub fn uri(&self) -> &str {
        match &self.found {
            Found::Search(_) => "",
            Found::Song(track) => &track.uri,
            Found::Card(card) => &card.uri,
        }
    }

    pub fn image_url(&self) -> Option<&str> {
        match &self.found {
            Found::Search(_) => None,
            Found::Song(track) => track.image_url.as_deref(),
            Found::Card(card) => card.image_url.as_deref(),
        }
    }

    fn row(&self, shared: &Shared) -> Suggestion {
        let name = match &self.found {
            Found::Search(text) => text,
            Found::Song(track) => &track.name,
            Found::Card(card) => &card.name,
        };
        let (before, matched, after) = matching::split(name, &self.typed);
        let side = |sizes: &Sizes| sizes.row;
        let (kind, detail, cover) = match &self.found {
            Found::Search(_) => (SuggestionKind::Recent, String::new(), Image::default()),
            Found::Song(track) => {
                let (url, sizes) = (track.image_url.as_deref(), &track.image_sizes);
                (
                    SuggestionKind::Song,
                    format!("Song \u{b7} {}", artists(track)),
                    shared.art(url, sizes, side, Shape::Whole).image,
                )
            }
            Found::Card(card) => match card.kind {
                CardKind::Artist => {
                    let (url, sizes) = (card.image_url.as_deref(), &card.image_sizes);
                    // Makes the picture square for the round frame.
                    let art = shared.art(url, sizes, side, Shape::Square);
                    (SuggestionKind::Artist, "Artist".into(), art.image)
                }
                CardKind::Album => (
                    SuggestionKind::Album,
                    shared.card_detail(card),
                    shared.card_art(card, side).image,
                ),
                CardKind::Playlist => (
                    SuggestionKind::Playlist,
                    format!("Playlist \u{b7} {}", card.subtitle),
                    shared.card_art(card, side).image,
                ),
            },
        };
        Suggestion {
            kind,
            uri: self.uri().into(),
            name: name.into(),
            before: before.into(),
            matched: matched.into(),
            after: after.into(),
            detail: detail.into(),
            cover,
            saved: match kind {
                SuggestionKind::Song | SuggestionKind::Artist => shared.saved_state(self.uri()),
                _ => Saved::None,
            },
        }
    }
}

pub struct SearchState {
    /// The text of the results page.
    text: RefCell<String>,
    /// The text in the field.
    typed: RefCell<String>,
    /// Changes when the user signs out, so that older answers are ignored.
    epoch: Cell<u32>,
    typing: slint::Timer,
    /// The latest answers, by [`key`].
    answers: RefCell<Recent<String, Rc<Answer>>>,
    /// The keys of the searches that Spotify hasn't answered yet.
    pending: RefCell<HashSet<String>>,
    /// The error of the last search and its key.
    failed: RefCell<Option<(String, String)>>,
    /// The end of a rate limit.
    paused_until: Cell<Option<Instant>>,
    /// The user's searches since the start, newest first.
    recent: RefCell<Vec<String>>,
    best: RefCell<Option<Best>>,
    pub songs: Rc<Rows<Track, SongRow>>,
    artists: Rc<Rows<Card, CardRow>>,
    albums: Rc<Rows<Card, CardRow>>,
    playlists: Rc<Rows<Card, CardRow>>,
    pub offers: Rc<Rows<Offer, Suggestion>>,
    finding: Cell<Finding>,
    /// The full lists that were opened lately, by [`key`] and kind.
    listings: RefCell<Recent<(String, SearchKind), Listing>>,
    all_songs: Rc<Rows<Track, SongRow>>,
    all_cards: Rc<Rows<Card, CardRow>>,
}

impl SearchState {
    pub fn new(shared: &Rc<Shared>) -> Self {
        let cards = || {
            let shared = Rc::clone(shared);
            Rc::new(Rows::new(move |card: &Card| {
                shared.card_row(card, |sizes| sizes.card)
            }))
        };
        let songs = || {
            let shared = Rc::clone(shared);
            Rc::new(Rows::new(move |track: &Track| {
                shared.song_row(track, clock(track.duration_ms))
            }))
        };
        let offers = Rc::clone(shared);
        Self {
            text: RefCell::default(),
            typed: RefCell::default(),
            epoch: Cell::new(0),
            typing: slint::Timer::default(),
            answers: RefCell::default(),
            pending: RefCell::default(),
            failed: RefCell::default(),
            paused_until: Cell::new(None),
            recent: RefCell::default(),
            best: RefCell::default(),
            songs: songs(),
            artists: cards(),
            albums: cards(),
            playlists: cards(),
            offers: Rc::new(Rows::new(move |offer: &Offer| offer.row(&offers))),
            finding: Cell::new(Finding::All),
            listings: RefCell::default(),
            all_songs: songs(),
            all_cards: cards(),
        }
    }

    fn cards(&self) -> [&Rc<Rows<Card, CardRow>>; 3] {
        [&self.artists, &self.albums, &self.playlists]
    }

    pub fn refresh_songs(&self, matches: impl Fn(&Track) -> bool) {
        self.songs.refresh(&matches);
        self.all_songs.refresh(&matches);
    }

    pub fn track(&self, uri: &str) -> Option<Track> {
        let songs = self.songs.items();
        let offers = self.offers.items();
        let offered = offers.iter().filter_map(|offer| match &offer.found {
            Found::Song(track) => Some(track),
            _ => None,
        });
        let all = self.all_songs.items();
        let mut known = songs.iter().chain(offered).chain(all.iter());
        let track = known.find(|track| track.uri == uri)?;
        Some(Track::clone(track))
    }

    pub fn card(&self, uri: &str) -> Option<Rc<Card>> {
        let shown = self.cards().into_iter().chain([&self.all_cards]);
        let on_page = shown.into_iter().find_map(|rows| {
            let cards = rows.items();
            cards.iter().find(|card| card.uri == uri).cloned()
        });
        on_page.or_else(|| {
            let offers = self.offers.items();
            offers.iter().find_map(|offer| match &offer.found {
                Found::Card(card) if card.uri == uri => Some(Rc::clone(card)),
                _ => None,
            })
        })
    }

    pub fn refresh_cards(&self, matches: impl Fn(&Card) -> bool + Copy) {
        for rows in self.cards() {
            rows.refresh(matches);
        }
        self.all_cards.refresh(matches);
    }

    /// Returns the text's key and the kind of result that has the whole page.
    fn listing(&self) -> Option<(String, SearchKind)> {
        let kind = kind_of(self.finding.get())?;
        Some((key(&self.text.borrow()), kind))
    }

    /// Cancels the search that would start after a pause in typing.
    pub fn stop_typing(&self) {
        self.typing.stop();
    }

    fn answer(&self, text: &str) -> Option<Rc<Answer>> {
        self.answers.borrow_mut().get_mut(&key(text)).cloned()
    }

    /// Returns the answer for the text, or else for the longest or shortest related one.
    fn nearest_answer(&self, text: &str) -> Option<Rc<Answer>> {
        self.answer(text).or_else(|| {
            let answers = self.answers.borrow();
            let wanted = key(text);
            answers
                .iter()
                .filter(|(other, _)| other.starts_with(&wanted) || wanted.starts_with(*other))
                .min_by_key(|(other, _)| other.len().abs_diff(wanted.len()))
                .map(|(_, answer)| Rc::clone(answer))
        })
    }

    fn is_pending(&self, text: &str) -> bool {
        self.pending.borrow().contains(&key(text))
    }

    fn error(&self, text: &str) -> Option<String> {
        let failed = self.failed.borrow();
        let (failed_key, message) = failed.as_ref()?;
        (*failed_key == key(text)).then(|| message.clone())
    }

    fn is_paused(&self) -> bool {
        let until = self.paused_until.get();
        until.is_some_and(|until| Instant::now() < until)
    }

    fn remember(&self, text: &str) {
        let mut recent = self.recent.borrow_mut();
        recent.retain(|other| key(other) != key(text));
        recent.insert(0, text.to_owned());
        recent.truncate(RECENT_SEARCHES);
    }

    fn show(&self, answer: &Answer) {
        self.songs.show(answer.songs.clone());
        self.artists.show(answer.artists.clone());
        self.albums.show(answer.albums.clone());
        self.playlists.show(answer.playlists.clone());
        *self.best.borrow_mut() = best_match(
            &self.text.borrow(),
            &self.songs.items(),
            &self.cards().map(|rows| rows.items().clone()),
        );
    }

    pub fn clear(&self) {
        self.typing.stop();
        self.epoch.set(self.epoch.get() + 1);
        self.text.take();
        self.typed.take();
        self.answers.borrow_mut().clear();
        self.pending.take();
        self.failed.take();
        self.paused_until.set(None);
        self.recent.take();
        self.offers.show(Vec::new());
        self.listings.borrow_mut().clear();
        self.all_songs.show(Vec::new());
        self.all_cards.show(Vec::new());
        self.show(&Answer::default());
    }
}

/// Returns the same key for texts that Spotify answers in the same way.
fn key(text: &str) -> String {
    let words: Vec<_> = text.split_whitespace().collect();
    words.join(" ").to_lowercase()
}

/// Lists what Spotify found, with every kind near the top.
fn mixed(answer: &Answer) -> impl Iterator<Item = Found> {
    let card = |cards: &[Rc<Card>], at: usize| cards.get(at).cloned().map(Found::Card);
    let song = |at: usize| answer.songs.get(at).cloned().map(Found::Song);
    (0..SUGGESTIONS).flat_map(move |at| {
        [
            card(&answer.artists, at),
            song(2 * at),
            song(2 * at + 1),
            card(&answer.albums, at),
            card(&answer.playlists, at),
        ]
        .into_iter()
        .flatten()
    })
}

/// Returns the best matches by name, up to a limit.
fn matching_names<T>(
    items: impl Iterator<Item = T>,
    name: impl Fn(&T) -> &str,
    text: &str,
    limit: usize,
) -> Vec<T> {
    // A single letter is in almost every name, so it must start a word.
    let is_short = text.chars().nth(1).is_none();
    let mut found: Vec<_> = items
        .filter_map(|item| {
            let (place, _) = matching::find(name(&item), text)?;
            (!is_short || place != matching::Place::Inside).then_some((place, item))
        })
        .collect();
    found.sort_by_key(|(place, _)| *place);
    found.truncate(limit);
    found.into_iter().map(|(_, item)| item).collect()
}

/// Picks the result with exactly the searched name, or else the first one.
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
        search.set_all_songs(ModelRc::from(Rc::clone(&self.search.all_songs)));
        search.set_all_cards(ModelRc::from(Rc::clone(&self.search.all_cards)));
        search.set_suggestions(ModelRc::from(Rc::clone(&self.search.offers)));
        let ui = Rc::downgrade(self);
        search.on_edited(move |text| {
            let Some(strong) = ui.upgrade() else { return };
            strong.search_edited(text.trim());
            let ui = ui.clone();
            strong
                .search
                .typing
                .start(TimerMode::SingleShot, TYPING_PAUSE, move || {
                    if let Some(ui) = ui.upgrade() {
                        ui.look_up_typed();
                    }
                });
        });
        search.on_accepted(self.on_value(|ui, text: SharedString| ui.search_accepted(text.trim())));
        search.on_pick(self.on_index(|ui, index| ui.pick_suggestion(index)));
        search.on_open_best(self.on(|ui| ui.open_best()));
        search.on_play(self.on_index(|ui, index| {
            if let Some(track) = ui.search.songs.get(index) {
                ui.play_in_album(&track, None);
            }
        }));
        search.on_play_found(self.on_index(|ui, index| {
            if let Some(track) = ui.search.all_songs.get(index) {
                ui.play_in_album(&track, None);
            }
        }));
        search.on_pick_finding(self.on_value(|ui, finding| {
            ui.search.finding.set(finding);
            ui.show_answer();
        }));
        search.on_need_more(self.on(|ui| ui.find_more()));
        search.on_retry(self.on(|ui| {
            if let Some(listing) = ui.search.listing()
                && let Some(listing) = ui.search.listings.borrow_mut().get_mut(&listing)
            {
                listing.pages.retry();
            }
            ui.find_more();
            let text = ui.search.text.borrow().clone();
            ui.look_up(&text);
            ui.show_search_page();
        }));
    }

    fn search_edited(&self, text: &str) {
        text.clone_into(&mut self.search.typed.borrow_mut());
        if text.is_empty() && self.is_searching() {
            self.open_page(Place::Home);
        }
        self.with_window(|window| {
            let search = window.global::<Search>();
            search.set_chosen(-1);
            search.set_suggesting(true);
        });
        self.show_suggestions();
    }

    fn is_searching(&self) -> bool {
        matches!(self.places.borrow().current(), Place::Search(_))
    }

    /// Searches for the text in the field, unless it is a single letter.
    fn look_up_typed(&self) {
        let text = self.search.typed.borrow().clone();
        if text.chars().nth(1).is_some() && !self.search.is_paused() {
            self.look_up(&text);
        }
        self.show_suggestions();
        self.check_offers();
    }

    /// Sends a search, unless its answer is known or on its way.
    fn look_up(&self, text: &str) {
        let known = self.search.answer(text).is_some() || self.search.is_pending(text);
        if known || text.is_empty() || !self.is_signed_in() {
            return;
        }
        self.search.failed.take();
        self.search.pending.borrow_mut().insert(key(text));
        self.send(Request::Search {
            text: text.to_owned(),
            epoch: self.search.epoch.get(),
        });
    }

    /// Opens the results for a text.
    fn open_search(&self, text: &str) {
        self.search.remember(text);
        let place = Place::Search(text.to_owned());
        if self.is_searching() {
            self.uncover_page();
            self.places.borrow_mut().replace(place);
            self.show_place();
        } else {
            self.open_page(place);
        }
    }

    /// Opens the chosen suggestion, the results or the best one of them.
    fn search_accepted(&self, text: &str) {
        let mut chosen = -1;
        self.with_window(|window| {
            let search = window.global::<Search>();
            if search.get_showing_suggestions() {
                chosen = search.get_chosen();
            }
        });
        if chosen >= 0 {
            return self.pick_suggestion(chosen);
        }
        if text.is_empty() {
            return;
        }
        let on_show = *self.places.borrow().current() == Place::Search(text.to_owned());
        if on_show && self.search.answer(text).is_some() {
            self.open_best();
        } else {
            self.open_search(text);
        }
    }

    fn pick_suggestion(&self, index: i32) {
        let Some(offer) = self.search.offers.get(index) else {
            return;
        };
        let typed = self.search.typed.borrow().clone();
        if typed.chars().nth(1).is_some() {
            self.search.remember(&typed);
        }
        match &offer.found {
            Found::Search(text) => self.open_search(text),
            Found::Song(track) => {
                self.uncover_page();
                self.play_in_album(track, None);
            }
            Found::Card(card) => self.open_item(&card.uri),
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

    /// Shows the results for a text, or a related one while it loads.
    pub(super) fn show_search(&self, text: String) {
        self.with_window(|window| {
            let search = window.global::<Search>();
            // Setting the text would remove a space at the end.
            if search.get_text().trim() != text {
                search.set_text((&text).into());
            }
        });
        self.look_up(&text);
        self.search.typed.borrow_mut().clone_from(&text);
        *self.search.text.borrow_mut() = text;
        self.show_answer();
    }

    fn show_answer(&self) {
        let text = self.search.text.borrow().clone();
        let answer = self.search.nearest_answer(&text).unwrap_or_default();
        self.check_saved(answer.songs.iter().map(|track| track.uri.as_str()));
        self.search.show(&answer);
        self.start_listing(&text, &answer);
        self.show_search_page();
    }

    /// Fills the full list of one kind, with related results while the search is loading.
    fn start_listing(&self, text: &str, nearest: &Answer) {
        let Some(place) = self.search.listing() else {
            return;
        };
        let epoch = self.search.epoch.get();
        let answer = self.search.answer(text);
        let mut listings = self.search.listings.borrow_mut();
        if let Some(answer) = answer
            && listings.get_mut(&place).is_none()
        {
            let listing = Listing::new(&answer, place.1, epoch);
            listings.put(place.clone(), listing);
        }
        let related;
        let listing = match listings.get_mut(&place) {
            Some(listing) => &*listing,
            None => {
                related = Listing::new(nearest, place.1, epoch);
                &related
            }
        };
        self.search.all_songs.show(listing.songs.clone());
        self.search.all_cards.show(listing.cards.clone());
    }

    /// Loads the next results of the kind on show.
    fn find_more(&self) {
        let Some(place) = self.search.listing().filter(|_| self.is_signed_in()) else {
            return;
        };
        let request = {
            let mut listings = self.search.listings.borrow_mut();
            let listing = listings.get_mut(&place);
            listing.and_then(|listing| listing.pages.request())
        };
        if let Some((offset, epoch)) = request {
            self.send(Request::SearchMore {
                text: self.search.text.borrow().clone(),
                kind: place.1,
                offset,
                epoch,
            });
            self.show_search_page();
        }
    }

    pub(super) fn more_found(
        &self,
        text: &str,
        kind: SearchKind,
        epoch: u32,
        page: Result<(SearchResults, Option<u32>)>,
    ) {
        let place = (key(text), kind);
        let is_open = self.is_searching() && self.search.listing().as_ref() == Some(&place);
        let mut same_length = false;
        {
            let mut listings = self.search.listings.borrow_mut();
            let Some(listing) = listings.get_mut(&place) else {
                return;
            };
            let page = page.map(|(results, next_offset)| Page {
                items: vec![results],
                total: 0,
                next_offset,
            });
            if let Some(Ok(results)) = listing.pages.accept(epoch, page) {
                let before = listing.songs.len() + listing.cards.len();
                for results in results {
                    self.check_saved(results.tracks.iter().map(|song| song.uri.as_str()));
                    listing.add(results);
                }
                same_length = listing.songs.len() + listing.cards.len() == before;
            }
            if is_open {
                self.search.all_songs.show(listing.songs.clone());
                self.search.all_cards.show(listing.cards.clone());
            }
        }
        if is_open {
            self.show_search_page();
            // The list only asks for more when its length changes.
            if same_length {
                self.find_more();
            }
        }
    }

    pub(super) fn search_arrived(
        &self,
        text: String,
        epoch: u32,
        results: Result<Box<SearchResults>>,
    ) {
        if epoch != self.search.epoch.get() {
            return;
        }
        let key = key(&text);
        self.search.pending.borrow_mut().remove(&key);
        match results {
            Ok(results) => {
                let answer = Rc::new(Answer::from(*results));
                self.search.answers.borrow_mut().put(key, answer);
            }
            Err(error) => {
                if matches!(
                    error.kind,
                    ErrorKind::RateLimited | ErrorKind::QuotaExceeded
                ) {
                    let wait = error
                        .retry_after_secs
                        .map_or(LIMIT_PAUSE, Duration::from_secs);
                    self.search.paused_until.set(Some(Instant::now() + wait));
                }
                *self.search.failed.borrow_mut() = Some((key, error.message));
            }
        }
        if self.is_searching() && *self.search.text.borrow() == text {
            self.show_answer();
        }
        self.show_suggestions();
        self.check_offers();
    }

    /// Lists the suggestions, known names first so that rows stay in place.
    fn show_suggestions(&self) {
        let mut open = false;
        self.with_window(|window| open = window.global::<Search>().get_suggesting());
        if !open {
            return;
        }
        let typed = self.search.typed.borrow().clone();
        let mut found = self.known_matches(&typed);
        if let Some(answer) = self
            .search
            .nearest_answer(&typed)
            .filter(|_| !typed.is_empty())
        {
            found.extend(mixed(&answer));
        }
        let mut seen = HashSet::new();
        let query: Rc<str> = typed.as_str().into();
        let offers = found
            .into_iter()
            .map(|found| Offer {
                found,
                typed: Rc::clone(&query),
            })
            .filter(|offer| offer.uri().is_empty() || seen.insert(offer.uri().to_owned()))
            .take(SUGGESTIONS)
            .map(Rc::new)
            .collect();
        self.search.offers.show(offers);
        self.show_suggestion_note(&typed);
    }

    /// Returns earlier searches, library items and loaded songs that match.
    fn known_matches(&self, typed: &str) -> Vec<Found> {
        let recent = self.search.recent.borrow();
        if typed.is_empty() {
            return recent.iter().cloned().map(Found::Search).collect();
        }
        let same = key(typed);
        let searches = recent.iter().filter(|text| key(text) != same);
        let searches = matching_names(searches, |text| text.as_str(), typed, MATCHING_SEARCHES);
        let cards = self.library.all_cards();
        let cards = matching_names(cards.iter(), |card| &card.name, typed, MATCHING_CARDS);
        let songs = self.songs.rows.items();
        let heard = self.home.activity.items();
        let songs = songs
            .iter()
            .map(|row| &row.track)
            .chain(heard.iter().map(|heard| &heard.track));
        // Several lists can hold the same song.
        let mut seen = HashSet::new();
        let songs = songs.filter(|track| seen.insert(track.uri.as_str()));
        let songs = matching_names(songs, |track| &track.name, typed, MATCHING_SONGS);

        let searches = searches.into_iter().cloned().map(Found::Search);
        let cards = cards.into_iter().cloned().map(Found::Card);
        let songs = songs.into_iter().cloned().map(Rc::new).map(Found::Song);
        searches.chain(cards).chain(songs).collect()
    }

    fn show_suggestion_note(&self, typed: &str) {
        let state = &self.search;
        let empty = state.offers.items().is_empty();
        let note = if typed.chars().nth(1).is_none() {
            String::new()
        } else if !self.is_signed_in() {
            "Sign in to search.".into()
        } else if let Some(error) = state.error(typed) {
            error
        } else if state.answer(typed).is_none() && !state.is_paused() {
            "Searching Spotify...".into()
        } else if empty {
            format!("Nothing matches \"{typed}\".")
        } else {
            String::new()
        };
        self.with_window(|window| window.global::<Search>().set_suggestion_note(note.into()));
    }

    /// Checks which of the suggested songs are saved and artists followed.
    fn check_offers(&self) {
        let offers = self.search.offers.items().clone();
        let can_change = |offer: &&Rc<Offer>| match &offer.found {
            Found::Search(_) => false,
            Found::Song(_) => true,
            Found::Card(card) => card.kind == CardKind::Artist,
        };
        self.check_saved(offers.iter().filter(can_change).map(|offer| offer.uri()));
    }

    fn show_search_page(&self) {
        let state = &self.search;
        let text = state.text.borrow();
        let empty = state.best.borrow().is_none();
        let error = state.error(&text);
        let failed = error.is_some();
        let note = if !self.is_signed_in() {
            "Sign in to search.".into()
        } else if let Some(error) = error {
            error
        } else if state.is_pending(&text) && empty {
            "Searching...".into()
        } else if empty {
            format!("Nothing on Spotify matches \"{text}\".")
        } else {
            String::new()
        };
        let (mut is_loading, mut has_failed, mut is_empty) = (false, false, false);
        if let Some(place) = state.listing() {
            is_empty = state.all_songs.items().is_empty() && state.all_cards.items().is_empty();
            if let Some(listing) = state.listings.borrow_mut().get_mut(&place) {
                is_loading = listing.pages.is_loading();
                has_failed = listing.pages.has_failed();
            }
        }
        let note = if note.is_empty() && is_empty {
            format!("No results of this kind match \"{text}\".")
        } else {
            note
        };
        self.with_window(|window| {
            let search = window.global::<Search>();
            search.set_note(note.into());
            search.set_failed(failed);
            search.set_finding(state.finding.get());
            search.set_loading_more(is_loading);
            search.set_more_failed(has_failed);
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
