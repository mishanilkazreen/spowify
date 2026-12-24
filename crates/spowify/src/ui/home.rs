//! Handles Home and the listening history.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use slint::{ComponentHandle, ModelRc};
use slint::{Timer, TimerMode};
use spowify_core::error::{ErrorKind, Result};
use spowify_core::model::{PlaybackStatus, Track};
use spowify_core::spotify::{Card, CardKind, HeardTrack, PlayRequest};

use super::Ui;
use super::shared::{Art, Shared, Sizes};
use crate::controller::Request;
use crate::covers::Shape;
use crate::format::{ago, clock};
use crate::home::{CarryOn, carry_on, heard_lately, tiles};
use crate::models::Rows;
use crate::{Activity, AppWindow, CardRow, Home, Nav, Page, SongRow};

/// How long to keep the history before loading it again.
const FRESH: Duration = Duration::from_secs(10 * 60);
/// How long to wait after a failed load if Spotify doesn't say.
const RETRY: Duration = Duration::from_secs(2 * 60);
/// How many songs Spotify's history holds.
const HISTORY: usize = 50;

pub struct HomeState {
    history: RefCell<Vec<Rc<HeardTrack>>>,
    carry_on: RefCell<Option<CarryOn>>,
    loading: Cell<bool>,
    /// Runs while the history is new enough, or until a failed load is tried again.
    fresh: Timer,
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
            fresh: Timer::default(),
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

    pub fn clear(&self) {
        self.history.take();
        self.carry_on.take();
        self.loading.set(false);
        self.fresh.stop();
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
        home.on_open_carry_on(self.on(|ui| {
            let uri = match ui.home.carry_on.borrow().as_ref().map(|c| &c.request) {
                Some(PlayRequest::Context { uri, .. }) => uri.clone(),
                _ => return,
            };
            ui.open_item(&uri);
        }));
        home.on_play_heard(self.on_index(|ui, index| {
            if let Some(heard) = ui.home.heard.get(index) {
                ui.play_in_album(&heard.track, heard.context_uri.as_deref());
            }
        }));

        let activity = window.global::<Activity>();
        activity.set_rows(ModelRc::from(Rc::clone(&self.home.activity)));
        activity.on_refresh(self.on(|ui| ui.load_history()));
        activity.on_play(self.on_index(|ui, index| {
            if let Some(heard) = ui.home.activity.get(index) {
                ui.play_in_album(&heard.track, heard.context_uri.as_deref());
            }
        }));
    }

    /// Loads what Home has kept for too long, if it is on show.
    pub(super) fn refresh_home(&self) {
        let mut on_show = false;
        self.with_window(|window| on_show = window.global::<Nav>().get_page() == Page::Home);
        if on_show {
            self.load_history();
            self.refresh_parts();
        }
    }

    /// Loads the history, unless it is recent or already loading.
    pub(super) fn load_history(&self) {
        if !self.is_signed_in() || self.home.loading.get() || self.home.fresh.running() {
            return;
        }
        self.home.loading.set(true);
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
                self.show_history(history.into_iter().map(Rc::new).collect());
                self.home.fresh.start(TimerMode::SingleShot, FRESH, || {});
            }
            Err(error) => {
                let wait = error.retry_after_secs.map_or(RETRY, Duration::from_secs);
                let again = error.kind != ErrorKind::QuotaExceeded;
                let ui = self.myself.clone();
                self.home.fresh.start(TimerMode::SingleShot, wait, move || {
                    if let Some(ui) = ui.upgrade().filter(|_| again) {
                        ui.home.fresh.stop();
                        ui.load_history();
                    }
                });
                self.show_home();
            }
        }
    }

    fn show_history(&self, history: Vec<Rc<HeardTrack>>) {
        self.home.heard.show(heard_lately(&history));
        self.home.activity.show(history.clone());
        *self.home.history.borrow_mut() = history;
        self.show_home();
    }

    /// Adds the playing song to the history, so that it needn't be loaded again.
    pub(super) fn remember_heard(&self) {
        let heard = {
            let player = self.player.borrow();
            let history = self.home.history.borrow();
            let Some(track) = &player.track else { return };
            let is_known = history.first().is_some_and(|h| h.track.uri == track.uri);
            if player.status != PlaybackStatus::Playing || history.is_empty() || is_known {
                return;
            }
            HeardTrack {
                track: track.clone(),
                played_at: Some(chrono::Utc::now().to_rfc3339()),
                context_uri: self.shared.context.borrow().clone(),
            }
        };
        let mut history = self.home.history.borrow().clone();
        history.insert(0, Rc::new(heard));
        history.truncate(HISTORY);
        self.show_history(history);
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
            home.set_loading(self.home.loading.get() && history.is_empty());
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
