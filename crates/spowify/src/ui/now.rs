//! Handles the cards below the song in the Now playing panel: its artists and more albums.

use std::cell::RefCell;
use std::rc::Rc;

use slint::{ComponentHandle, ModelRc, VecModel};
use spowify_core::error::Result;
use spowify_core::model::NamedRef;
use spowify_core::spotify::{ArtistDetail, Card};

use super::Ui;
use super::shared::{Shared, kind_and_year, link};
use crate::controller::Request;
use crate::covers::Shape;
use crate::format::last_played;
use crate::models::Rows;
use crate::recent::Recent;
use crate::{AppWindow, CardRow, Nav, NowCards, PersonRow, Side, Stat};

/// The most albums to show below the artist.
const MORE: usize = 4;

#[derive(Clone)]
struct Lead {
    card: Rc<Card>,
    albums: Vec<Rc<Card>>,
    album_count: u32,
    /// `None` unless every release is known, because Spotify doesn't send the newest one first.
    latest_year: Option<String>,
}

pub struct NowState {
    /// The artists of the playing song.
    people: Rc<Rows<NamedRef, PersonRow>>,
    pub more: Rc<Rows<Card, CardRow>>,
    /// The artists shown lately, by id.
    leads: RefCell<Recent<String, Lead>>,
    /// The id of the artist that is loading.
    asked: RefCell<Option<String>>,
}

impl NowState {
    pub fn new(shared: &Rc<Shared>) -> Self {
        let (for_people, for_more) = (Rc::clone(shared), Rc::clone(shared));
        Self {
            people: Rc::new(Rows::new(move |artist: &NamedRef| {
                let uri = artist.uri.as_deref().unwrap_or_default();
                PersonRow {
                    name: (&artist.name).into(),
                    uri: uri.into(),
                    followed: for_people.saved_state(uri),
                }
            })),
            more: Rc::new(Rows::new(move |card: &Card| CardRow {
                detail: kind_and_year(card).into(),
                ..for_more.card_row(card, |sizes| sizes.card)
            })),
            leads: RefCell::default(),
            asked: RefCell::default(),
        }
    }

    pub fn clear(&self) {
        self.leads.borrow_mut().clear();
        self.asked.take();
    }
}

impl Ui {
    pub(super) fn connect_now(self: &Rc<Self>, window: &AppWindow) {
        let cards = window.global::<NowCards>();
        cards.set_people(ModelRc::from(Rc::clone(&self.now.people)));
        cards.set_more(ModelRc::from(Rc::clone(&self.now.more)));
        cards.on_refresh(self.on(|ui| ui.show_now()));
    }

    /// Fills the cards for the playing song. Does nothing while the panel is closed, so that no
    /// artists are loaded for it.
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

    /// Without an answer, the cards show less. The next song or opening the panel tries again.
    pub(super) fn now_artist_arrived(&self, id: String, detail: Result<Box<ArtistDetail>>) {
        if self.now.asked.borrow().as_ref() == Some(&id) {
            self.now.asked.take();
        }
        let Ok(detail) = detail else { return };
        let releases = &detail.albums;
        let all_known = releases.next_offset.is_none();
        let years = releases
            .items
            .iter()
            .filter_map(|album| album.release_year.clone());
        let lead = Lead {
            latest_year: years.max().filter(|_| all_known),
            card: Rc::new(detail.card),
            albums: detail.albums.items.into_iter().map(Rc::new).collect(),
            album_count: detail.albums.total,
        };
        self.now.leads.borrow_mut().put(id, lead);
        self.show_lead();
    }

    /// Shows the first artist of the playing song and their other albums.
    pub(super) fn show_lead(&self) {
        let player = self.player.borrow();
        let track = player.track.as_ref();
        let artist = track.and_then(|track| track.artists.iter().find(|a| a.id.is_some()));
        let lead = artist.and_then(|artist| {
            let mut leads = self.now.leads.borrow_mut();
            leads.get_mut(artist.id.as_ref()?).cloned()
        });
        let playing = track.and_then(|track| track.album.as_ref()?.uri.as_ref());
        let albums: Vec<_> = lead
            .iter()
            .flat_map(|lead| &lead.albums)
            .filter(|album| Some(&album.uri) != playing)
            .take(MORE)
            .cloned()
            .collect();
        self.now.more.show(albums);

        let asked = self.now.asked.borrow();
        let loading = asked.is_some() && asked.as_ref() == artist.and_then(|a| a.id.as_ref());
        let card = lead.as_ref().map(|lead| &lead.card);
        let url = card.and_then(|card| card.image_url.as_deref());
        let offered = card.map_or(&[][..], |card| &card.image_sizes);
        let art = self
            .shared
            .art(url, offered, |sizes| sizes.about, Shape::Whole);
        self.with_window(|window| {
            let cards = window.global::<NowCards>();
            cards.set_artist(artist.map(link).unwrap_or_default());
            cards.set_picture(art.image);
            cards.set_has_picture(loading || url.is_some());
        });
        self.show_stats();
        self.show_people_followed();
    }

    /// Shows the facts about the artist that are known.
    pub(super) fn show_stats(&self) {
        let Some(id) = self.lead_id() else { return };
        let mut stats = Vec::new();
        let mut add = |value: String, label: &str| {
            stats.push(Stat {
                value: value.into(),
                label: label.into(),
            });
        };
        if let Some(lead) = self.now.leads.borrow_mut().get_mut(&id) {
            add(lead.album_count.to_string(), "Releases");
            if let Some(year) = &lead.latest_year {
                add(year.clone(), "Latest release");
            }
        }
        if let Some(count) = self.liked_songs_by(&id) {
            add(count.to_string(), "In your Liked songs");
        }
        let heard = self.home.last_heard(&id);
        if let Some(time) = heard.and_then(|at| last_played(&at, &chrono::Local::now())) {
            add(time, "Last played");
        }
        self.with_window(|window| {
            let cards = window.global::<NowCards>();
            cards.set_stats(ModelRc::new(VecModel::from(stats)));
        });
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
