//! Handles Home and the listening history.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use slint::{ComponentHandle, ModelRc};
use spowify_core::error::Result;
use spowify_core::model::Track;
use spowify_core::spotify::{Card, CardKind, HeardTrack, PlayRequest};

use super::Ui;
use super::shared::{Art, Shared, Sizes};
use crate::controller::Request;
use crate::covers::Shape;
use crate::format::{ago, clock};
use crate::home::{CarryOn, carry_on, heard_lately, tiles};
use crate::models::Rows;
use crate::{Activity, AppWindow, CardRow, Home, SongRow};

/// How long to keep the history before loading it again.
const FRESH: Duration = Duration::from_secs(60);

pub struct HomeState {
    history: RefCell<Vec<Rc<HeardTrack>>>,
    carry_on: RefCell<Option<CarryOn>>,
    loading: Cell<bool>,
    failed: Cell<bool>,
    loaded_at: Cell<Option<Instant>>,
    pub tiles: Rc<Rows<Card, CardRow>>,
    pub heard: Rc<Rows<HeardTrack, SongRow>>,
    pub activity: Rc<Rows<HeardTrack, SongRow>>,
}

impl HomeState {
    pub fn new(shared: &Rc<Shared>) -> Self {
        let tiles = Rc::clone(shared);
        let heard = Rc::clone(shared);
        let activity = Rc::clone(shared);
        Self {
            history: RefCell::default(),
            carry_on: RefCell::default(),
            loading: Cell::new(false),
            failed: Cell::new(false),
            loaded_at: Cell::new(None),
            tiles: Rc::new(Rows::new(move |card| {
                tiles.card_row(card, |sizes| sizes.tile)
            })),
            heard: Rc::new(Rows::new(move |heard_track: &HeardTrack| {
                let track = &heard_track.track;
                heard.song_row(track, clock(track.duration_ms))
            })),
            activity: Rc::new(Rows::new(move |heard: &HeardTrack| {
                let when = heard.played_at.as_deref();
                let when = when.and_then(|time| ago(time, &chrono::Local::now()));
                activity.song_row(&heard.track, when.unwrap_or_default())
            })),
        }
    }

    pub fn track(&self, uri: &str) -> Option<Track> {
        let history = self.history.borrow();
        let heard = history.iter().find(|heard| heard.track.uri == uri)?;
        Some(heard.track.clone())
    }

    /// Returns when a song by this artist was last played.
    pub fn last_heard(&self, artist_id: &str) -> Option<String> {
        let history = self.history.borrow();
        let heard = history.iter().find(|heard| {
            let mut artists = heard.track.artists.iter();
            artists.any(|artist| artist.id.as_deref() == Some(artist_id))
        })?;
        heard.played_at.clone()
    }

    pub fn clear(&self) {
        self.history.take();
        self.carry_on.take();
        self.loading.set(false);
        self.failed.set(false);
        self.loaded_at.set(None);
        self.tiles.show(Vec::new());
        self.heard.show(Vec::new());
        self.activity.show(Vec::new());
    }
}

impl Ui {
    pub(super) fn connect_home(self: &Rc<Self>, window: &AppWindow) {
        let home = window.global::<Home>();
        home.set_tiles(ModelRc::from(Rc::clone(&self.home.tiles)));
        home.set_heard(ModelRc::from(Rc::clone(&self.home.heard)));
        home.on_carry_on(self.on(|ui| {
            let request = ui
                .home
                .carry_on
                .borrow()
                .as_ref()
                .map(|c| c.request.clone());
            if let Some(request) = request {
                ui.play(request);
            }
        }));
        home.on_play_heard(self.on_index(|ui, index| {
            if let Some(heard) = ui.home.heard.get(index) {
                ui.play_in_album(&heard.track, heard.context_uri.as_deref());
            }
        }));
        home.on_retry(self.on(|ui| ui.load_history()));

        let activity = window.global::<Activity>();
        activity.set_rows(ModelRc::from(Rc::clone(&self.home.activity)));
        activity.on_refresh(self.on(|ui| ui.load_history()));
        activity.on_play(self.on_index(|ui, index| {
            if let Some(heard) = ui.home.activity.get(index) {
                ui.play_in_album(&heard.track, heard.context_uri.as_deref());
            }
        }));
    }

    /// Loads the history, unless it is recent or already loading.
    pub(super) fn load_history(&self) {
        let fresh = self
            .home
            .loaded_at
            .get()
            .is_some_and(|at| at.elapsed() < FRESH);
        if !self.is_signed_in() || self.home.loading.get() || fresh {
            return;
        }
        self.home.loading.set(true);
        self.home.failed.set(false);
        self.send(Request::History);
        self.show_home();
    }

    pub(super) fn history_arrived(&self, history: Result<Vec<HeardTrack>>) {
        if !self.home.loading.replace(false) {
            // The user signed out after this was requested.
            return;
        }
        match history {
            Ok(history) => {
                self.check_saved(history.iter().map(|heard| heard.track.uri.as_str()));
                let history: Vec<_> = history.into_iter().map(Rc::new).collect();
                self.home.heard.show(heard_lately(&history));
                self.home.activity.show(history.clone());
                *self.home.history.borrow_mut() = history;
                self.home.loaded_at.set(Some(Instant::now()));
                self.show_stats();
            }
            Err(error) => {
                self.home.failed.set(true);
                self.show_error(&error.message);
            }
        }
        self.show_home();
    }

    /// Updates the "Carry on" card and the playlist tiles.
    pub(super) fn show_home(&self) {
        let playlists = self.library.playlists();
        let history = self.home.history.borrow();
        let found = carry_on(
            &history,
            &playlists,
            self.shared.context.borrow().as_deref(),
        );
        self.home.tiles.show(tiles(&history, &playlists));
        self.with_window(|window| {
            let home = window.global::<Home>();
            home.set_loading(self.home.loading.get());
            home.set_failed(self.home.failed.get());
            home.set_can_carry_on(found.is_some());
            if let Some(found) = &found {
                home.set_carry_title((&found.title).into());
                home.set_carry_detail((&found.detail).into());
                home.set_carry_song((&found.last_song).into());
            }
        });
        *self.home.carry_on.borrow_mut() = found;
        self.show_carry_cover();
    }

    pub(super) fn show_carry_cover(&self) {
        let carry_on = self.home.carry_on.borrow();
        let art = carry_on.as_ref().map_or_else(Art::default, |found| {
            let (url, offered) = (found.image_url.as_deref(), &found.image_sizes);
            let side = |sizes: &Sizes| sizes.hero;
            match (found.kind, &found.request) {
                (CardKind::Playlist, PlayRequest::Context { uri, .. }) => {
                    self.shared.playlist_art(uri, url, offered, side)
                }
                _ => self.shared.art(url, offered, side, Shape::Whole),
            }
        });
        self.with_window(|window| {
            let home = window.global::<Home>();
            home.set_carry_cover(art.image);
            home.set_carry_tint(art.tint);
        });
    }

    /// Plays a song in the playlist it was heard in, or else in its album.
    pub(super) fn play_in_album(&self, track: &Track, context: Option<&str>) {
        let context = context.filter(|uri| {
            uri.starts_with("spotify:playlist:") || uri.starts_with("spotify:album:")
        });
        let album = track.album.as_ref().and_then(|album| album.uri.as_deref());
        self.play(match context.or(album) {
            Some(uri) => PlayRequest::Context {
                uri: uri.to_owned(),
                offset_uri: Some(track.uri.clone()),
            },
            None => PlayRequest::Tracks {
                uris: vec![track.uri.clone()],
                start_index: 0,
            },
        });
    }
}
