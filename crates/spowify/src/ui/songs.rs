//! Handles the page for playlists, albums and Liked songs.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use slint::{ComponentHandle, Image, ModelRc, SharedString, Timer, TimerMode, VecModel};
use spowify_core::error::Result;
use spowify_core::model::{ImageSize, Track};
use spowify_core::spotify::{
    AlbumDetail, Card, Page, PlayRequest, PlaylistDetail, Profile, TrackRow,
};

use super::editing::Edits;
use super::shared::{Shared, Sizes, album_kind, link};
use super::{Ui, initial};
use crate::backend::{Command, Plays};
use crate::controller::{Request, Source, album_rows};
use crate::covers::Shape;
use crate::filters::SongFilter;
use crate::format::{clock, grouped, hours_and_minutes, plain_text, songs};
use crate::library::{Pager, play_from};
use crate::links;
use crate::lookahead::LookAhead;
use crate::models::Rows;
use crate::recent::Recent;
use crate::{AppWindow, NameLink, Order, Saved, SongRow, Songs};

/// How often to choose which covers to load ahead while the page scrolls.
const LOOK_AHEAD_EVERY: Duration = Duration::from_millis(100);

/// The details of the playlist or album, without its songs.
#[derive(Default)]
pub struct About {
    pub uri: String,
    title: String,
    description: String,
    owner: String,
    /// Empty if the owner's profile is unknown.
    owner_uri: String,
    /// The user ID of a playlist's owner, or empty.
    owner_id: String,
    /// True if the user made the playlist.
    owned: bool,
    image_url: Option<String>,
    image_sizes: Vec<ImageSize>,
    pub editable: bool,
    /// `None` until the playlist has loaded.
    public: Option<bool>,
    song_count: Option<u32>,
    /// True if Spotify doesn't let the app read the songs.
    hidden: bool,
    /// The album, once something about it is known.
    album: Option<Rc<Card>>,
    artists: Vec<NameLink>,
    /// True if only the URI was known, so that every line keeps its place.
    opened_blank: bool,
}

/// An opened playlist, album or Liked songs.
#[derive(Default)]
pub struct List {
    pub about: About,
    /// All loaded songs in their original order.
    pub all: Vec<Rc<TrackRow>>,
    pub pages: Pager,
    pub filter: SongFilter,
    pub edits: Edits,
    /// How often each song of an album was played. `None` until known.
    plays: Option<Arc<Plays>>,
    /// The version of the playlist these songs are from, if known.
    snapshot: String,
    /// The epoch of the request that checks whether the songs have changed.
    pub checking: Option<u32>,
    /// The changed songs, until as many have loaded as are on show.
    pub newer: Option<Newer>,
    selected: i32,
    scroll: f32,
}

pub struct Newer {
    all: Vec<Rc<TrackRow>>,
    pages: Pager,
    snapshot: String,
}

impl List {
    fn is_same(&self, snapshot: &str, page: &Page<TrackRow>) -> bool {
        if !snapshot.is_empty() {
            return snapshot == self.snapshot;
        }
        page.total == self.pages.total()
            && page.items.len() <= self.all.len()
            && page
                .items
                .iter()
                .zip(&self.all)
                .all(|(new, old)| new.track.uri == old.track.uri)
    }

    /// Adds a song at the end.
    fn add(&mut self, track: Option<Track>) {
        // The new song will arrive with the last page.
        if !self.pages.has_more()
            && let Some(track) = track
        {
            self.all.push(Rc::new(TrackRow {
                track,
                added_at: None,
                position: self.pages.total(),
            }));
        }
        self.pages.grew(1);
    }

    fn add_first(&mut self, track: Track) {
        self.all.insert(
            0,
            Rc::new(TrackRow {
                track,
                added_at: None,
                position: 0,
            }),
        );
        self.pages.inserted_at_start();
    }

    fn remove(&mut self, uri: &str) {
        let before = self.all.len();
        self.all.retain(|row| row.track.uri != uri);
        let removed = u32::try_from(before - self.all.len()).unwrap_or(0);
        self.pages.shrank(removed);
    }

    /// Formats the number of songs, with the total length once known.
    fn summary(&self) -> String {
        let about = &self.about;
        let total = if self.all.is_empty() {
            about.song_count
        } else {
            Some(self.pages.total())
        };
        let mut text = total.map(songs).unwrap_or_default();
        if !self.pages.has_more() && !self.all.is_empty() {
            let length = self.all.iter().map(|row| row.track.duration_ms).sum();
            text = format!("{text}, {}", hours_and_minutes(length));
        } else if self.filter.needs_everything() {
            text = format!("{text}, {} loaded", self.all.len());
        }
        let year = about.album.as_ref().and_then(|a| a.release_year.clone());
        if let Some(year) = year {
            let dot = if text.is_empty() { "" } else { " \u{b7} " };
            text = format!("{year}{dot}{text}");
        }
        let after_name = !about.owner.is_empty() || !about.artists.is_empty();
        if after_name && !text.is_empty() {
            format!("\u{b7} {text}")
        } else {
            text
        }
    }
}

pub struct SongsState {
    source: RefCell<Option<Source>>,
    pub list: RefCell<List>,
    /// Pages that were open before, with their songs.
    recent: RefCell<Recent<Source, List>>,
    /// The last epoch used, shared by all lists.
    epoch: Cell<u32>,
    /// Shows the placeholders if the songs take long.
    slow: Timer,
    pub rows: Rc<Rows<TrackRow, SongRow>>,
    /// The open list's play counts, shared with `rows`.
    plays: Rc<RefCell<Option<Arc<Plays>>>>,
    /// The rows on screen.
    visible: RefCell<Range<usize>>,
    ahead: RefCell<LookAhead>,
    /// Runs while the page scrolls, to load covers ahead.
    look_ahead: Timer,
    /// The addresses of other owners' pictures by user ID. `None` until one is known.
    owner_pictures: RefCell<HashMap<String, Option<String>>>,
}

impl SongsState {
    pub fn new(shared: &Rc<Shared>) -> Self {
        let shared = Rc::clone(shared);
        let plays: Rc<RefCell<Option<Arc<Plays>>>> = Rc::default();
        let open_plays = Rc::clone(&plays);
        Self {
            source: RefCell::default(),
            list: RefCell::default(),
            recent: RefCell::default(),
            epoch: Cell::new(0),
            slow: Timer::default(),
            rows: Rc::new(Rows::new(move |row: &TrackRow| {
                let plays = open_plays.borrow();
                let count = plays.as_ref().and_then(|plays| plays.get(&row.track.uri));
                SongRow {
                    plays: count.copied().map(grouped).unwrap_or_default().into(),
                    ..shared.song_row(&row.track, clock(row.track.duration_ms))
                }
            })),
            plays,
            visible: RefCell::default(),
            ahead: RefCell::default(),
            look_ahead: Timer::default(),
            owner_pictures: RefCell::default(),
        }
    }

    pub fn source(&self) -> Option<Source> {
        self.source.borrow().clone()
    }

    pub fn playlist_id(&self) -> Option<String> {
        match self.source.borrow().as_ref()? {
            Source::Playlist(id) => Some(id.clone()),
            Source::Liked | Source::Album(_) | Source::LikedBy(_) => None,
        }
    }

    pub fn uri(&self) -> String {
        self.list.borrow().about.uri.clone()
    }

    pub fn album(&self, uri: &str) -> Option<Rc<Card>> {
        let list = self.list.borrow();
        list.about.album.clone().filter(|card| card.uri == uri)
    }

    pub fn details(&self) -> (String, String) {
        let about = &self.list.borrow().about;
        (about.title.clone(), about.description.clone())
    }

    pub fn holds(&self, uri: &str) -> bool {
        let list = self.list.borrow();
        list.all.iter().any(|row| row.track.uri == uri)
    }

    pub fn track(&self, uri: &str) -> Option<Track> {
        let list = self.list.borrow();
        let row = list.all.iter().find(|row| row.track.uri == uri)?;
        Some(row.track.clone())
    }

    pub fn show(&self) {
        let list = self.list.borrow();
        self.plays.replace(list.plays.clone());
        self.rows.show(list.filter.apply(&list.all));
    }

    /// Forgets the open page and the ones before it.
    pub fn clear(&self) {
        self.source.take();
        self.recent.borrow_mut().clear();
        self.slow.stop();
        self.owner_pictures.borrow_mut().clear();
        self.list.replace(self.blank_list());
        self.show();
    }

    pub fn next_epoch(&self) -> u32 {
        self.epoch.set(self.epoch.get() + 1);
        self.epoch.get()
    }

    fn blank_list(&self) -> List {
        List {
            pages: Pager::starting_at(self.next_epoch()),
            ..List::default()
        }
    }

    fn forget_songs(&self) {
        let mut list = self.list.borrow_mut();
        *list = List {
            about: std::mem::take(&mut list.about),
            filter: std::mem::take(&mut list.filter),
            plays: list.plays.take(),
            ..self.blank_list()
        };
        drop(list);
        self.show();
    }
}

impl Ui {
    pub(super) fn connect_songs(self: &Rc<Self>, window: &AppWindow) {
        let page = window.global::<Songs>();
        page.set_rows(ModelRc::from(Rc::clone(&self.songs.rows)));
        page.on_activate(self.on_index(|ui, index| ui.play_song(index)));
        page.on_need_more(self.on(|ui| ui.load_songs()));
        page.on_retry(self.on(|ui| {
            ui.songs.list.borrow_mut().pages.retry();
            ui.load_songs();
        }));
        page.on_play(self.on(|ui| ui.play_page()));
        page.on_open_in_spotify(self.on(|ui| {
            ui.run(Command::OpenInSpotify(ui.songs.uri()));
        }));
        page.on_pick_order(self.on_value(|ui, order: Order| {
            ui.change_song_filter(|filter| filter.order = order);
        }));
        page.on_search(self.on_value(|ui, text: SharedString| {
            ui.change_song_filter(|filter| filter.text = text.into());
        }));
        page.on_open_owner(self.on(|ui| {
            let uri = ui.songs.list.borrow().about.owner_uri.clone();
            ui.run(Command::OpenInSpotify(uri));
        }));
        page.on_share(self.on(|ui| ui.copy_link(&ui.songs.uri())));
        page.on_change_picture(self.on(|ui| {
            if let Some(id) = ui.songs.playlist_id() {
                ui.change_picture(&id);
            }
        }));
        let ui = Rc::clone(self);
        page.on_shift(move |index, by| {
            if let Ok(index) = usize::try_from(index) {
                ui.shift_song(index, by);
            }
        });
        let ui = Rc::downgrade(self);
        page.on_scrolled(move |first, count| {
            let Some(strong) = ui.upgrade() else { return };
            let row = |n: i32| usize::try_from(n).unwrap_or(0);
            strong
                .songs
                .visible
                .replace(row(first)..row(first) + row(count));
            strong.look_ahead_soon();
        });
    }

    /// Shows a playlist, album or Liked songs, at once if it was open lately.
    pub(super) fn show_songs_of(&self, source: Source) {
        if self.songs.source().as_ref() == Some(&source) {
            return self.check_songs();
        }
        self.keep_songs();
        // Pictures that didn't load are asked for again.
        let mut pictures = self.songs.owner_pictures.borrow_mut();
        pictures.retain(|_, url| url.is_some());
        drop(pictures);
        let known = self.songs.recent.borrow_mut().take(&source);
        let was_open = known.is_some();
        let mut list = known.unwrap_or_else(|| List {
            about: self.about(&source),
            ..self.songs.blank_list()
        });
        if let Source::LikedBy(id) = &source {
            list.all = self.liked.songs_by(id).unwrap_or(list.all);
            let count = u32::try_from(list.all.len()).unwrap_or(u32::MAX);
            list.pages = Pager::complete(self.songs.next_epoch(), count);
        }
        if let Source::Album(_) = source {
            self.check_saved(std::iter::once(list.about.uri.as_str()));
        }
        *self.songs.source.borrow_mut() = Some(source);
        *self.songs.list.borrow_mut() = list;
        self.songs.show();
        self.with_window(|window| {
            let list = self.songs.list.borrow();
            let page = window.global::<Songs>();
            page.set_selected(list.selected);
            page.set_scroll(list.scroll);
            page.set_order(list.filter.order);
            page.set_text((&list.filter.text).into());
            page.set_searching(!list.filter.text.is_empty());
        });
        if was_open {
            self.songs.slow.stop();
            self.check_songs();
        } else {
            self.show_when_slow(&self.songs.slow, |window, slow| {
                window.global::<Songs>().set_slow(slow);
            });
            self.load_songs();
        }
        self.load_album_plays();
        self.show_songs_page();
    }

    /// Asks for the open album's play counts, unless they are known.
    fn load_album_plays(&self) {
        if let Some(Source::Album(id)) = self.songs.source()
            && self.songs.list.borrow().plays.is_none()
        {
            self.send(Request::AlbumPlays(id));
        }
    }

    pub(super) fn album_plays_arrived(&self, id: &str, found: Option<Arc<Plays>>) {
        let is_open =
            matches!(&*self.songs.source.borrow(), Some(Source::Album(open)) if open == id);
        if !is_open || found.is_none() {
            return;
        }
        self.songs.list.borrow_mut().plays = found;
        self.songs.show();
        self.songs.rows.refresh(|_| true);
        self.show_songs_page();
    }

    /// Remembers the open page before another one takes its place.
    fn keep_songs(&self) {
        let Some(source) = self.songs.source.take() else {
            return;
        };
        let mut list = self.songs.list.take();
        if !list.pages.has_loaded() {
            return;
        }
        list.pages.interrupt(self.songs.next_epoch());
        list.checking = None;
        list.newer = None;
        self.with_window(|window| {
            let page = window.global::<Songs>();
            list.selected = page.get_selected();
            list.scroll = page.get_scroll();
        });
        self.songs.recent.borrow_mut().put(source, list);
    }

    pub(super) fn reload_songs(&self) {
        if self.songs.list.borrow().edits.is_empty() {
            self.songs.forget_songs();
            self.load_songs();
        }
    }

    /// Returns what is already known about a page before it loads.
    fn about(&self, source: &Source) -> About {
        let uri = match source {
            Source::Liked => {
                return About {
                    uri: links::LIKED.into(),
                    title: "Liked songs".into(),
                    owner: self.profile_name(),
                    owner_uri: self.profile_uri().unwrap_or_default(),
                    song_count: self.shared.liked_count.get(),
                    ..About::default()
                };
            }
            Source::LikedBy(id) => {
                let artist = self.find_card(&format!("spotify:artist:{id}"));
                return About {
                    uri: links::liked_by(id),
                    owner: self.profile_name(),
                    owner_uri: self.profile_uri().unwrap_or_default(),
                    ..artist.map_or_else(About::default, |card| About {
                        title: card.name.clone(),
                        image_url: card.image_url.clone(),
                        image_sizes: card.image_sizes.clone(),
                        ..About::default()
                    })
                };
            }
            Source::Playlist(id) => format!("spotify:playlist:{id}"),
            Source::Album(id) => format!("spotify:album:{id}"),
        };
        match (self.find_card(&uri), source) {
            (Some(card), Source::Album(_)) => about_album(card),
            (Some(card), _) => about_playlist(&card),
            (None, _) => About {
                uri,
                opened_blank: matches!(source, Source::Playlist(_)),
                ..About::default()
            },
        }
    }

    /// Loads covers ahead after a short pause, unless that is already planned.
    fn look_ahead_soon(self: &Rc<Self>) {
        let timer = &self.songs.look_ahead;
        if timer.running() {
            return;
        }
        let ui = Rc::downgrade(self);
        timer.start(TimerMode::SingleShot, LOOK_AHEAD_EVERY, move || {
            if let Some(ui) = ui.upgrade() {
                ui.look_ahead();
            }
        });
    }

    fn look_ahead(self: &Rc<Self>) {
        let rows = self.songs.rows.items();
        let visible = self.songs.visible.borrow();
        let soon = self.songs.ahead.borrow_mut().step(&visible, rows.len());
        let is_fast = soon.is_none();
        let on_screen = rows.iter().skip(visible.start).take(visible.len());
        self.shared.look_ahead(
            on_screen.map(|row| &row.track),
            soon.iter().flatten().map(|index| &rows[*index].track),
        );
        if is_fast {
            self.look_ahead_soon();
        }
    }

    fn change_song_filter(&self, change: impl FnOnce(&mut SongFilter)) {
        change(&mut self.songs.list.borrow_mut().filter);
        self.songs.show();
        let needs_everything = {
            let list = self.songs.list.borrow();
            self.with_window(|window| {
                let page = window.global::<Songs>();
                page.set_order(list.filter.order);
                page.set_text((&list.filter.text).into());
                page.set_selected(0);
            });
            list.filter.needs_everything()
        };
        if needs_everything {
            self.load_songs();
        }
        self.show_songs_page();
    }

    pub(super) fn load_songs(&self) {
        if !self.is_signed_in() {
            return;
        }
        let Some(source) = self.songs.source() else {
            return;
        };
        let request = {
            let mut list = self.songs.list.borrow_mut();
            if list.edits.moves_pages() {
                list.edits.held_page = true;
                return;
            }
            list.pages.request()
        };
        let Some((offset, epoch)) = request else {
            return;
        };
        self.request_songs(source, offset, epoch);
        self.show_songs_page();
    }

    fn request_songs(&self, source: Source, offset: u32, epoch: u32) {
        self.send(match source {
            Source::Playlist(id) if offset == 0 => Request::Playlist { id, epoch },
            Source::Album(id) if offset == 0 => Request::Album { id, epoch },
            source => Request::Songs {
                source,
                offset,
                epoch,
            },
        });
    }

    /// Loads the first page again to see whether anything has changed.
    pub(super) fn check_songs(&self) {
        let Some(source) = self.songs.source() else {
            return;
        };
        if matches!(source, Source::LikedBy(_)) {
            return;
        }
        let mut list = self.songs.list.borrow_mut();
        let busy = list.checking.is_some() || list.newer.is_some() || !list.edits.is_empty();
        if !self.is_signed_in() || !list.pages.has_loaded() || busy {
            return;
        }
        let epoch = self.songs.next_epoch();
        list.checking = Some(epoch);
        self.request_songs(source, 0, epoch);
    }

    pub(super) fn playlist_arrived(&self, epoch: u32, detail: Result<Box<PlaylistDetail>>) {
        let page = detail.map(|detail| {
            let detail = *detail;
            let hidden = detail.tracks.is_none();
            let about = About {
                description: plain_text(&detail.description),
                owner: detail.owner_name,
                editable: detail.editable && !hidden,
                public: Some(detail.public),
                hidden,
                ..about_playlist(&detail.card)
            };
            let tracks = detail.tracks.unwrap_or(Page {
                items: Vec::new(),
                total: detail.card.song_count.unwrap_or(0),
                next_offset: None,
            });
            (about, detail.snapshot_id, tracks)
        });
        self.first_page_arrived(epoch, page);
    }

    pub(super) fn album_arrived(&self, epoch: u32, detail: Result<Box<AlbumDetail>>) {
        let page = detail.map(|detail| {
            let about = About {
                artists: detail.artists.iter().map(link).collect(),
                ..about_album(Rc::new(detail.card))
            };
            (about, String::new(), album_rows(detail.tracks, 0))
        });
        self.first_page_arrived(epoch, page);
    }

    fn first_page_arrived(&self, epoch: u32, page: Result<(About, String, Page<TrackRow>)>) {
        let checking = {
            let list = self.songs.list.borrow_mut();
            let checking = list.checking == Some(epoch);
            if !checking && !list.pages.is_current(epoch) {
                return;
            }
            checking
        };
        let page = page.map(|(about, snapshot, page)| {
            let mut list = self.songs.list.borrow_mut();
            list.about = About {
                opened_blank: list.about.opened_blank,
                ..about
            };
            if !checking {
                list.snapshot.clone_from(&snapshot);
            }
            (snapshot, page)
        });
        if checking {
            self.songs_checked(page);
        } else {
            self.songs_arrived(epoch, page.map(|(_, page)| page));
        }
    }

    pub(super) fn songs_arrived(&self, epoch: u32, page: Result<Page<TrackRow>>) {
        let is_newer = {
            let list = self.songs.list.borrow();
            if list.checking == Some(epoch) {
                drop(list);
                return self.songs_checked(page.map(|page| (String::new(), page)));
            }
            let newer = list.newer.as_ref();
            newer.is_some_and(|newer| newer.pages.is_current(epoch))
        };
        if is_newer {
            return self.newer_songs_arrived(epoch, page);
        }
        let accepted = self.songs.list.borrow_mut().pages.accept(epoch, page);
        let Some(rows) = accepted else {
            return;
        };
        self.songs.slow.stop();
        match rows {
            Ok(rows) => {
                self.learn_saved(&rows);
                let before = self.songs.rows.items().len();
                let needs_everything = {
                    let mut list = self.songs.list.borrow_mut();
                    list.all.extend(rows.into_iter().map(Rc::new));
                    list.filter.needs_everything()
                };
                self.songs.show();
                // The list only asks for more when its length changes.
                let same_length = self.songs.rows.items().len() == before;
                if same_length || needs_everything {
                    self.load_songs();
                }
            }
            Err(error) => self.report(&error),
        }
        self.show_songs_page();
    }

    /// Compares the songs on show with the first page of the current ones.
    fn songs_checked(&self, page: Result<(String, Page<TrackRow>)>) {
        let mut list = self.songs.list.borrow_mut();
        list.checking = None;
        let Ok((snapshot, page)) = page else {
            drop(list);
            return self.show_songs_page();
        };
        if list.is_same(&snapshot, &page) {
            list.edits.is_stale = false;
        } else {
            let mut pages = Pager::starting_at(self.songs.next_epoch());
            let request = pages.request();
            list.newer = Some(Newer {
                all: Vec::new(),
                pages,
                snapshot,
            });
            drop(list);
            if let Some((_, epoch)) = request {
                self.newer_songs_arrived(epoch, Ok(page));
            }
            return;
        }
        drop(list);
        self.show_songs_page();
    }

    /// Collects the changed songs until they fill the page as before.
    fn newer_songs_arrived(&self, epoch: u32, page: Result<Page<TrackRow>>) {
        let Some(source) = self.songs.source() else {
            return;
        };
        let mut open = self.songs.list.borrow_mut();
        let list = &mut *open;
        let Some(newer) = &mut list.newer else {
            return;
        };
        let Some(Ok(rows)) = newer.pages.accept(epoch, page) else {
            // Spotify's version is newer than the songs on show.
            list.newer = None;
            list.edits.is_stale = true;
            return;
        };
        self.learn_saved(&rows);
        newer.all.extend(rows.into_iter().map(Rc::new));
        if newer.all.len() < list.all.len()
            && let Some((offset, epoch)) = newer.pages.request()
        {
            return self.request_songs(source, offset, epoch);
        }
        if let Some(newer) = list.newer.take() {
            list.all = newer.all;
            list.pages = newer.pages;
            list.snapshot = newer.snapshot;
            list.edits.is_stale = false;
        }
        let needs_everything = list.filter.needs_everything();
        drop(open);
        self.songs.show();
        if needs_everything {
            self.load_songs();
        }
        self.show_songs_page();
    }

    fn learn_saved(&self, rows: &[TrackRow]) {
        if self.songs.source() == Some(Source::Liked) {
            let mut saved = self.shared.saved.borrow_mut();
            for row in rows {
                saved.set_liked(row.track.uri.clone(), true);
            }
        } else {
            self.check_saved(rows.iter().map(|row| row.track.uri.as_str()));
        }
    }

    pub(super) fn show_songs_page(&self) {
        let list = self.songs.list.borrow();
        let about = &list.about;
        let is_liked = about.uri == links::LIKED;
        let is_album = matches!(*self.songs.source.borrow(), Some(Source::Album(_)));
        let liked_by_artist = matches!(*self.songs.source.borrow(), Some(Source::LikedBy(_)));
        self.with_window(|window| {
            let page = window.global::<Songs>();
            page.set_title((&about.title).into());
            page.set_has_plays(list.plays.as_ref().is_some_and(|plays| !plays.is_empty()));
            let kind = match about.public {
                Some(true) => "Public playlist",
                Some(false) => "Private playlist",
                None if is_liked => "Only you can see this",
                None if liked_by_artist => "Songs you like by",
                None if is_album => album_kind(about.album.as_ref().and_then(|a| a.album_kind)),
                None => "Playlist",
            };
            page.set_kind(kind.into());
            page.set_description((&about.description).into());
            page.set_owner((&about.owner).into());
            page.set_owner_initial(initial(&about.owner));
            page.set_summary(list.summary().into());
            page.set_uri((&about.uri).into());
            page.set_artists(ModelRc::new(VecModel::from(about.artists.clone())));
            page.set_is_liked_songs(is_liked);
            page.set_liked_by_artist(liked_by_artist);
            page.set_is_album(is_album);
            page.set_editable(about.editable);
            page.set_owned(about.owned);
            page.set_can_move(list.can_move());
            page.set_owner_uri((&about.owner_uri).into());
            page.set_opened_blank(about.opened_blank);
            page.set_expected(
                about
                    .song_count
                    .map_or(-1, |count| i32::try_from(count).unwrap_or(i32::MAX)),
            );
            page.set_hidden(about.hidden);
            page.set_loading(list.pages.is_loading());
            page.set_failed(list.pages.has_failed());
        });
        drop(list);
        self.show_page_cover();
        self.show_owner_picture();
        self.show_page_playing();
        self.show_album_saved();
    }

    pub(super) fn show_owner_picture(&self) {
        let (is_own, owner) = {
            let about = &self.songs.list.borrow().about;
            let uri = &about.owner_uri;
            let is_own = !uri.is_empty() && self.profile_uri().as_ref() == Some(uri);
            (is_own, about.owner_id.clone())
        };
        let picture = if is_own {
            self.profile_picture()
        } else if owner.is_empty() {
            Image::default()
        } else {
            self.other_picture(owner)
        };
        self.with_window(|window| window.global::<Songs>().set_owner_picture(picture));
    }

    /// Returns another user's picture, and asks who they are the first time.
    fn other_picture(&self, user: String) -> Image {
        let url = match self.songs.owner_pictures.borrow_mut().entry(user) {
            Entry::Occupied(known) => known.get().clone(),
            Entry::Vacant(unknown) => {
                self.send(Request::UserProfile(unknown.key().clone()));
                unknown.insert(None).clone()
            }
        };
        let art = self
            .shared
            .art(url.as_deref(), &[], |sizes| sizes.profile, Shape::Square);
        art.image
    }

    pub(super) fn user_profile_arrived(&self, id: String, found: Option<Arc<Profile>>) {
        let Some(url) = found.and_then(|profile| profile.image_url.clone()) else {
            return;
        };
        let mut pictures = self.songs.owner_pictures.borrow_mut();
        pictures.insert(id, Some(url));
        drop(pictures);
        self.show_owner_picture();
    }

    pub(super) fn show_album_saved(&self) {
        let saved = match &*self.songs.source.borrow() {
            Some(Source::Album(_)) => self.shared.saved_state(&self.songs.uri()),
            _ => Saved::None,
        };
        self.with_window(|window| window.global::<Songs>().set_saved(saved));
    }

    pub(super) fn show_page_cover(&self) {
        let list = self.songs.list.borrow();
        let about = &list.about;
        let (url, offered) = (about.image_url.as_deref(), &about.image_sizes);
        let side = |sizes: &Sizes| sizes.page;
        // Without a title, the playlist is still loading and may have a picture.
        let is_playlist = matches!(*self.songs.source.borrow(), Some(Source::Playlist(_)));
        let art = if is_playlist && !about.title.is_empty() {
            self.shared.playlist_art(&about.uri, url, offered, side)
        } else {
            self.shared.art(url, offered, side, Shape::Whole)
        };
        self.with_window(|window| {
            let page = window.global::<Songs>();
            page.set_cover(art.image);
            page.set_tint(art.tint);
        });
    }

    fn is_page_playing(&self) -> bool {
        let uri = self.songs.uri();
        !uri.is_empty() && self.shared.is_playing_from(&uri)
    }

    pub(super) fn show_page_playing(&self) {
        let playing = self.is_page_playing() && self.is_playing();
        self.with_window(|window| window.global::<Songs>().set_playing(playing));
    }

    pub(super) fn play_page(&self) {
        if self.is_page_playing() {
            return self.toggle();
        }
        let uri = self.songs.uri();
        let changed_order = self.songs.list.borrow().filter.needs_everything();
        if !links::is_own_list(&uri) && !changed_order {
            return self.play(PlayRequest::Context {
                uri,
                offset_uri: None,
            });
        }
        let first = {
            let rows = self.songs.rows.items();
            rows.iter().position(|row| row.track.playable)
        };
        match first {
            Some(first) => self.play_shown_songs(first),
            None => self.show_error("There's nothing here that can be played."),
        }
    }

    pub(super) fn play_song(&self, index: i32) {
        let Some(row) = self.songs.rows.get(index) else {
            return;
        };
        if !row.track.playable {
            return self.show_error("That song isn't available to play.");
        }
        let uri = self.songs.uri();
        let order = self.songs.list.borrow().filter.order;
        // Playing the playlist itself lets Spotify continue past the loaded songs.
        if !links::is_own_list(&uri) && order == Order::Playlist {
            return self.play(PlayRequest::Context {
                uri,
                offset_uri: Some(row.track.uri.clone()),
            });
        }
        self.play_shown_songs(usize::try_from(index).unwrap_or(0));
    }

    fn play_shown_songs(&self, first: usize) {
        let request = play_from(&self.songs.rows.items(), first);
        if let Some(request) = request {
            let from_liked = self.songs.source() == Some(Source::Liked);
            self.play(request);
            self.playing_liked_songs.set(from_liked);
        }
    }

    /// Changes an opened page, whether it is on show or only remembered.
    pub(super) fn change_list(&self, source: &Source, change: impl FnOnce(&mut List)) {
        if self.songs.source().as_ref() == Some(source) {
            change(&mut self.songs.list.borrow_mut());
            self.songs.show();
            self.show_songs_page();
        } else if let Some(list) = self.songs.recent.borrow_mut().get_mut(source) {
            change(list);
        }
    }

    /// Updates a playlist's songs after one was added or removed.
    pub(super) fn playlist_songs_changed(&self, id: &str, uri: &str, inside: bool) {
        let track = if inside { self.find_track(uri) } else { None };
        self.change_list(&Source::Playlist(id.to_owned()), |list| {
            if inside {
                list.add(track);
            } else {
                list.remove(uri);
            }
        });
    }

    /// Updates the Liked songs page unless it is on show.
    pub(super) fn liked_songs_changed(&self, uri: &str, liked: bool) {
        if self.shared.page.borrow().as_deref() == Some(links::LIKED) {
            return;
        }
        let track = if liked { self.find_track(uri) } else { None };
        self.change_list(&Source::Liked, |list| {
            if !list.pages.has_loaded() {
                return;
            }
            match track {
                Some(track) => list.add_first(track),
                None => list.remove(uri),
            }
        });
    }

    pub(super) fn rename_opened_playlist(&self, id: &str, name: &str, description: &str) {
        self.change_list(&Source::Playlist(id.to_owned()), |list| {
            list.about.title = name.to_owned();
            list.about.description = description.to_owned();
        });
    }

    pub(super) fn show_privacy(&self, id: &str, is_public: bool) {
        self.change_list(&Source::Playlist(id.to_owned()), |list| {
            list.about.public = Some(is_public);
        });
    }
}

fn about_album(card: Rc<Card>) -> About {
    About {
        artists: card.artists.iter().map(link).collect(),
        album: Some(Rc::clone(&card)),
        ..about_card(&card)
    }
}

fn about_playlist(card: &Card) -> About {
    let known = card.playlist.as_ref();
    About {
        description: known.map_or_else(String::new, |about| plain_text(&about.description)),
        owner: known.map_or_else(String::new, |about| about.owner.clone()),
        owner_uri: known
            .filter(|about| !about.owner_id.is_empty())
            .map_or_else(String::new, |about| links::user(&about.owner_id)),
        owner_id: known.map_or_else(String::new, |about| about.owner_id.clone()),
        owned: card.owned,
        editable: card.editable,
        public: known.map(|about| about.public),
        ..about_card(card)
    }
}

fn about_card(card: &Card) -> About {
    About {
        uri: card.uri.clone(),
        title: card.name.clone(),
        image_url: card.image_url.clone(),
        image_sizes: card.image_sizes.clone(),
        song_count: card.song_count,
        ..About::default()
    }
}
