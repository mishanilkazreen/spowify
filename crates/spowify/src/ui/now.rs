//! Handles the cards below the song in the Now playing panel.

use std::cell::RefCell;
use std::rc::Rc;

use slint::{ComponentHandle, ModelRc};
use spowify_core::error::Result;
use spowify_core::model::NamedRef;
use spowify_core::spotify::Card;

use super::Ui;
use super::shared::{Shared, link};
use crate::controller::Request;
use crate::covers::Shape;
use crate::models::Rows;
use crate::recent::Recent;
use crate::{AppWindow, Nav, NowCards, PersonRow, Side};

pub struct NowState {
    /// The artists of the playing song.
    people: Rc<Rows<NamedRef, PersonRow>>,
    /// The artists shown lately, by id.
    leads: RefCell<Recent<String, Rc<Card>>>,
    /// The id of the artist that is loading.
    asked: RefCell<Option<String>>,
    /// The ids of the artists the user plays most, once they have been asked for.
    top: RefCell<Option<Vec<String>>>,
}

impl NowState {
    pub fn new(shared: &Rc<Shared>) -> Self {
        let for_people = Rc::clone(shared);
        Self {
            people: Rc::new(Rows::new(move |artist: &NamedRef| {
                let uri = artist.uri.as_deref().unwrap_or_default();
                PersonRow {
                    name: (&artist.name).into(),
                    uri: uri.into(),
                    followed: for_people.saved_state(uri),
                }
            })),
            leads: RefCell::default(),
            asked: RefCell::default(),
            top: RefCell::default(),
        }
    }

    /// Returns an artist's place among those the user plays most, counted from 0.
    pub fn top_place(&self, id: &str) -> Option<usize> {
        let top = self.top.borrow();
        let mut ids = top.iter().flatten();
        ids.position(|other| other == id)
    }

    pub fn clear(&self) {
        self.leads.borrow_mut().clear();
        self.asked.take();
        self.top.take();
    }
}

impl Ui {
    pub(super) fn connect_now(self: &Rc<Self>, window: &AppWindow) {
        let cards = window.global::<NowCards>();
        cards.set_people(ModelRc::from(Rc::clone(&self.now.people)));
        cards.on_refresh(self.on(|ui| ui.show_now()));
    }

    /// Fills the cards for the playing song while the panel is open.
    pub(super) fn show_now(&self) {
        let mut open = false;
        self.with_window(|window| open = window.global::<Nav>().get_side() == Side::NowPlaying);
        if !open {
            return;
        }
        let artists = {
            let player = self.player.borrow();
            player.track.as_ref().map(|track| track.artists.clone())
        }
        .unwrap_or_default();
        self.check_saved(artists.iter().filter_map(|artist| artist.uri.as_deref()));
        let same = {
            let shown = self.now.people.items();
            shown.iter().map(|artist| &**artist).eq(&artists)
        };
        if !same {
            let people = artists.iter().cloned().map(Rc::new);
            self.now.people.show(people.collect());
        }
        if let Some(id) = artists.iter().find_map(|artist| artist.id.as_ref()) {
            self.need_liked();
            self.load_lead(id);
        }
        self.show_lead();
    }

    fn load_lead(&self, id: &str) {
        let known = self
            .now
            .leads
            .borrow_mut()
            .get_mut(&id.to_owned())
            .is_some();
        let asked = self.now.asked.borrow().as_deref() == Some(id);
        if known || asked || !self.is_signed_in() {
            return;
        }
        *self.now.asked.borrow_mut() = Some(id.to_owned());
        self.send(Request::NowArtist(id.to_owned()));
    }

    /// Shows less after an error, until the next song.
    pub(super) fn now_artist_arrived(&self, id: String, card: Result<Box<Card>>) {
        if self.now.asked.borrow().as_ref() == Some(&id) {
            self.now.asked.take();
        }
        let Ok(card) = card else { return };
        self.now.leads.borrow_mut().put(id, Rc::from(card));
        self.show_lead();
    }

    pub(super) fn load_top_artists(&self) {
        if self.now.top.borrow().is_none() {
            *self.now.top.borrow_mut() = Some(Vec::new());
            self.send(Request::TopArtists);
        }
    }

    pub(super) fn top_artists_arrived(&self, artists: Result<Vec<Card>>) {
        let Ok(artists) = artists else { return };
        let ids = artists.into_iter().map(|card| card.id).collect();
        *self.now.top.borrow_mut() = Some(ids);
        self.show_artist_page();
    }

    /// Shows the first artist of the playing song.
    pub(super) fn show_lead(&self) {
        let player = self.player.borrow();
        let track = player.track.as_ref();
        let artist = track.and_then(|track| track.artists.iter().find(|a| a.id.is_some()));
        let card = artist.and_then(|artist| {
            let mut leads = self.now.leads.borrow_mut();
            leads.get_mut(artist.id.as_ref()?).cloned()
        });

        let asked = self.now.asked.borrow();
        let loading = asked.is_some() && asked.as_ref() == artist.and_then(|a| a.id.as_ref());
        let url = card.as_ref().and_then(|card| card.image_url.as_deref());
        let offered = card.as_ref().map_or(&[][..], |card| &card.image_sizes);
        let art = self
            .shared
            .art(url, offered, |sizes| sizes.about, Shape::Whole);
        self.with_window(|window| {
            let cards = window.global::<NowCards>();
            cards.set_artist(artist.map(link).unwrap_or_default());
            cards.set_picture(art.image);
            cards.set_has_picture(loading || url.is_some());
        });
        self.show_lead_liked();
        self.show_people_followed();
    }

    /// Shows how many songs by the artist the user liked.
    pub(super) fn show_lead_liked(&self) {
        let Some(id) = self.lead_id() else { return };
        let liked = self.liked.count_by(&id);
        let liked = liked.map_or_else(String::new, |count| count.to_string());
        self.with_window(|window| window.global::<NowCards>().set_liked_songs(liked.into()));
    }

    /// Returns the id of the playing song's first artist.
    fn lead_id(&self) -> Option<String> {
        let player = self.player.borrow();
        let mut artists = player.track.as_ref()?.artists.iter();
        artists.find_map(|artist| artist.id.clone())
    }

    pub(super) fn show_people_followed(&self) {
        self.now.people.refresh(|_| true);
        self.with_window(|window| {
            let cards = window.global::<NowCards>();
            let artist = cards.get_artist();
            cards.set_followed(self.shared.saved_state(&artist.uri));
        });
    }
}
