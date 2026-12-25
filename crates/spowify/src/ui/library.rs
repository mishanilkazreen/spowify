//! Handles the library column and the playlists on Home.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use slint::{ComponentHandle, ModelRc, SharedString};
use spowify_core::PlaylistLayout;
use spowify_core::error::Result;
use spowify_core::spotify::{Card, CardKind, Page};

use super::Ui;
use super::shared::Shared;
use crate::arranging::{self, Arranged};
use crate::backend::Command;
use crate::controller::{Request, Shelf};
use crate::filters::LibraryFilter;
use crate::library::Pager;
use crate::links;
use crate::models::Rows;
use crate::{AppWindow, CardRow, Kind, Library, Playlists, Sort};

#[derive(Default)]
struct Loaded {
    cards: RefCell<Vec<Rc<Card>>>,
    pages: RefCell<Pager>,
}

pub struct LibraryState {
    playlists: Loaded,
    albums: Loaded,
    artists: Loaded,
    filter: RefCell<LibraryFilter>,
    /// The user's pins and own order.
    layout: Rc<RefCell<PlaylistLayout>>,
    liked_songs: Rc<Card>,
    /// True once the save menu needs every playlist.
    all_playlists: Cell<bool>,
    /// The rows in the library column.
    pub rows: Rc<Rows<Card, CardRow>>,
    /// All playlists, with larger covers for Home.
    pub shelf: Rc<Rows<Card, CardRow>>,
}

impl LibraryState {
    pub fn new(shared: &Rc<Shared>) -> Self {
        let rows = Rc::clone(shared);
        let shelf = Rc::clone(shared);
        let layout: Rc<RefCell<PlaylistLayout>> = Rc::default();
        let pins = Rc::clone(&layout);
        let state = Self {
            playlists: Loaded::default(),
            albums: Loaded::default(),
            artists: Loaded::default(),
            filter: RefCell::default(),
            layout,
            liked_songs: Rc::new(Card {
                kind: CardKind::Playlist,
                id: String::new(),
                uri: links::LIKED.into(),
                name: "Liked songs".into(),
                subtitle: String::new(),
                image_url: None,
                image_sizes: Vec::new(),
                editable: false,
                owned: true,
                song_count: None,
                album_kind: None,
                release_year: None,
                artists: Vec::new(),
                playlist: None,
            }),
            all_playlists: Cell::new(false),
            rows: Rc::new(Rows::new(move |card: &Card| {
                let movable = card.kind == CardKind::Playlist && card.uri != links::LIKED;
                CardRow {
                    movable,
                    pinned: movable && arranging::is_pinned(&pins.borrow(), &card.id),
                    takes_songs: card.editable || card.uri == links::LIKED,
                    ..rows.card_row(card, |sizes| sizes.library)
                }
            })),
            shelf: Rc::new(Rows::new(move |card| {
                shelf.card_row(card, |sizes| sizes.card)
            })),
        };
        state.show();
        state
    }

    fn part(&self, shelf: Shelf) -> &Loaded {
        match shelf {
            Shelf::Playlists => &self.playlists,
            Shelf::Albums => &self.albums,
            Shelf::Artists => &self.artists,
        }
    }

    /// Returns the lists that match the filter, in display order.
    fn wanted(&self) -> impl Iterator<Item = Shelf> {
        let filter = self.filter.borrow();
        [
            (filter.wants_playlists(), Shelf::Playlists),
            (filter.wants_albums(), Shelf::Albums),
            (filter.wants_artists(), Shelf::Artists),
        ]
        .into_iter()
        .filter_map(|(wanted, shelf)| wanted.then_some(shelf))
    }

    /// Updates the rows and returns whether their number changed.
    fn show(&self) -> bool {
        let filter = self.filter.borrow();
        let mut shown = Vec::new();
        if filter.shows(&self.liked_songs.name) {
            shown.push(Rc::clone(&self.liked_songs));
        }
        shown.extend(filter.apply(
            &self.layout.borrow(),
            &self.playlists.cards.borrow(),
            &self.albums.cards.borrow(),
            &self.artists.cards.borrow(),
        ));
        let changed = shown.len() != self.rows.items().len();
        self.rows.show(shown);
        self.shelf.show(self.playlists.cards.borrow().clone());
        changed
    }

    pub fn liked_songs(&self) -> Rc<Card> {
        Rc::clone(&self.liked_songs)
    }

    pub fn playlists(&self) -> Vec<Rc<Card>> {
        self.playlists.cards.borrow().clone()
    }

    /// Returns the loaded playlists, albums and artists.
    pub fn all_cards(&self) -> Vec<Rc<Card>> {
        let parts = [&self.playlists, &self.albums, &self.artists];
        let cards = parts.map(|part| part.cards.borrow().clone());
        cards.concat()
    }

    pub fn playlist(&self, id: &str) -> Option<Rc<Card>> {
        let cards = self.playlists.cards.borrow();
        cards.iter().find(|card| card.id == id).cloned()
    }

    /// Finds the name of a loaded playlist, album or artist.
    pub fn name_of(&self, uri: &str) -> Option<String> {
        if links::is_liked_songs(uri) {
            return Some(self.liked_songs.name.clone());
        }
        self.card(uri).map(|card| card.name.clone())
    }

    /// Finds a loaded playlist, album or artist.
    pub fn card(&self, uri: &str) -> Option<Rc<Card>> {
        [&self.playlists, &self.albums, &self.artists]
            .into_iter()
            .find_map(|part| {
                let cards = part.cards.borrow();
                cards.iter().find(|card| card.uri == uri).cloned()
            })
    }

    pub fn is_pinned(&self, id: &str) -> bool {
        arranging::is_pinned(&self.layout.borrow(), id)
    }

    /// Checks whether a playlist can move up or down by one.
    pub fn can_shift(&self, id: &str, by: i32) -> bool {
        let layout = self.layout.borrow();
        arranging::can_shift(&layout, &self.loose(&layout), id, by)
    }

    fn loose(&self, layout: &PlaylistLayout) -> Vec<Rc<Card>> {
        let filter = self.filter.borrow();
        filter.loose(layout, &self.playlists.cards.borrow())
    }

    /// Returns true if a pinned playlist may be on a page that hasn't loaded.
    fn misses_pinned(&self) -> bool {
        let layout = self.layout.borrow();
        layout.pinned.iter().any(|id| self.playlist(id).is_none())
    }

    pub fn refresh(&self, matches: impl Fn(&Card) -> bool + Copy) {
        self.rows.refresh(matches);
        self.shelf.refresh(matches);
    }

    pub fn clear(&self) {
        for part in [&self.playlists, &self.albums, &self.artists] {
            part.cards.borrow_mut().clear();
            part.pages.borrow_mut().reset();
        }
        self.all_playlists.set(false);
        self.show();
    }
}

impl Ui {
    pub(super) fn connect_library(self: &Rc<Self>, window: &AppWindow) {
        let library = window.global::<Library>();
        library.set_rows(ModelRc::from(Rc::clone(&self.library.rows)));
        library.on_activate(self.on_index(|ui, index| {
            if let Some(card) = ui.library.rows.get(index) {
                ui.open_item(&card.uri);
            }
        }));
        library.on_need_more(self.on(|ui| ui.load_library()));
        library.on_retry(self.on(|ui| ui.retry_library()));
        library.on_pick_kind(self.on_value(|ui, kind: Kind| {
            ui.change_filter(|filter| filter.kind = kind);
        }));
        library.on_pick_sort(self.on_value(|ui, sort: Sort| {
            ui.change_filter(|filter| filter.sort = sort);
            ui.change_preferences(|preferences| preferences.own_order = sort == Sort::Own);
        }));
        let ui = Rc::clone(self);
        library.on_shift(move |index, by| {
            if let Some(card) = ui.library.rows.get(index) {
                ui.shift_playlist(&card.id, by);
            }
        });
        library.on_search(self.on_value(|ui, text: SharedString| {
            ui.change_filter(|filter| filter.text = text.into());
        }));

        let playlists = window.global::<Playlists>();
        playlists.set_rows(ModelRc::from(Rc::clone(&self.library.shelf)));
        playlists.on_need_more(self.on(|ui| ui.load_shelf(Shelf::Playlists)));
    }

    /// Uses the pins and the order that were saved.
    pub fn apply_layout(&self, layout: PlaylistLayout) {
        self.library.layout.replace(layout);
        if self.preferences.get().own_order {
            self.change_filter(|filter| filter.sort = Sort::Own);
        }
        self.library.show();
    }

    pub(super) fn pin_playlist(&self, id: &str, pinned: bool) {
        self.arrange(id, |layout, _, _| {
            arranging::set_pinned(layout, id, pinned);
            Some(Arranged::Pins)
        });
    }

    pub(super) fn shift_playlist(&self, id: &str, by: i32) {
        self.arrange(id, |layout, _, loose| {
            arranging::shift(layout, loose, id, by)
        });
    }

    /// Moves a playlist in front of a row of the library.
    pub(super) fn drop_playlist(&self, id: &str, line: usize) {
        self.arrange(id, |layout, rows, loose| {
            Some(arranging::drop_at(layout, rows, loose, id, line))
        });
    }

    /// Changes the arrangement, saves it and selects the playlist.
    fn arrange(
        &self,
        id: &str,
        change: impl FnOnce(&mut PlaylistLayout, &[Rc<Card>], &[Rc<Card>]) -> Option<Arranged>,
    ) {
        let mut layout = self.library.layout.borrow().clone();
        let loose = self.library.loose(&layout);
        let arranged = change(&mut layout, &self.library.rows.items(), &loose);
        let Some(arranged) = arranged else { return };
        if layout.pinned.len() > PlaylistLayout::MAX_PINNED {
            let limit = PlaylistLayout::MAX_PINNED;
            return self.show_error(&format!("You can pin up to {limit} playlists."));
        }
        if *self.library.layout.borrow() != layout {
            self.library.layout.replace(layout.clone());
            self.run(Command::SavePlaylistLayout(layout));
        }
        let own_order = arranged == Arranged::Order;
        if own_order && self.library.filter.borrow().sort != Sort::Own {
            self.change_filter(|filter| filter.sort = Sort::Own);
            self.change_preferences(|preferences| preferences.own_order = true);
        }
        self.library.show();
        self.library.rows.refresh(|card| card.id == id);
        let row = {
            let rows = self.library.rows.items();
            rows.iter().position(|card| card.id == id)
        };
        if let Some(row) = row.and_then(|row| i32::try_from(row).ok()) {
            self.with_window(|window| window.global::<Library>().set_selected(row));
        }
        self.explain_order();
    }

    fn explain_order(&self) {
        if !self.preferences.get().order_explained {
            self.toast("Pins and your own order only exist in Spowify.");
            self.change_preferences(|preferences| preferences.order_explained = true);
        }
    }

    /// Takes a playlist out of the library.
    pub(super) fn drop_from_library(&self, id: &str) {
        let playlists = &self.library.playlists;
        let before = playlists.cards.borrow().len();
        playlists.cards.borrow_mut().retain(|card| card.id != id);
        if playlists.cards.borrow().len() < before {
            playlists.pages.borrow_mut().shrank(1);
        }
        if self.library.is_pinned(id) {
            arranging::set_pinned(&mut self.library.layout.borrow_mut(), id, false);
            let layout = self.library.layout.borrow().clone();
            self.run(Command::SavePlaylistLayout(layout));
        }
        self.discover.drop_playlist(id);
        self.library.show();
        self.playlists_changed();
    }

    pub(super) fn change_filter(&self, change: impl FnOnce(&mut LibraryFilter)) {
        change(&mut self.library.filter.borrow_mut());
        self.library.show();
        self.with_window(|window| {
            let library = window.global::<Library>();
            let filter = self.library.filter.borrow();
            library.set_kind(filter.kind);
            library.set_sort(filter.sort);
            library.set_text((&filter.text).into());
            library.set_selected(0);
        });
        self.load_library();
    }

    /// Loads the next page of the first unfinished list.
    pub(super) fn load_library(&self) {
        let next = self.library.wanted().find(|shelf| {
            let pages = self.library.part(*shelf).pages.borrow();
            pages.is_loading() || pages.has_failed() || pages.has_more()
        });
        if let Some(shelf) = next {
            self.load_shelf(shelf);
        }
        self.show_library_state();
    }

    /// Loads every remaining page of playlists.
    pub(super) fn load_all_playlists(&self) {
        self.library.all_playlists.set(true);
        self.load_shelf(Shelf::Playlists);
    }

    fn load_shelf(&self, shelf: Shelf) {
        if !self.is_signed_in() {
            return;
        }
        let request = self.library.part(shelf).pages.borrow_mut().request();
        if let Some((offset, epoch)) = request {
            self.send(Request::Library {
                shelf,
                offset,
                epoch,
            });
            self.show_library_state();
        }
    }

    fn retry_library(&self) {
        for shelf in [Shelf::Playlists, Shelf::Albums, Shelf::Artists] {
            self.library.part(shelf).pages.borrow_mut().retry();
        }
        self.load_library();
    }

    pub(super) fn library_arrived(&self, shelf: Shelf, epoch: u32, page: Result<Page<Card>>) {
        let part = self.library.part(shelf);
        let Some(cards) = part.pages.borrow_mut().accept(epoch, page) else {
            return;
        };
        match cards {
            Ok(cards) => {
                if shelf != Shelf::Playlists {
                    let mut saved = self.shared.saved.borrow_mut();
                    for card in &cards {
                        saved.set_liked(card.uri.clone(), true);
                    }
                }
                part.cards
                    .borrow_mut()
                    .extend(cards.into_iter().map(Rc::new));
                let changed = self.library.show();
                // The list only asks for more when its length changes.
                if !changed || self.library.filter.borrow().needs_everything() {
                    self.load_library();
                }
                if shelf == Shelf::Playlists {
                    if self.library.all_playlists.get() || self.library.misses_pinned() {
                        self.load_shelf(Shelf::Playlists);
                    }
                    self.playlists_changed();
                }
                self.show_source();
            }
            Err(error) => self.report(&error),
        }
        self.show_library_state();
    }

    pub(super) fn show_library_state(&self) {
        let any = |test: fn(&Pager) -> bool| {
            self.library
                .wanted()
                .any(|shelf| test(&self.library.part(shelf).pages.borrow()))
        };
        self.with_window(|window| {
            let library = window.global::<Library>();
            library.set_loading(any(Pager::is_loading));
            library.set_failed(any(Pager::has_failed));
        });
    }

    /// Adds a new playlist at the top.
    pub(super) fn add_playlist(&self, card: Card) {
        let playlists = &self.library.playlists;
        playlists.cards.borrow_mut().insert(0, Rc::new(card));
        playlists.pages.borrow_mut().inserted_at_start();
        self.library.show();
        self.playlists_changed();
    }

    /// Updates the library after an album was saved or an artist followed, or the opposite.
    pub(super) fn shelve(&self, uri: &str, saved: bool) {
        let shelf = if uri.starts_with("spotify:album:") {
            Shelf::Albums
        } else {
            Shelf::Artists
        };
        if shelf == Shelf::Artists {
            let card = self.find_card(uri).filter(|_| saved);
            self.discover.set_followed(uri, card);
        }
        let part = self.library.part(shelf);
        let known = self.library.card(uri).is_some();
        if known == saved {
            return;
        }
        if !saved {
            part.cards.borrow_mut().retain(|card| card.uri != uri);
            part.pages.borrow_mut().shrank(1);
        } else if let Some(card) = self.find_card(uri) {
            part.cards.borrow_mut().insert(0, card);
            part.pages.borrow_mut().inserted_at_start();
        } else {
            part.cards.borrow_mut().clear();
            part.pages.borrow_mut().reset();
        }
        self.library.show();
        self.load_library();
    }

    pub(super) fn change_playlist(&self, id: &str, change: impl FnOnce(&mut Card)) {
        {
            let mut cards = self.library.playlists.cards.borrow_mut();
            let Some(card) = cards.iter_mut().find(|card| card.id == id) else {
                return;
            };
            let mut changed = Card::clone(card);
            change(&mut changed);
            *card = Rc::new(changed);
        }
        self.library.show();
        self.playlists_changed();
    }

    /// Redraws a playlist's picture everywhere.
    pub(super) fn redraw_playlist(&self, uri: &str) {
        self.library.refresh(|card| card.uri == uri);
        let is_it = |card: &Card| card.uri == uri;
        self.home.tiles.refresh(is_it);
        self.discover.refresh_cards(is_it);
        self.search.refresh_cards(is_it);
        self.saving.rows.refresh(|spot| is_it(&spot.card));
        self.show_page_cover();
        self.show_carry_cover();
        self.show_best();
    }

    fn playlists_changed(&self) {
        self.show_home();
        self.show_save_menu();
    }
}
