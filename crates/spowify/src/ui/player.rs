//! Handles the player bar, the Now playing panel and the queue.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use slint::{ComponentHandle, Model, ModelRc, SharedString, TimerMode, VecModel};
use spowify_core::error::Result;
use spowify_core::model::{
    PlaybackStatus, PlayerState, Queue, QueueEntry, QueueSource, RepeatMode, Track,
};
use spowify_core::spotify::{Device, PlayRequest};

use super::Ui;
use super::shared::{Shared, artist_links, artists, link};
use crate::backend::Command;
use crate::controller::Request;
use crate::covers::Shape;
use crate::format::{clock, now_ms, position_ms, start_times, wall_clock};
use crate::library::play_tracks;
use crate::models::Rows;
use crate::{AppWindow, DeviceRow, Devices, NameLink, Playback, Repeat, Saved, SongRow, links};

/// How often to update the position while playing.
const TICK: Duration = Duration::from_millis(500);
/// Start times are only updated if they change by more than this.
const START_SLACK_MS: u64 = 1_500;

pub struct Upcoming {
    pub track: Track,
    source: QueueSource,
    starts_at: Option<u64>,
}

pub struct QueueState {
    entries: RefCell<Vec<QueueEntry>>,
    pub rows: Rc<Rows<Upcoming, SongRow>>,
}

impl QueueState {
    pub fn new(shared: &Rc<Shared>) -> Self {
        let shared = Rc::clone(shared);
        Self {
            entries: RefCell::default(),
            rows: Rc::new(Rows::new(move |next: &Upcoming| {
                let time = next.starts_at.map(wall_clock).unwrap_or_default();
                shared.song_row(&next.track, time)
            })),
        }
    }

    pub fn track(&self, uri: &str) -> Option<Track> {
        let entries = self.entries.borrow();
        let mut tracks = entries.iter().map(|entry| &entry.track);
        tracks.find(|track| track.uri == uri).cloned()
    }

    /// Updates the queue. Returns true if start times are known.
    fn show(&self, player: &PlayerState, now_ms: u64) -> bool {
        let entries = self.entries.borrow();
        let lengths: Vec<u64> = entries.iter().map(|e| e.track.duration_ms).collect();
        let times = start_times(player, &lengths, now_ms);
        let time_of = |index: usize| times.as_ref().and_then(|times| times.get(index).copied());

        let unchanged = {
            let shown = self.rows.items();
            shown.len() == entries.len()
                && shown
                    .iter()
                    .zip(&*entries)
                    .enumerate()
                    .all(|(i, (row, entry))| {
                        row.track.uri == entry.track.uri && same_time(row.starts_at, time_of(i))
                    })
        };
        if !unchanged {
            let rows = entries.iter().enumerate().map(|(index, entry)| {
                Rc::new(Upcoming {
                    track: entry.track.clone(),
                    source: entry.source,
                    starts_at: time_of(index),
                })
            });
            self.rows.show(rows.collect());
        }
        times.is_some()
    }
}

fn same_time(a: Option<u64>, b: Option<u64>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => a.abs_diff(b) < START_SLACK_MS,
        (a, b) => a == b,
    }
}

impl Ui {
    pub(super) fn connect_player(self: &Rc<Self>, window: &AppWindow) {
        let playback = window.global::<Playback>();
        playback.on_toggle(self.on(|ui| ui.toggle()));
        playback.on_next(self.on(|ui| ui.run(Command::Next)));
        playback.on_previous(self.on(|ui| ui.run(Command::Previous)));
        playback.on_seek(self.on_value(|ui, position: f32| {
            ui.run(Command::Seek(position.max(0.0) as u64));
        }));
        playback.on_set_volume(self.on_value(|ui, volume: f32| {
            ui.run(Command::Volume(percent(volume)));
        }));
        playback.on_toggle_mute(self.on(|ui| ui.toggle_mute()));
        playback.on_toggle_shuffle(self.on(|ui| {
            let shuffle = ui.player.borrow().shuffle;
            ui.run(Command::Shuffle(!shuffle));
        }));
        playback.on_cycle_repeat(self.on(|ui| {
            let next = next_repeat(ui.player.borrow().repeat);
            ui.run(Command::Repeat(next));
        }));
        playback.on_open_in_spotify(self.on(|ui| {
            let uri = ui.shared.song.borrow().clone();
            if let Some(uri) = uri {
                ui.run(Command::OpenInSpotify(uri));
            }
        }));

        let queue = window.global::<crate::Queue>();
        queue.set_rows(ModelRc::from(Rc::clone(&self.queue.rows)));
        queue.on_play(self.on_index(|ui, index| ui.play_upcoming(index)));

        let devices = window.global::<Devices>();
        devices.on_refresh(self.on(|ui| ui.load_devices()));
        devices.on_choose(self.on_index(|ui, index| ui.choose_device(index)));
    }

    pub(super) fn is_playing(&self) -> bool {
        is_playing(self.player.borrow().status)
    }

    pub(super) fn play(&self, request: PlayRequest) {
        self.playing_liked_songs.set(false);
        self.run(Command::Play(request));
    }

    pub fn player(self: &Rc<Self>, state: PlayerState) {
        let uri = state.track.as_ref().map(|track| track.uri.clone());
        let context = self.context_of(&state);
        let playing = is_playing(state.status);
        self.player.replace(state);
        self.song_changed(uri);
        self.context_changed(context);
        self.show_playback();
        self.show_page_playing();
        self.show_artist_playing();
        self.show_queue();
        self.show_lyrics();
        self.tick();

        if !playing {
            self.ticker.stop();
        } else if !self.ticker.running() {
            let ui = Rc::downgrade(self);
            self.ticker.start(TimerMode::Repeated, TICK, move || {
                if let Some(ui) = ui.upgrade() {
                    ui.tick();
                }
            });
        }
    }

    /// Returns what is playing from. Liked songs are sent as a list of tracks, so the player can't
    /// report them.
    fn context_of(&self, state: &PlayerState) -> Option<String> {
        match state.context_uri.as_deref() {
            Some(uri) if links::is_liked_songs(uri) => Some(links::LIKED.into()),
            Some(uri) => Some(uri.to_owned()),
            None => {
                let uri = &state.track.as_ref()?.uri;
                let liked = self.shared.saved.borrow().is_liked(uri) == Some(true);
                (self.playing_liked_songs.get() && liked).then(|| links::LIKED.to_owned())
            }
        }
    }

    fn song_changed(&self, uri: Option<String>) {
        let previous = self.shared.song.replace(uri.clone());
        if previous == uri {
            return;
        }
        self.refresh_songs(|other| {
            [&previous, &uri]
                .into_iter()
                .any(|uri| uri.as_deref() == Some(other))
        });
        self.check_saved(uri.as_deref().into_iter());
        self.show_now();
    }

    fn context_changed(&self, context: Option<String>) {
        let previous = self.shared.context.replace(context.clone());
        if previous == context {
            return;
        }
        let affected = |uri: &str| {
            [&previous, &context]
                .into_iter()
                .any(|context| context.as_deref() == Some(uri))
        };
        self.library.refresh(|card| affected(&card.uri));
        self.home.tiles.refresh(|card| affected(&card.uri));
        self.search.refresh_cards(|card| affected(&card.uri));
        self.artist.albums.refresh(|card| affected(&card.uri));
        self.now.more.refresh(|card| affected(&card.uri));
        self.show_home();
    }

    fn show_playback(&self) {
        let state = self.player.borrow();
        self.with_window(|window| {
            let playback = window.global::<Playback>();
            playback.set_playing(is_playing(state.status));
            playback.set_shuffle(state.shuffle);
            playback.set_repeat(match state.repeat {
                RepeatMode::Off => Repeat::Off,
                RepeatMode::Context => Repeat::All,
                RepeatMode::Track => Repeat::One,
            });
            playback.set_volume(f32::from(state.volume));
            playback.set_muted(state.volume == 0 && state.track.is_some());
            let track = state.track.as_ref();
            playback.set_has_track(track.is_some());
            playback.set_uri(track.map_or_else(SharedString::default, |t| (&t.uri).into()));
            playback.set_title(track.map_or_else(SharedString::default, |t| (&t.name).into()));
            playback.set_artist(track.map_or_else(SharedString::default, artists));
            playback.set_artists(track.map(artist_links).unwrap_or_default());
            let album = track.and_then(|track| track.album.as_ref());
            playback.set_album(album.map(link).unwrap_or_default());
            playback.set_explicit(track.is_some_and(|track| track.explicit));
            let duration = track.map_or(0, |track| track.duration_ms);
            playback.set_duration_ms(duration as f32);
            playback.set_duration_text(clock(duration).into());
        });
        drop(state);
        self.show_playing_saved();
        self.show_source();
        self.show_player_covers();
    }

    pub(super) fn show_playing_saved(&self) {
        let song = self.shared.song.borrow();
        let saved = song
            .as_deref()
            .map_or(Saved::None, |uri| self.shared.saved_state(uri));
        self.with_window(|window| window.global::<Playback>().set_saved(saved));
    }

    /// Shows the name of the playlist or album being played, or the artist if unknown.
    pub(super) fn show_source(&self) {
        let context = self.shared.context.borrow();
        let known = context
            .as_deref()
            .and_then(|uri| self.library.name_of(uri).or_else(|| self.name_of_page(uri)));
        let page = context.as_deref().filter(|_| known.is_some());
        let page = page.unwrap_or_default().into();
        let source = known.unwrap_or_else(|| {
            let state = self.player.borrow();
            let artist = state.track.as_ref().and_then(|track| track.artists.first());
            artist.map(|artist| artist.name.clone()).unwrap_or_default()
        });
        self.with_window(|window| {
            window.global::<Playback>().set_source(NameLink {
                name: source.into(),
                uri: page,
            });
        });
    }

    fn name_of_page(&self, uri: &str) -> Option<String> {
        if let Some(card) = self.find_card(uri) {
            return Some(card.name.clone());
        }
        let is_page = self.songs.uri() == uri;
        is_page.then(|| self.songs.details().0)
    }

    pub(super) fn show_player_covers(&self) {
        let state = self.player.borrow();
        let url = state.track.as_ref().and_then(|t| t.image_url.as_deref());
        let offered = state.track.as_ref().map_or(&[][..], |t| &t.image_sizes);
        let art = |side| self.shared.art(url, offered, side, Shape::Whole);
        let small = art(|sizes| sizes.bar);
        let large = art(|sizes| sizes.panel);
        self.with_window(|window| {
            let playback = window.global::<Playback>();
            playback.set_cover(small.image);
            playback.set_large_cover(large.image);
            playback.set_tint(large.tint);
        });
    }

    /// Updates the position text and slider.
    fn tick(&self) {
        let position = position_ms(&self.player.borrow(), now_ms());
        self.with_window(|window| {
            let playback = window.global::<Playback>();
            playback.set_position_ms(position as f32);
            playback.set_position_text(clock(position).into());
        });
    }

    pub fn queue(&self, queue: Queue) {
        self.check_saved(queue.upcoming.iter().map(|entry| entry.track.uri.as_str()));
        *self.queue.entries.borrow_mut() = queue.upcoming;
        self.show_queue();
    }

    fn show_queue(&self) {
        let timed = self.queue.show(&self.player.borrow(), now_ms());
        let note = if self.queue.rows.row_count() == 0 {
            "Nothing is queued."
        } else if timed {
            "With start times"
        } else {
            ""
        };
        self.with_window(|window| {
            window
                .global::<crate::Queue>()
                .set_note(SharedString::from(note));
        });
    }

    /// Plays a playlist, album or artist, or pauses it if it is playing.
    pub(super) fn play_item(&self, uri: &str) {
        if self.shared.is_playing_from(uri) {
            return self.toggle();
        }
        self.play(PlayRequest::Context {
            uri: uri.to_owned(),
            offset_uri: None,
        });
    }

    /// Jumps to a song that is coming up.
    fn play_upcoming(&self, index: i32) {
        let Some(next) = self.queue.rows.get(index) else {
            return;
        };
        let context = self.player.borrow().context_uri.clone();
        // Playing it in its context keeps the songs that follow.
        if next.source == QueueSource::Context
            && let Some(uri) = context.filter(|uri| !links::is_liked_songs(uri))
        {
            return self.play(PlayRequest::Context {
                uri,
                offset_uri: Some(next.track.uri.clone()),
            });
        }
        let request = {
            let rows = self.queue.rows.items();
            let first = usize::try_from(index).unwrap_or(0);
            play_tracks(rows.iter().skip(first).map(|next| &next.track))
        };
        if let Some(request) = request {
            self.play(request);
        }
    }

    pub(super) fn toggle(&self) {
        self.run(if self.is_playing() {
            Command::Pause
        } else {
            Command::Resume
        });
    }

    fn toggle_mute(&self) {
        let volume = self.player.borrow().volume;
        if volume > 0 {
            self.volume_before_mute.set(volume);
            self.run(Command::Volume(0));
        } else {
            self.run(Command::Volume(self.volume_before_mute.get()));
        }
    }

    fn load_devices(&self) {
        if !self.is_signed_in() {
            return;
        }
        self.with_window(|window| window.global::<Devices>().set_loading(true));
        self.send(Request::Devices);
    }

    pub(super) fn devices_arrived(&self, devices: Result<Vec<Device>>) {
        self.with_window(|window| window.global::<Devices>().set_loading(false));
        let devices = match devices {
            Ok(devices) => devices,
            Err(error) => return self.show_error(&error.message),
        };
        let rows: Vec<DeviceRow> = devices
            .iter()
            .map(|device| DeviceRow {
                name: (&device.name).into(),
                active: device.active,
                usable: device.id.is_some() && !device.restricted,
            })
            .collect();
        self.devices.replace(devices);
        self.with_window(|window| {
            window
                .global::<Devices>()
                .set_rows(ModelRc::new(VecModel::from(rows)));
        });
    }

    fn choose_device(&self, index: i32) {
        let id = usize::try_from(index)
            .ok()
            .and_then(|index| self.devices.borrow().get(index)?.id.clone());
        if let Some(id) = id {
            self.run(Command::Transfer(id));
        }
    }
}

fn is_playing(status: PlaybackStatus) -> bool {
    matches!(status, PlaybackStatus::Playing | PlaybackStatus::Buffering)
}

fn next_repeat(mode: RepeatMode) -> RepeatMode {
    match mode {
        RepeatMode::Off => RepeatMode::Context,
        RepeatMode::Context => RepeatMode::Track,
        RepeatMode::Track => RepeatMode::Off,
    }
}

fn percent(volume: f32) -> u8 {
    volume.round().clamp(0.0, 100.0) as u8
}
