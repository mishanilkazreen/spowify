//! Handles the page for playlists and Liked songs.

use std::cell::RefCell;
use std::rc::Rc;

use slint::{ComponentHandle, ModelRc, SharedString};
use undertone_core::error::Result;
use undertone_core::spotify::{Card, Page, PlayRequest, PlaylistDetail, TrackRow};

use super::shared::Shared;
use super::{Ui, initial};
use crate::backend::Command;
use crate::controller::{Request, Source};
use crate::filters::SongFilter;
use crate::format::{clock, hours_and_minutes, plain_text, songs};
use crate::library::{Pager, play_from};
use crate::links;
use crate::models::Rows;
use crate::{AppWindow, Order, SongRow, Songs};

/// The playlist's details, without its songs.
#[derive(Default)]
struct About {
    uri: String,
    title: String,
    description: String,
    owner: String,
    image_url: Option<String>,
    editable: bool,
    /// `None` until the playlist has loaded.
    public: Option<bool>,
    song_count: Option<u32>,
    /// True if Spotify doesn't let the app read the songs.
    hidden: bool,
}

pub struct SongsState {
    source: RefCell<Option<Source>>,
    about: RefCell<About>,
    /// All loaded songs in their original order.
    all: RefCell<Vec<Rc<TrackRow>>>,
    pages: RefCell<Pager>,
    filter: RefCell<SongFilter>,
    pub rows: Rc<Rows<TrackRow, SongRow>>,
}

impl SongsState {
    pub fn new(shared: &Rc<Shared>) -> Self {
        let shared = Rc::clone(shared);
        Self {
            source: RefCell::default(),
            about: RefCell::default(),
            all: RefCell::default(),
            pages: RefCell::default(),
            filter: RefCell::default(),
            rows: Rc::new(Rows::new(move |row: &TrackRow| {
                shared.song_row(&row.track, clock(row.track.duration_ms))
            })),
        }
    }

    pub fn source(&self) -> Option<Source> {
        self.source.borrow().clone()
    }

    pub fn playlist_id(&self) -> Option<String> {
        match self.source.borrow().as_ref()? {
            Source::Playlist(id) => Some(id.clone()),
            Source::Liked => None,
        }
    }

    pub fn details(&self) -> (String, String) {
        let about = self.about.borrow();
        (about.title.clone(), about.description.clone())
    }

    pub fn holds(&self, uri: &str) -> bool {
        self.all.borrow().iter().any(|row| row.track.uri == uri)
    }

    pub fn track(&self, uri: &str) -> Option<undertone_core::model::Track> {
        let all = self.all.borrow();
        let row = all.iter().find(|row| row.track.uri == uri)?;
        Some(row.track.clone())
    }

    fn show(&self) {
        self.rows
            .show(self.filter.borrow().apply(&self.all.borrow()));
    }

    /// Clears the page, so that it loads again when opened.
    pub fn clear(&self) {
        self.source.take();
        self.about.take();
        self.forget_songs();
    }

    fn forget_songs(&self) {
        self.all.borrow_mut().clear();
        self.pages.borrow_mut().reset();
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
            ui.songs.pages.borrow_mut().retry();
            ui.load_songs();
        }));
        page.on_reload(self.on(|ui| {
            ui.songs.forget_songs();
            ui.load_songs();
        }));
        page.on_play(self.on(|ui| ui.play_page()));
        page.on_open_in_spotify(self.on(|ui| {
            let uri = ui.songs.about.borrow().uri.clone();
            ui.run(Command::OpenInSpotify(uri));
        }));
        page.on_pick_order(self.on_value(|ui, order: Order| {
            ui.change_song_filter(|filter| filter.order = order);
        }));
        page.on_search(self.on_value(|ui, text: SharedString| {
            ui.change_song_filter(|filter| filter.text = text.into());
        }));
        let ui = Rc::clone(self);
        page.on_current_row(move || ui.current_row());
    }

    /// Shows a playlist or Liked songs, and loads it if it isn't already open.
    pub(super) fn show_songs_of(&self, source: Source) {
        if self.songs.source().as_ref() == Some(&source) {
            return;
        }
        self.songs.clear();
        *self.songs.filter.borrow_mut() = SongFilter::default();
        *self.songs.about.borrow_mut() = match &source {
            Source::Liked => About {
                uri: links::LIKED.into(),
                title: "Liked songs".into(),
                owner: self.profile_name(),
                song_count: self.shared.liked_count.get(),
                ..About::default()
            },
            Source::Playlist(id) => match self.library.playlist(id) {
                Some(card) => about_card(&card),
                None => About::default(),
            },
        };
        *self.songs.source.borrow_mut() = Some(source);
        self.with_window(|window| {
            let page = window.global::<Songs>();
            page.set_selected(0);
            page.set_order(Order::Playlist);
            page.set_text(SharedString::default());
        });
        self.load_songs();
        self.show_songs_page();
    }

    fn change_song_filter(&self, change: impl FnOnce(&mut SongFilter)) {
        change(&mut self.songs.filter.borrow_mut());
        self.songs.show();
        self.with_window(|window| {
            let page = window.global::<Songs>();
            let filter = self.songs.filter.borrow();
            page.set_order(filter.order);
            page.set_text((&filter.text).into());
            page.set_selected(0);
        });
        if self.songs.filter.borrow().needs_everything() {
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
        let Some((offset, epoch)) = self.songs.pages.borrow_mut().request() else {
            return;
        };
        self.send(match source {
            Source::Playlist(id) if offset == 0 => Request::Playlist { id, epoch },
            source => Request::Songs {
                source,
                offset,
                epoch,
            },
        });
        self.show_songs_page();
    }

    pub(super) fn playlist_arrived(&self, epoch: u32, detail: Result<Box<PlaylistDetail>>) {
        if !self.songs.pages.borrow().is_current(epoch) {
            return;
        }
        let page = detail.map(|detail| {
            let detail = *detail;
            let hidden = detail.tracks.is_none();
            *self.songs.about.borrow_mut() = About {
                description: plain_text(&detail.description),
                owner: detail.owner_name,
                editable: detail.editable && !hidden,
                public: Some(detail.public),
                hidden,
                ..about_card(&detail.card)
            };
            detail.tracks.unwrap_or(Page {
                items: Vec::new(),
                total: detail.card.song_count.unwrap_or(0),
                next_offset: None,
            })
        });
        self.songs_arrived(epoch, page);
    }

    pub(super) fn songs_arrived(&self, epoch: u32, page: Result<Page<TrackRow>>) {
        let Some(rows) = self.songs.pages.borrow_mut().accept(epoch, page) else {
            return;
        };
        match rows {
            Ok(rows) => {
                self.learn_saved(&rows);
                let before = self.songs.rows.items().len();
                self.songs
                    .all
                    .borrow_mut()
                    .extend(rows.into_iter().map(Rc::new));
                self.songs.show();
                // The list only asks for more when its length changes, so ask here if it didn't.
                let same_length = self.songs.rows.items().len() == before;
                if same_length || self.songs.filter.borrow().needs_everything() {
                    self.load_songs();
                }
            }
            Err(error) => self.show_error(&error.message),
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
        let about = self.songs.about.borrow();
        let is_liked = about.uri == links::LIKED;
        let pages = self.songs.pages.borrow();
        self.with_window(|window| {
            let page = window.global::<Songs>();
            page.set_title((&about.title).into());
            let kind = match about.public {
                Some(true) => "Public playlist",
                Some(false) => "Private playlist",
                None if is_liked => "Only you can see this",
                None => "Playlist",
            };
            page.set_kind(kind.into());
            page.set_description((&about.description).into());
            page.set_owner((&about.owner).into());
            page.set_owner_initial(initial(&about.owner));
            page.set_summary(self.summary(&about, &pages).into());
            page.set_is_liked_songs(is_liked);
            page.set_editable(about.editable);
            page.set_hidden(about.hidden);
            page.set_loading(pages.is_loading());
            page.set_failed(pages.has_failed());
        });
        drop((about, pages));
        self.show_page_cover();
        self.show_page_playing();
    }

    /// Formats the number of songs. Adds the total length once all of them have loaded.
    fn summary(&self, about: &About, pages: &Pager) -> String {
        let all = self.songs.all.borrow();
        let total = if all.is_empty() {
            about.song_count
        } else {
            Some(pages.total())
        };
        let mut text = total.map(songs).unwrap_or_default();
        if !pages.has_more() && !all.is_empty() {
            let length = all.iter().map(|row| row.track.duration_ms).sum();
            text = format!("{text}, {}", hours_and_minutes(length));
        } else if self.songs.filter.borrow().needs_everything() {
            text = format!("{text}, {} loaded", all.len());
        }
        if about.owner.is_empty() || text.is_empty() {
            text
        } else {
            format!("\u{b7} {text}")
        }
    }

    pub(super) fn show_page_cover(&self) {
        let about = self.songs.about.borrow();
        let art = self
            .shared
            .art(about.image_url.as_deref(), |sizes| sizes.page);
        self.with_window(|window| {
            let page = window.global::<Songs>();
            page.set_cover(art.image);
            page.set_tint(art.tint);
        });
    }

    fn is_page_playing(&self) -> bool {
        let about = self.songs.about.borrow();
        !about.uri.is_empty() && self.shared.is_playing_from(&about.uri)
    }

    pub(super) fn show_page_playing(&self) {
        let playing = self.is_page_playing() && self.is_playing();
        self.with_window(|window| window.global::<Songs>().set_playing(playing));
    }

    fn current_row(&self) -> i32 {
        let song = self.shared.song.borrow();
        let rows = self.songs.rows.items();
        rows.iter()
            .position(|row| Some(&row.track.uri) == song.as_ref())
            .and_then(|index| i32::try_from(index).ok())
            .unwrap_or(-1)
    }

    fn play_page(&self) {
        if self.is_page_playing() {
            return self.toggle();
        }
        let uri = self.songs.about.borrow().uri.clone();
        if uri != links::LIKED && !self.songs.filter.borrow().needs_everything() {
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

    fn play_song(&self, index: i32) {
        let Some(row) = self.songs.rows.get(index) else {
            return;
        };
        if !row.track.playable {
            return self.show_error("That song isn't available to play.");
        }
        let about = self.songs.about.borrow();
        // Playing the playlist itself lets Spotify continue past the loaded songs.
        if about.uri != links::LIKED && self.songs.filter.borrow().order == Order::Playlist {
            return self.play(PlayRequest::Context {
                uri: about.uri.clone(),
                offset_uri: Some(row.track.uri.clone()),
            });
        }
        drop(about);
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

    /// Updates the open playlist after a song was added or removed.
    pub(super) fn open_playlist_changed(&self, uri: &str, inside: bool) {
        if inside {
            let track = self.find_track(uri);
            let mut pages = self.songs.pages.borrow_mut();
            // If more pages are still to load, the new song will arrive with the last one.
            if !pages.has_more()
                && let Some(track) = track
            {
                self.songs.all.borrow_mut().push(Rc::new(TrackRow {
                    track,
                    added_at: None,
                    position: pages.total(),
                }));
            }
            pages.grew(1);
        } else {
            let mut all = self.songs.all.borrow_mut();
            let before = all.len();
            all.retain(|row| row.track.uri != uri);
            let removed = u32::try_from(before - all.len()).unwrap_or(0);
            self.songs.pages.borrow_mut().shrank(removed);
        }
        self.songs.show();
        self.show_songs_page();
    }

    pub(super) fn rename_open_playlist(&self, name: &str, description: &str) {
        {
            let mut about = self.songs.about.borrow_mut();
            about.title = name.to_owned();
            about.description = description.to_owned();
        }
        self.show_songs_page();
    }
}

fn about_card(card: &Card) -> About {
    About {
        uri: card.uri.clone(),
        title: card.name.clone(),
        image_url: card.image_url.clone(),
        song_count: card.song_count,
        ..About::default()
    }
}
