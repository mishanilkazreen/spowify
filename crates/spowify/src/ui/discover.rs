//! Handles the parts of Home that load as they come near the view.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;
use std::time::Duration;

use slint::{ComponentHandle, Model, ModelRc, Timer, TimerMode, VecModel};
use spowify_core::error::{ErrorKind, Result};
use spowify_core::model::Track;
use spowify_core::spotify::{Card, PlayRequest};

use super::Ui;
use super::shared::Shared;
use crate::controller::{HomeFound, HomePart, Request};
use crate::format::clock;
use crate::models::Rows;
use crate::{AppWindow, BecauseRow, CardRow, Home, PartState, SongRow};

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

/// How long a part is kept before it loads again.
const KEPT: Duration = Duration::from_secs(60 * 60);
/// How long to wait after a failed load if Spotify doesn't say.
const RETRY: Duration = Duration::from_secs(5 * 60);

type Cards = Rc<Rows<Card, CardRow>>;

pub struct DiscoverState {
    parts: Rc<VecModel<PartState>>,
    /// Parts that wait for their turn, because only one loads at a time.
    waiting: RefCell<VecDeque<usize>>,
    loading: RefCell<Option<(usize, HomePart)>>,
    failed: RefCell<Vec<usize>>,
    /// Runs while a part's last answer is new enough to keep.
    fresh: [Timer; PARTS],
    /// Runs while Spotify is limiting requests.
    paused: Timer,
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
            fresh: std::array::from_fn(|_| Timer::default()),
            paused: Timer::default(),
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
        self.fresh.iter().for_each(Timer::stop);
        self.paused.stop();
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

    /// Adds or removes an artist among those the user follows.
    pub fn set_followed(&self, uri: &str, card: Option<Rc<Card>>) {
        if self.parts.row_data(FOLLOWED) == Some(PartState::Waiting) {
            return;
        }
        let mut cards = self.followed.items().clone();
        cards.retain(|other| other.uri != uri);
        if let Some(card) = card {
            cards.insert(0, card);
        }
        let shown = if cards.is_empty() {
            PartState::Gone
        } else {
            PartState::Ready
        };
        self.followed.show(cards);
        self.set_part(FOLLOWED, shown);
    }

    /// Removes a playlist that left the library.
    pub fn drop_playlist(&self, id: &str) {
        for cards in &self.playlists_with {
            let mut kept = cards.items().clone();
            let before = kept.len();
            kept.retain(|card| card.id != id);
            if kept.len() < before {
                cards.show(kept);
            }
        }
    }

    fn set_part(&self, part: usize, state: PartState) {
        if self.parts.row_data(part) != Some(state) {
            self.parts.set_row_data(part, state);
        }
    }

    /// Returns what to load for a part, or `None` if there is nothing.
    fn request_for(&self, part: usize) -> Option<HomePart> {
        Some(match part {
            TOP_SONGS => HomePart::TopSongs,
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
        if state.paused.running() {
            return;
        }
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
                let has_items = self.show_part(part, found);
                let shown = if has_items {
                    PartState::Ready
                } else {
                    PartState::Gone
                };
                state.set_part(part, shown);
                state.fresh[part].start(TimerMode::SingleShot, KEPT, || {});
            }
            Err(error) => {
                tracing::debug!(%error, part, "a part of Home didn't load");
                let wait = error.retry_after_secs.map_or(RETRY, Duration::from_secs);
                if matches!(
                    error.kind,
                    ErrorKind::RateLimited | ErrorKind::QuotaExceeded
                ) {
                    self.pause_parts(wait);
                }
                state.fresh[part].start(TimerMode::SingleShot, wait, || {});
                // A part that shows keeps what it has.
                if state.parts.row_data(part) != Some(PartState::Ready) {
                    state.failed.borrow_mut().push(part);
                    state.set_part(part, PartState::Gone);
                }
            }
        }
        self.load_next_part();
    }

    /// Fills a part. Returns false if there is nothing to show.
    fn show_part(&self, part: usize, found: HomeFound) -> bool {
        let state = &self.discover;
        let shared = |cards: Vec<Card>| cards.into_iter().map(Rc::new).collect::<Vec<_>>();
        match found {
            HomeFound::Cards(cards) => {
                let rows = match part {
                    TOP_ARTISTS => &state.artists,
                    NEW_ALBUMS => &state.new_albums,
                    _ => &state.followed,
                };
                if part == TOP_ARTISTS {
                    self.show_top_artists(shared(cards));
                } else {
                    rows.show(shared(cards));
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
                let songs = songs.into_iter().take(SONGS_SHOWN).map(Rc::new);
                state.songs.show(songs.collect());
                !state.songs.items().is_empty()
            }
        }
    }

    /// Shows the artists, and empties the rows about artists who left their place.
    fn show_top_artists(&self, artists: Vec<Rc<Card>>) {
        let state = &self.discover;
        for index in 0..BECAUSE_COUNT {
            let before = state.artists.items().get(index).map(|a| a.uri.clone());
            let now = artists.get(index).map(|a| a.uri.clone());
            if before.is_some() && before != now {
                state.albums_by[index].show(Vec::new());
                state.playlists_with[index].show(Vec::new());
                state.fresh[BECAUSE + index].stop();
                state.set_part(BECAUSE + index, PartState::Waiting);
            }
        }
        state.artists.show(artists);
        self.show_because();
    }

    fn pause_parts(&self, wait: Duration) {
        let ui = self.myself.clone();
        self.discover
            .paused
            .start(TimerMode::SingleShot, wait, move || {
                if let Some(ui) = ui.upgrade() {
                    ui.discover.paused.stop();
                    ui.load_next_part();
                }
            });
    }

    /// Loads old parts again, and lets failed ones have another go.
    pub(super) fn refresh_parts(&self) {
        let state = &self.discover;
        if !self.is_signed_in() {
            return;
        }
        for part in 0..PARTS {
            if state.fresh[part].running() {
                continue;
            }
            let failed = state.failed.borrow().contains(&part);
            if failed {
                state.failed.borrow_mut().retain(|other| *other != part);
                state.set_part(part, PartState::Waiting);
            } else if state.parts.row_data(part) != Some(PartState::Waiting) {
                self.queue_part(part);
            }
        }
        self.load_next_part();
    }
}
