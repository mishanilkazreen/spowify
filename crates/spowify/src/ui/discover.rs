//! Handles the parts of Home that load as they come near the view.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;

use slint::{ComponentHandle, Model, ModelRc, VecModel};
use spowify_core::error::Result;
use spowify_core::model::Track;
use spowify_core::spotify::{Card, PlayRequest, TimeRange};

use super::Ui;
use super::shared::Shared;
use crate::controller::{HomeFound, HomePart, Request};
use crate::format::clock;
use crate::models::Rows;
use crate::{AppWindow, BecauseRow, CardRow, Home, PartState, SongRow, Span};

const TOP_SONGS: usize = 0;
const TOP_ARTISTS: usize = 1;
const RELEASES: usize = 2;
const NEW_ALBUMS: usize = 3;
const FOLLOWED: usize = 4;
/// The first of the parts about one artist each.
const BECAUSE: usize = 5;
const BECAUSE_COUNT: usize = 3;
const PARTS: usize = BECAUSE + BECAUSE_COUNT;

/// How many top songs to show.
const SONGS_SHOWN: usize = 10;

type Cards = Rc<Rows<Card, CardRow>>;

pub struct DiscoverState {
    parts: Rc<VecModel<PartState>>,
    /// Parts that wait for their turn, because only one loads at a time.
    waiting: RefCell<VecDeque<usize>>,
    loading: RefCell<Option<(usize, HomePart)>>,
    failed: RefCell<Vec<usize>>,
    span: Cell<TimeRange>,
    /// The time that the songs on show are from.
    shown_span: Cell<TimeRange>,
    songs_by_span: RefCell<HashMap<TimeRange, Vec<Rc<Track>>>>,
    pub songs: Rc<Rows<Track, SongRow>>,
    artists: Cards,
    releases: Cards,
    new_albums: Cards,
    followed: Cards,
    albums_by: [Cards; BECAUSE_COUNT],
    playlists_with: [Cards; BECAUSE_COUNT],
}

impl DiscoverState {
    pub fn new(shared: &Rc<Shared>) -> Self {
        let cards = || -> Cards {
            let shared = Rc::clone(shared);
            Rc::new(Rows::new(move |card| {
                shared.card_row(card, |sizes| sizes.card)
            }))
        };
        let tiles = || -> Cards {
            let shared = Rc::clone(shared);
            Rc::new(Rows::new(move |card| {
                shared.card_row(card, |sizes| sizes.tile)
            }))
        };
        let songs = Rc::clone(shared);
        Self {
            parts: Rc::new(VecModel::from(vec![PartState::Waiting; PARTS])),
            waiting: RefCell::default(),
            loading: RefCell::default(),
            failed: RefCell::default(),
            span: Cell::new(TimeRange::Month),
            shown_span: Cell::new(TimeRange::Month),
            songs_by_span: RefCell::default(),
            songs: Rc::new(Rows::new(move |track: &Track| {
                songs.song_row(track, clock(track.duration_ms))
            })),
            artists: cards(),
            releases: cards(),
            new_albums: cards(),
            followed: tiles(),
            albums_by: std::array::from_fn(|_| cards()),
            playlists_with: std::array::from_fn(|_| tiles()),
        }
    }

    pub fn clear(&self) {
        self.waiting.take();
        self.loading.take();
        self.failed.take();
        self.songs_by_span.take();
        self.span.set(TimeRange::Month);
        self.shown_span.set(TimeRange::Month);
        self.songs.show(Vec::new());
        for cards in self.all_cards() {
            cards.show(Vec::new());
        }
        for part in 0..PARTS {
            self.parts.set_row_data(part, PartState::Waiting);
        }
    }

    pub fn card(&self, uri: &str) -> Option<Rc<Card>> {
        self.all_cards().find_map(|cards| {
            let cards = cards.items();
            cards.iter().find(|card| card.uri == uri).cloned()
        })
    }

    pub fn track(&self, uri: &str) -> Option<Track> {
        let songs = self.songs.items();
        let song = songs.iter().find(|track| track.uri == uri)?;
        Some(Track::clone(song))
    }

    pub fn refresh_cards(&self, matches: impl Fn(&Card) -> bool + Copy) {
        for cards in self.all_cards() {
            cards.refresh(matches);
        }
    }

    fn all_cards(&self) -> impl Iterator<Item = &Cards> {
        [
            &self.artists,
            &self.releases,
            &self.new_albums,
            &self.followed,
        ]
        .into_iter()
        .chain(&self.albums_by)
        .chain(&self.playlists_with)
    }

    fn set_part(&self, part: usize, state: PartState) {
        if self.parts.row_data(part) != Some(state) {
            self.parts.set_row_data(part, state);
        }
    }

    /// Returns what to load for a part, or `None` if there is nothing.
    fn request_for(&self, part: usize) -> Option<HomePart> {
        Some(match part {
            TOP_SONGS => HomePart::TopSongs(self.span.get()),
            TOP_ARTISTS => HomePart::TopArtists,
            RELEASES => HomePart::Releases,
            NEW_ALBUMS => HomePart::NewAlbums,
            FOLLOWED => HomePart::Followed,
            _ => {
                let artists = self.artists.items();
                let artist = artists.get(part.checked_sub(BECAUSE)?)?;
                HomePart::Because {
                    id: artist.id.clone(),
                    name: artist.name.clone(),
                }
            }
        })
    }

    fn is_waiting_for_artists(&self, part: usize) -> bool {
        part >= BECAUSE && self.parts.row_data(TOP_ARTISTS) == Some(PartState::Waiting)
    }
}

impl Ui {
    pub(super) fn connect_discover(self: &Rc<Self>, window: &AppWindow) {
        let home = window.global::<Home>();
        let state = &self.discover;
        home.set_parts(ModelRc::from(Rc::clone(&state.parts)));
        home.set_top_songs(ModelRc::from(Rc::clone(&state.songs)));
        home.set_top_artists(ModelRc::from(Rc::clone(&state.artists)));
        home.set_releases(ModelRc::from(Rc::clone(&state.releases)));
        home.set_new_albums(ModelRc::from(Rc::clone(&state.new_albums)));
        home.set_followed(ModelRc::from(Rc::clone(&state.followed)));
        self.show_because();

        home.on_need(self.on_index(|ui, part| {
            if let Ok(part) = usize::try_from(part) {
                ui.need_part(part);
            }
        }));
        home.on_pick_span(self.on_value(|ui, span: Span| ui.pick_span(range(span))));
        home.on_play_top(self.on_index(|ui, index| {
            let songs = ui.discover.songs.items();
            let uris = songs.iter().map(|track| track.uri.clone()).collect();
            drop(songs);
            if let Ok(start_index) = usize::try_from(index) {
                ui.play(PlayRequest::Tracks { uris, start_index });
            }
        }));
    }

    fn show_because(&self) {
        let state = &self.discover;
        let artists = state.artists.items();
        let rows: Vec<_> = (0..BECAUSE_COUNT)
            .map(|index| {
                let artist = artists.get(index);
                BecauseRow {
                    name: artist.map(|a| (&a.name).into()).unwrap_or_default(),
                    uri: artist.map(|a| (&a.uri).into()).unwrap_or_default(),
                    albums: ModelRc::from(Rc::clone(&state.albums_by[index])),
                    playlists: ModelRc::from(Rc::clone(&state.playlists_with[index])),
                }
            })
            .collect();
        self.with_window(|window| {
            let home = window.global::<Home>();
            home.set_because(ModelRc::new(VecModel::from(rows)));
        });
    }

    fn need_part(&self, part: usize) {
        if !self.is_signed_in() || self.discover.parts.row_data(part) != Some(PartState::Waiting) {
            return;
        }
        if self.discover.is_waiting_for_artists(part) {
            self.queue_part(TOP_ARTISTS);
        }
        self.queue_part(part);
        self.load_next_part();
    }

    fn queue_part(&self, part: usize) {
        let state = &self.discover;
        let is_loading = state
            .loading
            .borrow()
            .as_ref()
            .is_some_and(|(p, _)| *p == part);
        let mut waiting = state.waiting.borrow_mut();
        if !is_loading && !waiting.contains(&part) {
            waiting.push_back(part);
        }
    }

    fn load_next_part(&self) {
        let state = &self.discover;
        while state.loading.borrow().is_none() {
            let Some(part) = state.waiting.borrow_mut().pop_front() else {
                return;
            };
            match state.request_for(part) {
                Some(request) => {
                    state.loading.replace(Some((part, request.clone())));
                    self.send(Request::Home(request));
                }
                None => state.set_part(part, PartState::Gone),
            }
        }
    }

    pub(super) fn home_part_arrived(&self, request: &HomePart, found: Result<HomeFound>) {
        let state = &self.discover;
        let expected = state
            .loading
            .borrow_mut()
            .take_if(|(_, loading)| loading == request);
        let Some((part, _)) = expected else { return };
        match found {
            Ok(found) => {
                let has_items = self.show_part(part, request, found);
                let shown = if has_items {
                    PartState::Ready
                } else {
                    PartState::Gone
                };
                state.set_part(part, shown);
            }
            Err(error) => {
                tracing::debug!(%error, part, "a part of Home didn't load");
                if state.parts.row_data(part) == Some(PartState::Ready) {
                    // Only the top songs load again while they show.
                    self.show_error(&error.message);
                    if *request == HomePart::TopSongs(state.span.get()) {
                        self.pick_span(state.shown_span.get());
                    }
                } else {
                    state.failed.borrow_mut().push(part);
                    state.set_part(part, PartState::Gone);
                }
            }
        }
        self.load_next_part();
    }

    /// Fills a part. Returns false if there is nothing to show.
    fn show_part(&self, part: usize, request: &HomePart, found: HomeFound) -> bool {
        let state = &self.discover;
        let shared = |cards: Vec<Card>| cards.into_iter().map(Rc::new).collect::<Vec<_>>();
        match found {
            HomeFound::Cards(cards) => {
                let rows = match part {
                    TOP_ARTISTS => &state.artists,
                    NEW_ALBUMS => &state.new_albums,
                    _ => &state.followed,
                };
                rows.show(shared(cards));
                if part == TOP_ARTISTS {
                    self.show_because();
                }
                !rows.items().is_empty()
            }
            HomeFound::Releases(releases) => {
                let albums = releases.into_iter().map(|release| release.album);
                state.releases.show(shared(albums.collect()));
                !state.releases.items().is_empty()
            }
            HomeFound::Because { albums, playlists } => {
                let index = part - BECAUSE;
                let is_empty = albums.is_empty() && playlists.is_empty();
                state.albums_by[index].show(shared(albums));
                state.playlists_with[index].show(shared(playlists));
                !is_empty
            }
            HomeFound::Songs(songs) => {
                self.check_saved(songs.iter().map(|track| track.uri.as_str()));
                let songs = songs.into_iter().take(SONGS_SHOWN).map(Rc::new).collect();
                if let HomePart::TopSongs(range) = request {
                    state.songs_by_span.borrow_mut().insert(*range, songs);
                }
                self.show_span();
                let by_span = state.songs_by_span.borrow();
                by_span.values().any(|songs| !songs.is_empty())
            }
        }
    }

    fn pick_span(&self, span: TimeRange) {
        let state = &self.discover;
        state.span.set(span);
        self.with_window(|window| window.global::<Home>().set_span(chip(span)));
        self.show_span();
        self.load_next_part();
    }

    /// Shows the top songs of the chosen time, or queues them if they haven't loaded.
    fn show_span(&self) {
        let state = &self.discover;
        let span = state.span.get();
        match state.songs_by_span.borrow().get(&span) {
            Some(songs) => {
                state.shown_span.set(span);
                state.songs.show(songs.clone());
            }
            None => self.queue_part(TOP_SONGS),
        }
    }

    /// Lets the parts that failed load again.
    pub(super) fn retry_parts(&self) {
        for part in self.discover.failed.take() {
            self.discover.set_part(part, PartState::Waiting);
        }
    }
}

fn range(span: Span) -> TimeRange {
    match span {
        Span::Month => TimeRange::Month,
        Span::HalfYear => TimeRange::HalfYear,
        Span::Year => TimeRange::Year,
    }
}

fn chip(range: TimeRange) -> Span {
    match range {
        TimeRange::Month => Span::Month,
        TimeRange::HalfYear => Span::HalfYear,
        TimeRange::Year => Span::Year,
    }
}
