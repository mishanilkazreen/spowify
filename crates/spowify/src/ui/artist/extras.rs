//! Adds what the extra features know about an artist.

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use spowify_core::model::Track;
use spowify_core::spotify::Card;

use super::Profile;
use crate::controller::Request;
use crate::ui::Ui;

#[derive(Default)]
pub(super) struct Extra {
    /// True until the request is answered.
    pub asking: bool,
    answered: bool,
    pub monthly_listeners: Option<u64>,
    /// Empty if the songs have to come from the Web API.
    pub popular: Vec<Rc<Track>>,
    /// Play counts by song URI.
    pub plays: Rc<HashMap<String, u64>>,
    pub related: Vec<Rc<Card>>,
}

impl Extra {
    /// Marks the extras as asked for, unless they are on the way or already here.
    pub fn ask(&mut self) -> bool {
        let asks = !self.asking && !self.answered;
        self.asking |= asks;
        asks
    }
}

impl Profile {
    pub(super) fn needs_songs(&self) -> bool {
        self.songs.is_none() && self.extra.popular.is_empty()
    }

    /// Returns the name to search for songs with, once nothing else can bring them.
    pub(super) fn name_to_search(&self) -> Option<String> {
        let ready = !self.extra.asking && self.asked.is_none() && self.needs_songs();
        let card = self.card.as_ref().filter(|_| ready);
        card.map(|card| card.name.clone())
    }

    /// Keeps the first answer, without replacing songs on show.
    fn take_extras(&mut self, found: &spowify_extras::Artist) {
        if self.extra.answered {
            return;
        }
        self.extra.answered = true;
        self.extra.monthly_listeners = found.monthly_listeners;
        self.extra.related = found
            .related
            .iter()
            .map(|card| {
                Rc::new(Card {
                    subtitle: "Artist".into(),
                    ..card.clone()
                })
            })
            .collect();
        if self.songs.is_some() {
            return;
        }
        let popular = found.popular.iter();
        self.extra.popular = popular.map(|song| Rc::new(song.track.clone())).collect();
        let plays = found.popular.iter();
        let plays = plays.filter_map(|song| Some((song.track.uri.clone(), song.plays?)));
        self.extra.plays = Rc::new(plays.collect());
    }
}

impl super::ArtistState {
    pub(super) fn is_asking_extras(&self, id: &str) -> bool {
        let mut asking = false;
        self.change(id, |profile| asking = profile.extra.asking);
        asking
    }
}

impl Ui {
    pub(in crate::ui) fn artist_extras_arrived(
        &self,
        id: &str,
        found: Option<Arc<spowify_extras::Artist>>,
    ) {
        let mut name = None;
        let kept = self.artist.change(id, |profile| {
            profile.extra.asking = false;
            if let Some(found) = &found {
                profile.take_extras(found);
            }
            name = profile.name_to_search();
        });
        if !kept {
            return;
        }
        if let Some(found) = &found {
            self.check_saved(found.popular.iter().map(|song| song.track.uri.as_str()));
        }
        if let Some(name) = name {
            self.send(Request::ArtistSongs {
                id: id.to_owned(),
                name,
            });
        }
        self.show_artist_page();
    }
}
