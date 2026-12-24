//! Handles the artist page and the lists of all releases.

mod extras;

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use slint::{ComponentHandle, ModelRc, Timer, VecModel};
use spowify_core::error::Result;
use spowify_core::model::Track;
use spowify_core::spotify::{
    ArtistDetail, ArtistFacts, Card, Page, PlayRequest, Release, ReleaseGroup,
};

use super::shared::{Shared, kind_and_year};
use super::{Place, Ui};
use crate::backend::Command;
use crate::controller::Request;
use crate::covers::Shape;
use crate::format::{albums, clock, grouped, monthly_listeners, singles_and_eps};
use crate::library::Pager;
use crate::models::Rows;
use crate::recent::Recent;
use crate::{AppWindow, Artist, CardRow, ReleaseKind, Releases, SongRow};
use extras::Extra;

/// The groups of the discography, in the order of their tabs.
const DISCOGRAPHY: [ReleaseGroup; 3] = [
    ReleaseGroup::Albums,
    ReleaseGroup::Singles,
    ReleaseGroup::Compilations,
];

/// The loaded releases of one group.
struct Shelf {
    pages: Pager,
    releases: Vec<Rc<Release>>,
    /// The epoch of the request that checks for new releases.
    checking: Option<u32>,
}

impl Shelf {
    /// Puts new releases in front of the loaded ones.
    fn add_new(&mut self, newest: Vec<Release>) {
        for release in newest.into_iter().rev() {
            let known = |other: &Rc<Release>| other.album.uri == release.album.uri;
            if !self.releases.iter().any(known) {
                self.releases.insert(0, Rc::new(release));
                self.pages.inserted_at_start();
            }
        }
    }
}

/// Everything that has loaded about an artist.
struct Profile {
    id: String,
    card: Option<Rc<Card>>,
    /// The epoch of the request for the card, until it is answered.
    asked: Option<u32>,
    failed: bool,
    facts: Option<ArtistFacts>,
    /// The songs found with the Web API, once they have loaded.
    songs: Option<Vec<Rc<Track>>>,
    extra: Extra,
    top_songs: Option<Vec<Rc<Track>>>,
    shelves: [Shelf; 4],
    /// The tab the user chose in the discography.
    tab: Option<ReleaseGroup>,
    scroll: f32,
}

impl Profile {
    fn shelf(&self, group: ReleaseGroup) -> &Shelf {
        &self.shelves[group as usize]
    }

    fn shelf_mut(&mut self, group: ReleaseGroup) -> &mut Shelf {
        &mut self.shelves[group as usize]
    }

    /// Allows failed releases to load again.
    fn retry(&mut self) {
        for shelf in &mut self.shelves {
            shelf.pages.retry();
        }
    }

    /// Lists the tabs that have something to show.
    fn tabs(&self) -> Vec<ReleaseGroup> {
        let has_some = |group: &ReleaseGroup| {
            let shelf = self.shelf(*group);
            !shelf.releases.is_empty() || shelf.pages.has_failed()
        };
        DISCOGRAPHY.into_iter().filter(has_some).collect()
    }

    /// Returns the open tab, which is the first one until the user picks another.
    fn open_tab(&self) -> ReleaseGroup {
        let tabs = self.tabs();
        let chosen = self.tab.filter(|tab| tabs.contains(tab));
        chosen
            .or_else(|| tabs.first().copied())
            .unwrap_or(ReleaseGroup::Albums)
    }

    /// Lists the known facts in one line. `place` counts from 0.
    fn facts_line(&self, place: Option<usize>) -> String {
        let total = |group| match self.shelf(group).pages.total() {
            0 => None,
            total => Some(total),
        };
        let first_year = self.facts.as_ref().and_then(|f| f.first_year.as_ref());
        let facts = [
            self.extra.monthly_listeners.map(monthly_listeners),
            total(ReleaseGroup::Albums).map(albums),
            total(ReleaseGroup::Singles).map(singles_and_eps),
            first_year.map(|year| format!("Active since {year}")),
            place.map(|place| format!("#{} in your top artists", place + 1)),
        ];
        let known: Vec<_> = facts.into_iter().flatten().collect();
        known.join(" \u{b7} ")
    }
}

pub struct ArtistState {
    open: RefCell<Option<Profile>>,
    recent: RefCell<Recent<String, Profile>>,
    /// The last epoch used, shared by all artists.
    epoch: Cell<u32>,
    /// Shows the placeholders if the artist takes long.
    slow: Timer,
    songs: Rc<Rows<Track, SongRow>>,
    top_songs: Rc<Rows<Track, SongRow>>,
    /// The play counts of the songs on show, by URI.
    plays: Rc<RefCell<Rc<HashMap<String, u64>>>>,
    related: Rc<Rows<Card, CardRow>>,
    discography: Rc<Rows<Release, CardRow>>,
    appears_on: Rc<Rows<Release, CardRow>>,
    /// The group on the page with all releases.
    all_of: Cell<Option<ReleaseGroup>>,
    all: Rc<Rows<Release, CardRow>>,
    by_name: Cell<bool>,
}

impl ArtistState {
    pub fn new(shared: &Rc<Shared>) -> Self {
        let songs = || {
            let shared = Rc::clone(shared);
            Rc::new(Rows::new(move |track: &Track| {
                shared.song_row(track, clock(track.duration_ms))
            }))
        };
        let releases = |detail: fn(&Shared, &Card) -> String| {
            let shared = Rc::clone(shared);
            Rc::new(Rows::new(move |release: &Release| CardRow {
                detail: detail(&shared, &release.album).into(),
                ..shared.card_row(&release.album, |sizes| sizes.card)
            }))
        };
        let plays: Rc<RefCell<Rc<HashMap<String, u64>>>> = Rc::default();
        let counted_songs = {
            let (shared, plays) = (Rc::clone(shared), Rc::clone(&plays));
            Rc::new(Rows::new(move |track: &Track| {
                let count = plays.borrow().get(&track.uri).copied();
                SongRow {
                    plays: count.map(grouped).unwrap_or_default().into(),
                    ..shared.song_row(track, clock(track.duration_ms))
                }
            }))
        };
        let related = {
            let shared = Rc::clone(shared);
            Rc::new(Rows::new(move |card: &Card| {
                shared.card_row(card, |sizes| sizes.card)
            }))
        };
        Self {
            open: RefCell::default(),
            recent: RefCell::default(),
            epoch: Cell::new(0),
            slow: Timer::default(),
            songs: counted_songs,
            top_songs: songs(),
            plays,
            related,
            discography: releases(|_, card| kind_and_year(card)),
            appears_on: releases(Shared::card_detail),
            all_of: Cell::new(None),
            all: releases(|_, card| kind_and_year(card)),
            by_name: Cell::new(false),
        }
    }

    /// Finds the open artist or one of the releases.
    pub fn card(&self, uri: &str) -> Option<Rc<Card>> {
        let open = self.open.borrow();
        let profile = open.as_ref()?;
        let artist = profile.card.as_ref().filter(|card| card.uri == uri);
        let artist = artist.or_else(|| profile.extra.related.iter().find(|card| card.uri == uri));
        artist.cloned().or_else(|| {
            let mut releases = profile.shelves.iter().flat_map(|shelf| &shelf.releases);
            let release = releases.find(|release| release.album.uri == uri)?;
            Some(Rc::new(release.album.clone()))
        })
    }

    pub fn track(&self, uri: &str) -> Option<Track> {
        let find = |rows: &Rows<Track, SongRow>| {
            let songs = rows.items();
            let song = songs.iter().find(|song| song.uri == uri);
            song.map(|song| Track::clone(song))
        };
        find(&self.songs).or_else(|| find(&self.top_songs))
    }

    pub fn refresh_songs(&self, matches: impl Fn(&Track) -> bool) {
        self.songs.refresh(&matches);
        self.top_songs.refresh(&matches);
    }

    pub fn refresh_cards(&self, matches: impl Fn(&Card) -> bool) {
        for rows in [&self.discography, &self.appears_on, &self.all] {
            rows.refresh(|release| matches(&release.album));
        }
        self.related.refresh(matches);
    }

    fn id(&self) -> Option<String> {
        let open = self.open.borrow();
        open.as_ref().map(|profile| profile.id.clone())
    }

    fn uri(&self) -> Option<String> {
        self.id().map(|id| format!("spotify:artist:{id}"))
    }

    /// Forgets the open artist and the ones before.
    pub fn clear(&self) {
        self.open.take();
        self.recent.borrow_mut().clear();
        self.slow.stop();
        self.all_of.set(None);
        self.show();
    }

    fn next_epoch(&self) -> u32 {
        self.epoch.set(self.epoch.get() + 1);
        self.epoch.get()
    }

    fn blank(&self, id: String, card: Option<Rc<Card>>) -> Profile {
        Profile {
            id,
            card,
            asked: None,
            failed: false,
            facts: None,
            songs: None,
            extra: Extra::default(),
            top_songs: None,
            shelves: std::array::from_fn(|_| Shelf {
                pages: Pager::starting_at(self.next_epoch()),
                releases: Vec::new(),
                checking: None,
            }),
            tab: None,
            scroll: 0.0,
        }
    }

    /// Remembers the open artist before another one takes their place.
    fn keep(&self, scroll: f32) {
        if let Some(profile) = self.open.take()
            && profile.card.is_some()
        {
            let profile = Profile {
                scroll,
                asked: None,
                ..profile
            };
            let id = profile.id.clone();
            self.recent.borrow_mut().put(id, profile);
        }
    }

    /// Changes an artist who is open or was open lately. Returns false for anyone else.
    fn change(&self, id: &str, change: impl FnOnce(&mut Profile)) -> bool {
        let mut open = self.open.borrow_mut();
        let mut recent = self.recent.borrow_mut();
        let profile = match open.as_mut().filter(|profile| profile.id == id) {
            Some(profile) => Some(profile),
            None => recent.get_mut(&id.to_owned()),
        };
        let found = profile.is_some();
        if let Some(profile) = profile {
            change(profile);
        }
        found
    }

    /// Fills the lists with what is known about the open artist.
    fn show(&self) {
        let open = self.open.borrow();
        let profile = open.as_ref();
        let songs = |songs: Option<&Vec<Rc<Track>>>| songs.cloned().unwrap_or_default();
        let extra = profile.map(|p| &p.extra);
        *self.plays.borrow_mut() = extra.map(|e| Rc::clone(&e.plays)).unwrap_or_default();
        let popular = extra.map(|e| &e.popular).filter(|found| !found.is_empty());
        self.songs
            .show(songs(popular.or(profile.and_then(|p| p.songs.as_ref()))));
        self.related
            .show(extra.map(|e| e.related.clone()).unwrap_or_default());
        self.top_songs
            .show(songs(profile.and_then(|p| p.top_songs.as_ref())));
        let releases = |group: Option<ReleaseGroup>| {
            let shelf = profile.zip(group).map(|(p, group)| p.shelf(group));
            shelf.map_or_else(Vec::new, |shelf| shelf.releases.clone())
        };
        self.discography
            .show(releases(profile.map(Profile::open_tab)));
        self.appears_on
            .show(releases(Some(ReleaseGroup::AppearsOn)));

        let mut all = releases(self.all_of.get());
        let is_complete = profile
            .zip(self.all_of.get())
            .is_some_and(|(profile, group)| !profile.shelf(group).pages.has_more());
        if is_complete {
            sort(&mut all, self.by_name.get());
        }
        self.all.show(all);
    }
}

/// Sorts by name, or by date with the newest first.
fn sort(releases: &mut [Rc<Release>], by_name: bool) {
    if by_name {
        releases.sort_by_cached_key(|release| release.album.name.to_lowercase());
    } else {
        releases.sort_by(|a, b| b.date.cmp(&a.date));
    }
}

fn kind_of(group: ReleaseGroup) -> ReleaseKind {
    match group {
        ReleaseGroup::Albums => ReleaseKind::Albums,
        ReleaseGroup::Singles => ReleaseKind::Singles,
        ReleaseGroup::Compilations => ReleaseKind::Compilations,
        ReleaseGroup::AppearsOn => ReleaseKind::AppearsOn,
    }
}

fn group_of(kind: ReleaseKind) -> ReleaseGroup {
    match kind {
        ReleaseKind::Albums => ReleaseGroup::Albums,
        ReleaseKind::Singles => ReleaseGroup::Singles,
        ReleaseKind::Compilations => ReleaseGroup::Compilations,
        ReleaseKind::AppearsOn => ReleaseGroup::AppearsOn,
    }
}

impl Ui {
    pub(super) fn connect_artist(self: &Rc<Self>, window: &AppWindow) {
        let artist = window.global::<Artist>();
        let state = &self.artist;
        artist.set_songs(ModelRc::from(Rc::clone(&state.songs)));
        artist.set_top_songs(ModelRc::from(Rc::clone(&state.top_songs)));
        artist.set_discography(ModelRc::from(Rc::clone(&state.discography)));
        artist.set_appears_on(ModelRc::from(Rc::clone(&state.appears_on)));
        artist.set_related(ModelRc::from(Rc::clone(&state.related)));
        artist.on_need_more(self.on_value(|ui, kind| ui.load_releases(group_of(kind))));
        artist.on_retry(self.on(|ui| ui.retry_artist()));
        artist.on_play(self.on(|ui| {
            let Some(uri) = ui.artist.uri() else { return };
            if ui.shared.is_playing_from(&uri) {
                return ui.toggle();
            }
            ui.play(PlayRequest::Context {
                uri,
                offset_uri: None,
            });
        }));
        artist.on_play_song(self.on_index(|ui, index| {
            if let Some(track) = ui.artist.songs.get(index) {
                ui.play_in_album(&track, None);
            }
        }));
        artist.on_play_top_song(self.on_index(|ui, index| {
            if let Some(track) = ui.artist.top_songs.get(index) {
                ui.play_in_album(&track, None);
            }
        }));
        artist.on_open_in_spotify(self.on(|ui| {
            if let Some(uri) = ui.artist.uri() {
                ui.run(Command::OpenInSpotify(uri));
            }
        }));
        artist.on_open_liked(self.on(|ui| {
            if let Some(id) = ui.artist.id() {
                ui.open_page(Place::LikedBy(id));
            }
        }));
        artist.on_pick_kind(self.on_value(|ui, kind| {
            if let Some(profile) = &mut *ui.artist.open.borrow_mut() {
                profile.tab = Some(group_of(kind));
            }
            ui.show_artist_page();
        }));
        artist.on_show_all(self.on_value(|ui, kind| {
            if let Some(id) = ui.artist.id() {
                ui.open_page(Place::Releases(id, group_of(kind)));
            }
        }));
        self.connect_releases(window);
    }

    fn connect_releases(self: &Rc<Self>, window: &AppWindow) {
        let page = window.global::<Releases>();
        page.set_cards(ModelRc::from(Rc::clone(&self.artist.all)));
        page.on_need_more(self.on(|ui| {
            if let Some(group) = ui.artist.all_of.get() {
                ui.load_releases(group);
            }
        }));
        page.on_retry(self.on(|ui| ui.retry_artist()));
        page.on_sort(self.on_value(|ui, by_name| {
            ui.artist.by_name.set(by_name);
            ui.show_artist_page();
            ui.load_rest_to_sort();
        }));
    }

    /// Shows an artist, at once if they were open lately.
    pub(super) fn show_artist(&self, id: String) {
        if self.artist.id().as_ref() == Some(&id) {
            return self.check_artist();
        }
        let uri = format!("spotify:artist:{id}");
        let card = self.find_card(&uri);
        self.with_window(|window| self.artist.keep(window.global::<Artist>().get_scroll()));
        let known = self.artist.recent.borrow_mut().take(&id);
        let was_open = known.is_some();
        let profile = known.unwrap_or_else(|| self.artist.blank(id, card));
        self.with_window(|window| window.global::<Artist>().set_scroll(profile.scroll));
        self.artist.open.replace(Some(profile));
        self.check_saved(std::iter::once(uri.as_str()));
        if was_open {
            self.artist.slow.stop();
            self.check_artist();
        } else {
            self.show_when_slow(&self.artist.slow, |window, slow| {
                window.global::<Artist>().set_slow(slow);
            });
            self.load_artist();
        }
        self.show_artist_page();
    }

    /// Loads what is missing and looks for new releases.
    fn check_artist(&self) {
        if let Some(profile) = &mut *self.artist.open.borrow_mut() {
            profile.retry();
        }
        self.load_artist();
        let Some(id) = self.artist.id().filter(|_| self.is_signed_in()) else {
            return;
        };
        for group in DISCOGRAPHY {
            let epoch = self.artist.next_epoch();
            let mut asks = false;
            self.artist.change(&id, |profile| {
                let shelf = profile.shelf_mut(group);
                asks = shelf.pages.has_loaded() && shelf.checking.is_none();
                if asks {
                    shelf.checking = Some(epoch);
                }
            });
            if asks {
                self.send(Request::Releases {
                    id: id.clone(),
                    group,
                    offset: 0,
                    epoch,
                });
            }
        }
    }

    /// Loads the parts of the open artist that haven't loaded yet.
    fn load_artist(&self) {
        let Some(id) = self.artist.id().filter(|_| self.is_signed_in()) else {
            return;
        };
        let epoch = self.artist.next_epoch();
        let (mut needs_card, mut needs_top, mut needs_extra) = (false, false, false);
        self.artist.change(&id, |profile| {
            needs_extra = profile.extra.ask();
            // Without songs, the card is loaded again to know the name to search for.
            needs_card =
                profile.asked.is_none() && (profile.card.is_none() || profile.needs_songs());
            if needs_card {
                profile.asked = Some(epoch);
                profile.failed = false;
            }
            needs_top = profile.top_songs.is_none();
        });
        if needs_extra {
            self.send(Request::ArtistExtras(id.clone()));
        }
        if needs_card {
            self.send(Request::Artist {
                id: id.clone(),
                epoch,
            });
        }
        if needs_top {
            self.send(Request::TopSongsBy(id));
        }
        self.load_top_artists();
        for group in DISCOGRAPHY {
            let mut has_loaded = false;
            if let Some(profile) = &*self.artist.open.borrow() {
                has_loaded = profile.shelf(group).pages.has_loaded();
            }
            if !has_loaded {
                self.load_releases(group);
            }
        }
    }

    fn retry_artist(&self) {
        if let Some(profile) = &mut *self.artist.open.borrow_mut() {
            profile.retry();
        }
        self.load_artist();
        let tab = {
            let open = self.artist.open.borrow();
            open.as_ref().map(Profile::open_tab)
        };
        if let Some(group) = self.artist.all_of.get().or(tab) {
            self.load_releases(group);
        }
        self.show_artist_page();
    }

    /// Loads the next releases of a group.
    fn load_releases(&self, group: ReleaseGroup) {
        if !self.is_signed_in() {
            return;
        }
        let (id, request) = {
            let mut open = self.artist.open.borrow_mut();
            let Some(profile) = &mut *open else { return };
            let request = profile.shelf_mut(group).pages.request();
            (profile.id.clone(), request)
        };
        let Some((offset, epoch)) = request else {
            return;
        };
        self.send(Request::Releases {
            id,
            group,
            offset,
            epoch,
        });
        self.show_artist_page();
    }

    pub(super) fn artist_arrived(&self, epoch: u32, detail: Result<Box<ArtistDetail>>) {
        let id = match &detail {
            Ok(detail) => Some(detail.card.id.clone()),
            Err(_) => self.artist.id(),
        };
        let Some(id) = id else { return };
        let mut arrived = false;
        let mut name = None;
        let mut error = None;
        self.artist.change(&id, |profile| {
            if profile.asked != Some(epoch) {
                return;
            }
            profile.asked = None;
            match detail {
                Ok(detail) => {
                    arrived = true;
                    profile.card = Some(Rc::new(detail.card));
                    name = profile.name_to_search();
                }
                Err(failure) => {
                    profile.failed = true;
                    error = Some(failure);
                }
            }
        });
        if arrived && !self.artist.is_asking_extras(&id) {
            self.artist.slow.stop();
        }
        if let Some(name) = name {
            self.send(Request::ArtistSongs { id, name });
        }
        if let Some(error) = error {
            self.artist.slow.stop();
            self.report(&error);
        }
        self.show_artist_page();
    }

    /// Leaves the songs out after an error, until the artist is opened again.
    pub(super) fn artist_songs_arrived(&self, id: &str, songs: Result<Vec<Track>>) {
        let Ok(songs) = songs else { return };
        self.check_saved(songs.iter().map(|song| song.uri.as_str()));
        let songs = songs.into_iter().map(Rc::new).collect();
        if self
            .artist
            .change(id, |profile| profile.songs = Some(songs))
        {
            self.show_artist_page();
        }
    }

    pub(super) fn top_songs_by_arrived(&self, id: &str, songs: Result<Vec<Track>>) {
        let Ok(songs) = songs else { return };
        self.check_saved(songs.iter().map(|song| song.uri.as_str()));
        let songs = songs.into_iter().map(Rc::new).collect();
        if self.artist.change(id, |p| p.top_songs = Some(songs)) {
            self.show_artist_page();
        }
    }

    pub(super) fn releases_arrived(
        &self,
        id: &str,
        group: ReleaseGroup,
        epoch: u32,
        page: Result<Page<Release>>,
    ) {
        let mut needs_facts = false;
        let found = self.artist.change(id, |profile| {
            let shelf = profile.shelf_mut(group);
            if shelf.checking == Some(epoch) {
                shelf.checking = None;
                // The releases on show can still be used after an error.
                if let Ok(page) = page {
                    shelf.add_new(page.items);
                }
            } else if let Some(Ok(releases)) = shelf.pages.accept(epoch, page) {
                shelf.releases.extend(releases.into_iter().map(Rc::new));
            }
            // The facts use the same first pages, which are in the cache by then.
            let mut counted = [ReleaseGroup::Albums, ReleaseGroup::Singles].into_iter();
            needs_facts = profile.facts.is_none()
                && counted.all(|group| profile.shelf(group).pages.has_loaded());
        });
        if !found {
            return;
        }
        if needs_facts {
            self.send(Request::ArtistFacts(id.to_owned()));
        }
        self.show_artist_page();
        self.load_rest_to_sort();
    }

    /// Loads all releases one page at a time, if they are to be sorted by name.
    fn load_rest_to_sort(&self) {
        if let Some(group) = self
            .artist
            .all_of
            .get()
            .filter(|_| self.artist.by_name.get())
        {
            self.load_releases(group);
        }
    }

    pub(super) fn learn_artist_facts(&self, id: &str, facts: ArtistFacts) {
        if self
            .artist
            .change(id, |profile| profile.facts = Some(facts))
        {
            self.show_artist_page();
        }
    }

    /// Shows every release of one group.
    pub(super) fn show_all_releases(&self, group: ReleaseGroup) {
        self.artist.all_of.set(Some(group));
        self.artist.by_name.set(false);
        self.load_releases_once(group);
        self.show_artist_page();
    }

    fn load_releases_once(&self, group: ReleaseGroup) {
        let has_loaded = {
            let open = self.artist.open.borrow();
            open.as_ref()
                .is_some_and(|profile| profile.shelf(group).pages.has_loaded())
        };
        if !has_loaded {
            self.load_releases(group);
        }
    }

    pub(super) fn show_artist_page(&self) {
        self.artist.show();
        let open = self.artist.open.borrow();
        let place = open.as_ref().and_then(|p| self.now.top_place(&p.id));
        self.with_window(|window| {
            let artist = window.global::<Artist>();
            let card = open.as_ref().and_then(|profile| profile.card.as_ref());
            artist.set_uri(self.artist.uri().unwrap_or_default().into());
            artist.set_name(card.map(|card| (&card.name).into()).unwrap_or_default());
            let facts = open.as_ref().map(|profile| profile.facts_line(place));
            artist.set_facts(facts.unwrap_or_default().into());
            artist.set_loading(open.as_ref().is_some_and(|p| p.asked.is_some()));
            let extra = open.as_ref().map(|p| &p.extra);
            artist.set_popular(extra.is_some_and(|e| !e.popular.is_empty()));
            artist.set_songs_pending(
                open.as_ref()
                    .is_some_and(|p| p.extra.asking && p.needs_songs()),
            );
            artist.set_failed(open.as_ref().is_some_and(|p| p.failed));

            let tabs = open.as_ref().map(Profile::tabs).unwrap_or_default();
            let kinds: Vec<_> = tabs.into_iter().map(kind_of).collect();
            artist.set_kinds(ModelRc::new(VecModel::from(kinds)));
            let tab = open.as_ref().map(Profile::open_tab);
            artist.set_kind(kind_of(tab.unwrap_or(ReleaseGroup::Albums)));
            let shelf = open.as_ref().zip(tab).map(|(p, tab)| p.shelf(tab));
            artist.set_discography_loading(shelf.is_some_and(|s| s.pages.is_loading()));
            artist.set_discography_failed(shelf.is_some_and(|s| s.pages.has_failed()));

            let page = window.global::<Releases>();
            let group = self.artist.all_of.get().unwrap_or(ReleaseGroup::Albums);
            let shelf = open.as_ref().map(|profile| profile.shelf(group));
            let has_more = shelf.is_some_and(|shelf| shelf.pages.has_more());
            page.set_kind(kind_of(group));
            page.set_by_name(self.artist.by_name.get());
            page.set_sorting(self.artist.by_name.get() && has_more);
            page.set_loading(shelf.is_some_and(|shelf| shelf.pages.is_loading()));
            page.set_failed(shelf.is_some_and(|shelf| shelf.pages.has_failed()));
        });
        drop(open);
        self.show_artist_picture();
        self.show_artist_liked();
        self.show_followed();
        self.show_artist_playing();
    }

    pub(super) fn show_artist_picture(&self) {
        let open = self.artist.open.borrow();
        let card = open.as_ref().and_then(|profile| profile.card.as_ref());
        let url = card.and_then(|card| card.image_url.as_deref());
        let offered = card.map_or(&[][..], |card| &card.image_sizes);
        let art = |side| self.shared.art(url, offered, side, Shape::Whole);
        let large = art(|sizes| sizes.page);
        let small = art(|sizes| sizes.portrait);
        let limit = offered.iter().map(|size| size.side).max().unwrap_or(0);
        self.with_window(|window| {
            let artist = window.global::<Artist>();
            artist.set_picture(large.image);
            artist.set_tint(large.tint);
            artist.set_portrait(small.image);
            artist.set_picture_limit(limit as f32 / self.shared.sizes.get().scale);
        });
    }

    /// Shows how many of the artist's songs the user likes, once all are known.
    pub(super) fn show_artist_liked(&self) {
        let id = self.artist.id();
        if id.is_some() {
            self.need_liked();
        }
        let liked = id.and_then(|id| self.liked.count_by(&id));
        let liked = liked.map_or(-1, |count| i32::try_from(count).unwrap_or(i32::MAX));
        self.with_window(|window| window.global::<Artist>().set_liked(liked));
    }

    pub(super) fn show_followed(&self) {
        let Some(uri) = self.artist.uri() else { return };
        let saved = self.shared.saved_state(&uri);
        self.with_window(|window| window.global::<Artist>().set_followed(saved));
    }

    pub(super) fn show_artist_playing(&self) {
        let uri = self.artist.uri();
        let playing = uri.is_some_and(|uri| self.shared.is_playing_from(&uri)) && self.is_playing();
        self.with_window(|window| window.global::<Artist>().set_playing(playing));
    }
}
