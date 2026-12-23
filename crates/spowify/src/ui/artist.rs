//! Handles the artist page.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use slint::{ComponentHandle, ModelRc, Timer};
use spowify_core::error::Result;
use spowify_core::spotify::{ArtistDetail, Card, Page, PlayRequest};

use super::Ui;
use super::shared::{Shared, kind_and_year};
use crate::backend::Command;
use crate::controller::Request;
use crate::covers::Shape;
use crate::format::releases;
use crate::library::Pager;
use crate::models::Rows;
use crate::recent::Recent;
use crate::{AppWindow, Artist, CardRow};

/// An artist page that was open before.
struct Kept {
    card: Option<Rc<Card>>,
    albums: Vec<Rc<Card>>,
    pages: Pager,
    scroll: f32,
}

pub struct ArtistState {
    id: RefCell<Option<String>>,
    card: RefCell<Option<Rc<Card>>>,
    pages: RefCell<Pager>,
    recent: RefCell<Recent<String, Kept>>,
    /// The epoch of the request that checks for new albums.
    checking: Cell<Option<u32>>,
    /// The last epoch used. All artists share it, so that an answer never reaches the wrong one.
    epoch: Cell<u32>,
    /// Shows the placeholders if the artist takes long.
    slow: Timer,
    pub albums: Rc<Rows<Card, CardRow>>,
}

impl ArtistState {
    pub fn new(shared: &Rc<Shared>) -> Self {
        let shared = Rc::clone(shared);
        Self {
            id: RefCell::default(),
            card: RefCell::default(),
            pages: RefCell::default(),
            recent: RefCell::default(),
            checking: Cell::new(None),
            epoch: Cell::new(0),
            slow: Timer::default(),
            albums: Rc::new(Rows::new(move |card: &Card| CardRow {
                detail: kind_and_year(card).into(),
                ..shared.card_row(card, |sizes| sizes.card)
            })),
        }
    }

    /// Finds the open artist or one of their albums.
    pub fn card(&self, uri: &str) -> Option<Rc<Card>> {
        let artist = self.card.borrow();
        let albums = self.albums.items();
        artist
            .iter()
            .chain(albums.iter())
            .find(|card| card.uri == uri)
            .cloned()
    }

    fn uri(&self) -> Option<String> {
        let id = self.id.borrow();
        id.as_ref().map(|id| format!("spotify:artist:{id}"))
    }

    /// Forgets the open artist and the ones before.
    pub fn clear(&self) {
        self.id.take();
        self.recent.borrow_mut().clear();
        self.slow.stop();
        self.open(self.blank(None));
    }

    fn next_epoch(&self) -> u32 {
        self.epoch.set(self.epoch.get() + 1);
        self.epoch.get()
    }

    fn blank(&self, card: Option<Rc<Card>>) -> Kept {
        Kept {
            card,
            albums: Vec::new(),
            pages: Pager::starting_at(self.next_epoch()),
            scroll: 0.0,
        }
    }

    fn open(&self, page: Kept) {
        *self.card.borrow_mut() = page.card;
        *self.pages.borrow_mut() = page.pages;
        self.checking.set(None);
        self.albums.show(page.albums);
    }

    /// Remembers the open artist before another one takes their place.
    fn keep(&self, scroll: f32) {
        let Some(id) = self.id.take() else { return };
        let mut pages = self.pages.take();
        if !pages.has_loaded() {
            return;
        }
        pages.interrupt(self.next_epoch());
        let page = Kept {
            card: self.card.take(),
            albums: self.albums.items().clone(),
            pages,
            scroll,
        };
        self.recent.borrow_mut().put(id, page);
    }

    /// Puts new albums in front of the loaded ones.
    fn add_new_albums(&self, newest: Vec<Card>) {
        let mut albums = self.albums.items().clone();
        let known = albums.len();
        for card in newest.into_iter().rev() {
            if !albums.iter().any(|album| album.uri == card.uri) {
                albums.insert(0, Rc::new(card));
                self.pages.borrow_mut().inserted_at_start();
            }
        }
        if albums.len() > known {
            self.albums.show(albums);
        }
    }
}

impl Ui {
    pub(super) fn connect_artist(self: &Rc<Self>, window: &AppWindow) {
        let artist = window.global::<Artist>();
        artist.set_albums(ModelRc::from(Rc::clone(&self.artist.albums)));
        artist.on_need_more(self.on(|ui| ui.load_artist()));
        artist.on_retry(self.on(|ui| {
            ui.artist.pages.borrow_mut().retry();
            ui.load_artist();
        }));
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
        artist.on_open_in_spotify(self.on(|ui| {
            if let Some(uri) = ui.artist.uri() {
                ui.run(Command::OpenInSpotify(uri));
            }
        }));
    }

    /// Shows an artist. One who was open lately appears with their albums at once, and is then
    /// checked for new ones.
    pub(super) fn show_artist(&self, id: String) {
        if self.artist.id.borrow().as_ref() == Some(&id) {
            return self.check_artist();
        }
        let uri = format!("spotify:artist:{id}");
        let card = self.find_card(&uri);
        self.with_window(|window| self.artist.keep(window.global::<Artist>().get_scroll()));
        let known = self.artist.recent.borrow_mut().take(&id);
        let was_open = known.is_some();
        let page = known.unwrap_or_else(|| self.artist.blank(card));
        *self.artist.id.borrow_mut() = Some(id);
        self.with_window(|window| window.global::<Artist>().set_scroll(page.scroll));
        self.artist.open(page);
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

    /// Loads the artist again to see whether there is anything new.
    fn check_artist(&self) {
        let Some(id) = self.artist.id.borrow().clone() else {
            return;
        };
        let loaded = self.artist.pages.borrow().has_loaded();
        if self.is_signed_in() && loaded && self.artist.checking.get().is_none() {
            let epoch = self.artist.next_epoch();
            self.artist.checking.set(Some(epoch));
            self.send(Request::Artist { id, epoch });
        }
    }

    fn load_artist(&self) {
        if !self.is_signed_in() {
            return;
        }
        let Some(id) = self.artist.id.borrow().clone() else {
            return;
        };
        let Some((offset, epoch)) = self.artist.pages.borrow_mut().request() else {
            return;
        };
        self.send(if offset == 0 {
            Request::Artist { id, epoch }
        } else {
            Request::ArtistAlbums { id, offset, epoch }
        });
        self.show_artist_page();
    }

    pub(super) fn artist_arrived(&self, epoch: u32, detail: Result<Box<ArtistDetail>>) {
        if self.artist.checking.get() == Some(epoch) {
            self.artist.checking.set(None);
            // After an error, the albums on show can still be used.
            if let Ok(detail) = detail {
                *self.artist.card.borrow_mut() = Some(Rc::new(detail.card));
                self.artist.add_new_albums(detail.albums.items);
                self.show_artist_page();
            }
            return;
        }
        if !self.artist.pages.borrow().is_current(epoch) {
            return;
        }
        let page = detail.map(|detail| {
            *self.artist.card.borrow_mut() = Some(Rc::new(detail.card));
            detail.albums
        });
        self.artist_albums_arrived(epoch, page);
    }

    pub(super) fn artist_albums_arrived(&self, epoch: u32, page: Result<Page<Card>>) {
        let Some(cards) = self.artist.pages.borrow_mut().accept(epoch, page) else {
            return;
        };
        self.artist.slow.stop();
        match cards {
            Ok(cards) => {
                let mut albums = self.artist.albums.items().clone();
                albums.extend(cards.into_iter().map(Rc::new));
                self.artist.albums.show(albums);
            }
            Err(error) => self.show_error(&error.message),
        }
        self.show_artist_page();
    }

    pub(super) fn show_artist_page(&self) {
        let name = self
            .artist
            .card
            .borrow()
            .as_ref()
            .map(|card| (&card.name).into());
        let pages = self.artist.pages.borrow();
        let summary = match pages.total() {
            0 => String::new(),
            total => releases(total),
        };
        self.with_window(|window| {
            let artist = window.global::<Artist>();
            artist.set_uri(self.artist.uri().unwrap_or_default().into());
            artist.set_name(name.unwrap_or_default());
            artist.set_summary(summary.into());
            artist.set_loading(pages.is_loading());
            artist.set_failed(pages.has_failed());
        });
        drop(pages);
        self.show_artist_picture();
        self.show_followed();
        self.show_artist_playing();
    }

    pub(super) fn show_artist_picture(&self) {
        let card = self.artist.card.borrow();
        let url = card.as_ref().and_then(|card| card.image_url.as_deref());
        let offered = card.as_ref().map_or(&[][..], |card| &card.image_sizes);
        let art = self
            .shared
            .art(url, offered, |sizes| sizes.page, Shape::Whole);
        self.with_window(|window| {
            let artist = window.global::<Artist>();
            artist.set_picture(art.image);
            artist.set_tint(art.tint);
        });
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
