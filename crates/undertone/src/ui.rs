//! Keeps the window's properties in step with the app, and turns what the user
//! does into requests. Lives on the interface thread.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use slint::{ComponentHandle, Image, ModelRc, SharedString, Timer, TimerMode, VecModel};
use tokio::sync::mpsc::UnboundedSender;
use undertone_core::SetupStatus;
use undertone_core::error::Result;
use undertone_core::model::{PlaybackStatus, PlayerState, Queue, RepeatMode, SoloistStatus, Track};
use undertone_core::spotify::{Card, Device, Page, PlayRequest, TrackRow};

use crate::backend::Command;
use crate::controller::{Event, Request};
use crate::covers::{ByteCache, CoverKey, Loader, Pixels};
use crate::format::{clock, now_ms, position_ms};
use crate::library::{Pager, play_from};
use crate::models::Rows;
use crate::{
    AppWindow, DeviceRow, Devices, Nav, Notice, Playback, PlaylistRow, Playlists, QueueRow, Repeat,
    Setup, SoloistStage, SongRow, Songs, Tab,
};

/// Pixels for the small covers in lists, enough for them on a 2x screen.
const THUMBNAIL: u32 = 96;
/// The player bar's cover.
const BAR_COVER: u32 = 160;
const COVER_BYTES: usize = 16 * 1024 * 1024;
const COVER_ENTRIES: usize = 600;
/// How often the elapsed time is redrawn while something plays.
const TICK: Duration = Duration::from_millis(500);
const DEFAULT_VOLUME: u8 = 50;

/// Covers ready to draw. A failed one is remembered as `None`.
struct CoverShelf {
    loaded: RefCell<ByteCache<CoverKey, Option<Image>>>,
    loader: Loader,
}

impl CoverShelf {
    /// The cover if it's loaded. Otherwise a blank one, and it is asked for.
    fn get(&self, url: Option<&str>, side: u32) -> Image {
        let Some(url) = url else {
            return Image::default();
        };
        let key = CoverKey {
            url: url.to_owned(),
            side,
        };
        match self.loaded.borrow_mut().get(&key) {
            Some(cover) => cover.clone().unwrap_or_default(),
            None => {
                self.loader.request(key);
                Image::default()
            }
        }
    }

    fn store(&self, key: CoverKey, pixels: Option<Pixels>) {
        let bytes = pixels.as_ref().map_or(0, |pixels| pixels.as_bytes().len());
        let image = pixels.map(Image::from_rgba8);
        self.loader.finished(&key);
        self.loaded.borrow_mut().insert(key, image, bytes);
    }

    fn clear(&self) {
        self.loader.drop_waiting();
        self.loaded.borrow_mut().clear();
    }
}

pub struct Ui {
    window: slint::Weak<AppWindow>,
    requests: UnboundedSender<Request>,
    covers: Rc<CoverShelf>,
    songs: Rc<Rows<TrackRow, SongRow>>,
    playlists: Rc<Rows<Card, PlaylistRow>>,
    queue: Rc<Rows<Track, QueueRow>>,
    song_pages: RefCell<Pager>,
    playlist_pages: RefCell<Pager>,
    devices: RefCell<Vec<Device>>,
    player: RefCell<PlayerState>,
    current_uri: Rc<RefCell<Option<String>>>,
    /// `None` until the first setup status arrives.
    signed_in: Cell<Option<bool>>,
    sign_ins_waiting: Cell<u32>,
    volume_before_mute: Cell<u8>,
    ticker: Timer,
}

impl Ui {
    pub fn new(window: &AppWindow, requests: UnboundedSender<Request>, loader: Loader) -> Rc<Self> {
        let covers = Rc::new(CoverShelf {
            loaded: RefCell::new(ByteCache::new(COVER_BYTES, COVER_ENTRIES)),
            loader,
        });
        let current_uri: Rc<RefCell<Option<String>>> = Rc::default();
        let songs = Rc::new(Rows::new({
            let covers = Rc::clone(&covers);
            let current = Rc::clone(&current_uri);
            move |row: &TrackRow| song_row(row, &covers, current.borrow().as_deref())
        }));
        let playlists = Rc::new(Rows::new({
            let covers = Rc::clone(&covers);
            move |card: &Card| PlaylistRow {
                name: (&card.name).into(),
                detail: (&card.subtitle).into(),
                cover: covers.get(card.image_url.as_deref(), THUMBNAIL),
            }
        }));
        let queue = Rc::new(Rows::new({
            let covers = Rc::clone(&covers);
            move |track: &Track| QueueRow {
                title: (&track.name).into(),
                artist: artists(track),
                cover: covers.get(track.image_url.as_deref(), THUMBNAIL),
            }
        }));

        window
            .global::<Songs>()
            .set_rows(ModelRc::from(Rc::clone(&songs)));
        window
            .global::<Playlists>()
            .set_rows(ModelRc::from(Rc::clone(&playlists)));
        window
            .global::<crate::Queue>()
            .set_rows(ModelRc::from(Rc::clone(&queue)));

        let ui = Rc::new(Self {
            window: window.as_weak(),
            requests,
            covers,
            songs,
            playlists,
            queue,
            song_pages: RefCell::default(),
            playlist_pages: RefCell::default(),
            devices: RefCell::default(),
            player: RefCell::default(),
            current_uri,
            signed_in: Cell::new(None),
            sign_ins_waiting: Cell::new(0),
            volume_before_mute: Cell::new(DEFAULT_VOLUME),
            ticker: Timer::default(),
        });
        ui.connect(window);
        ui
    }

    /// Hooks up every callback. The window owns them, and they own the `Ui`,
    /// which holds the window weakly.
    fn connect(self: &Rc<Self>, window: &AppWindow) {
        macro_rules! on {
            ($global:ty, $callback:ident, |$ui:ident $(, $arg:ident)*| $body:expr) => {{
                let $ui = Rc::clone(self);
                window.global::<$global>().$callback(move |$($arg),*| $body);
            }};
        }

        on!(Setup, on_save_client_id, |ui, id| ui
            .run(Command::SaveClientId(id.into())));
        on!(Setup, on_sign_in, |ui| ui.sign_in());
        on!(Setup, on_sign_out, |ui| ui.run(Command::SignOut));
        on!(Setup, on_install, |ui| ui.run(Command::InstallSoloist));
        on!(Setup, on_save_key, |ui, key| ui
            .run(Command::SaveSoloistKey(key.into())));
        on!(Setup, on_restart, |ui| ui.run(Command::RestartSoloist));

        on!(Songs, on_activate, |ui, index| ui.play_song(index));
        on!(Songs, on_need_more, |ui| ui.load_songs());
        on!(Songs, on_retry, |ui| {
            ui.song_pages.borrow_mut().retry();
            ui.load_songs();
        });
        on!(Playlists, on_activate, |ui, index| ui.play_playlist(index));
        on!(Playlists, on_need_more, |ui| ui.load_playlists());
        on!(Playlists, on_retry, |ui| {
            ui.playlist_pages.borrow_mut().retry();
            ui.load_playlists();
        });

        on!(Playback, on_toggle, |ui| ui.toggle());
        on!(Playback, on_next, |ui| ui.run(Command::Next));
        on!(Playback, on_previous, |ui| ui.run(Command::Previous));
        on!(Playback, on_seek, |ui, position| ui
            .run(Command::Seek(position.max(0.0) as u64)));
        on!(Playback, on_set_volume, |ui, volume| ui
            .run(Command::Volume(percent(volume))));
        on!(Playback, on_toggle_mute, |ui| ui.toggle_mute());
        on!(Playback, on_toggle_shuffle, |ui| {
            let shuffle = ui.player.borrow().shuffle;
            ui.run(Command::Shuffle(!shuffle));
        });
        on!(Playback, on_cycle_repeat, |ui| {
            let next = next_repeat(ui.player.borrow().repeat);
            ui.run(Command::Repeat(next));
        });
        on!(Playback, on_toggle_saved, |ui| ui.toggle_saved());

        on!(crate::Devices, on_refresh, |ui| ui.load_devices());
        on!(crate::Devices, on_choose, |ui, index| ui
            .choose_device(index));
    }

    fn send(&self, request: Request) {
        // Fails only while the app is shutting down.
        let _ = self.requests.send(request);
    }

    fn run(&self, command: Command) {
        self.send(Request::Do(command));
    }

    fn with_window(&self, change: impl FnOnce(&AppWindow)) {
        if let Some(window) = self.window.upgrade() {
            change(&window);
        }
    }

    pub fn show_error(&self, message: &str) {
        self.with_window(|window| window.global::<Notice>().set_error(message.into()));
    }

    pub fn setup(&self, status: &SetupStatus) {
        let before = self.signed_in.replace(Some(status.signed_in));
        self.with_window(|window| {
            let setup = window.global::<Setup>();
            let (stage, detail) = stage(&status.soloist);
            setup.set_known(true);
            setup.set_has_client_id(status.has_client_id);
            setup.set_signed_in(status.signed_in);
            setup.set_soloist(stage);
            setup.set_detail(detail.into());

            let nav = window.global::<Nav>();
            let needs_setup = !status.signed_in || needs_the_user(stage);
            if before.is_none() && needs_setup {
                nav.set_tab(Tab::Setup);
            }
        });
        match (before, status.signed_in) {
            (None | Some(false), true) => {
                self.load_songs();
                self.load_playlists();
                self.check_saved();
            }
            (Some(true), false) => self.forget_library(),
            _ => {}
        }
    }

    fn sign_in(&self) {
        self.sign_ins_waiting.set(self.sign_ins_waiting.get() + 1);
        self.with_window(|window| window.global::<Setup>().set_signing_in(true));
        self.run(Command::SignIn);
    }

    fn sign_in_ended(&self, result: Result<()>) {
        let waiting = self.sign_ins_waiting.get().saturating_sub(1);
        self.sign_ins_waiting.set(waiting);
        // A newer attempt cancels older ones, which is not worth reporting.
        if waiting > 0 {
            return;
        }
        self.with_window(|window| window.global::<Setup>().set_signing_in(false));
        if let Err(error) = result {
            self.show_error(&error.message);
        }
    }

    fn forget_library(&self) {
        self.song_pages.borrow_mut().reset();
        self.playlist_pages.borrow_mut().reset();
        self.songs.replace(Vec::new());
        self.playlists.replace(Vec::new());
        self.devices.borrow_mut().clear();
        self.covers.clear();
        self.with_window(|window| {
            window.global::<Songs>().set_selected(0);
            window.global::<Playlists>().set_selected(0);
            window.global::<Playback>().set_saved(false);
        });
        self.show_list_states();
    }

    fn is_signed_in(&self) -> bool {
        self.signed_in.get() == Some(true)
    }

    fn load_songs(&self) {
        if !self.is_signed_in() {
            return;
        }
        let request = self.song_pages.borrow_mut().request();
        if let Some((offset, epoch)) = request {
            self.send(Request::Songs { offset, epoch });
            self.show_list_states();
        }
    }

    fn load_playlists(&self) {
        if !self.is_signed_in() {
            return;
        }
        let request = self.playlist_pages.borrow_mut().request();
        if let Some((offset, epoch)) = request {
            self.send(Request::Playlists { offset, epoch });
            self.show_list_states();
        }
    }

    fn songs_arrived(&self, epoch: u32, page: Result<Page<TrackRow>>) {
        let Some(rows) = self.song_pages.borrow_mut().accept(epoch, page) else {
            return;
        };
        match rows {
            Ok(rows) => {
                // A page of nothing but removed songs adds no row to trigger the next.
                let empty = rows.is_empty();
                self.songs.extend(rows);
                if empty && self.song_pages.borrow().has_more() {
                    self.load_songs();
                }
            }
            Err(error) => self.show_error(&error.message),
        }
        self.show_list_states();
    }

    fn playlists_arrived(&self, epoch: u32, page: Result<Page<Card>>) {
        let Some(cards) = self.playlist_pages.borrow_mut().accept(epoch, page) else {
            return;
        };
        match cards {
            Ok(cards) => {
                let empty = cards.is_empty();
                self.playlists.extend(cards);
                if empty && self.playlist_pages.borrow().has_more() {
                    self.load_playlists();
                }
            }
            Err(error) => self.show_error(&error.message),
        }
        self.show_list_states();
    }

    fn show_list_states(&self) {
        self.with_window(|window| {
            let pages = self.song_pages.borrow();
            let songs = window.global::<Songs>();
            songs.set_loading(pages.is_loading());
            songs.set_failed(pages.has_failed());
            let summary = match pages.total() {
                0 => String::new(),
                total => format!("{total} songs"),
            };
            songs.set_summary(summary.into());

            let pages = self.playlist_pages.borrow();
            let playlists = window.global::<Playlists>();
            playlists.set_loading(pages.is_loading());
            playlists.set_failed(pages.has_failed());
        });
    }

    fn play_song(&self, index: i32) {
        let request = usize::try_from(index)
            .ok()
            .and_then(|index| play_from(&self.songs.items(), index));
        match request {
            Some(request) => self.run(Command::Play(request)),
            None => self.show_error("That song isn't available to play."),
        }
    }

    fn play_playlist(&self, index: i32) {
        let uri = usize::try_from(index).ok().and_then(|index| {
            self.playlists
                .items()
                .get(index)
                .map(|card| card.uri.clone())
        });
        if let Some(uri) = uri {
            self.run(Command::Play(PlayRequest::Context {
                uri,
                offset_uri: None,
            }));
        }
    }

    pub fn player(self: &Rc<Self>, state: PlayerState) {
        let uri = state.track.as_ref().map(|track| track.uri.clone());
        let previous = self.current_uri.replace(uri.clone());
        let track_changed = previous != uri;
        let playing = is_playing(state.status);
        self.player.replace(state);

        if track_changed {
            self.songs.refresh(|row| {
                let row = Some(row.track.uri.as_str());
                row == previous.as_deref() || row == uri.as_deref()
            });
        }
        self.with_window(|window| {
            let playback = window.global::<Playback>();
            let state = self.player.borrow();
            playback.set_playing(playing);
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
            playback.set_title(track.map_or_else(SharedString::default, |t| (&t.name).into()));
            playback.set_artist(track.map_or_else(SharedString::default, artists));
            let duration = track.map_or(0, |track| track.duration_ms);
            playback.set_duration_ms(duration as f32);
            playback.set_duration_text(clock(duration).into());
            if track_changed {
                playback.set_saved(false);
            }
        });
        self.show_bar_cover();
        self.tick();
        if track_changed {
            self.check_saved();
        }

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

    /// Moves the time and the slider, and nothing else.
    fn tick(&self) {
        let position = position_ms(&self.player.borrow(), now_ms());
        self.with_window(|window| {
            let playback = window.global::<Playback>();
            playback.set_position_ms(position as f32);
            playback.set_position_text(clock(position).into());
        });
    }

    fn show_bar_cover(&self) {
        let url = self
            .player
            .borrow()
            .track
            .as_ref()
            .and_then(|track| track.image_url.clone());
        let cover = self.covers.get(url.as_deref(), BAR_COVER);
        self.with_window(|window| window.global::<Playback>().set_cover(cover));
    }

    pub fn queue(&self, queue: Queue) {
        self.queue.replace(
            queue
                .upcoming
                .into_iter()
                .map(|entry| entry.track)
                .collect(),
        );
    }

    fn toggle(&self) {
        let playing = is_playing(self.player.borrow().status);
        self.run(if playing {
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

    fn check_saved(&self) {
        let uri = self.current_uri.borrow().clone();
        if let Some(uri) = uri
            && self.is_signed_in()
        {
            self.send(Request::CheckSaved(uri));
        }
    }

    fn toggle_saved(&self) {
        let Some(uri) = self.current_uri.borrow().clone() else {
            return;
        };
        self.with_window(|window| {
            let saved = !window.global::<Playback>().get_saved();
            self.run(Command::SetSaved { uri, saved });
        });
    }

    fn load_devices(&self) {
        if !self.is_signed_in() {
            return;
        }
        self.with_window(|window| window.global::<Devices>().set_loading(true));
        self.send(Request::Devices);
    }

    fn devices_arrived(&self, devices: Result<Vec<Device>>) {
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

    pub fn event(&self, event: Event) {
        match event {
            Event::Failed(message) => self.show_error(&message),
            Event::SignInEnded(result) => self.sign_in_ended(result),
            Event::Songs { epoch, page } => self.songs_arrived(epoch, page),
            Event::Playlists { epoch, page } => self.playlists_arrived(epoch, page),
            Event::Saved { uri, saved } => {
                if self.current_uri.borrow().as_deref() == Some(uri.as_str()) {
                    self.with_window(|window| window.global::<Playback>().set_saved(saved));
                }
            }
            Event::Devices(devices) => self.devices_arrived(devices),
            Event::Cover { key, pixels } => self.cover_arrived(key, pixels),
        }
    }

    fn cover_arrived(&self, key: CoverKey, pixels: Option<Pixels>) {
        let url = key.url.clone();
        let side = key.side;
        self.covers.store(key, pixels);
        let wanted = |other: Option<&str>| other == Some(url.as_str());
        if side == BAR_COVER {
            self.show_bar_cover();
            return;
        }
        self.songs
            .refresh(|row| wanted(row.track.image_url.as_deref()));
        self.playlists
            .refresh(|card| wanted(card.image_url.as_deref()));
        self.queue
            .refresh(|track| wanted(track.image_url.as_deref()));
    }
}

fn song_row(row: &TrackRow, covers: &CoverShelf, current: Option<&str>) -> SongRow {
    let track = &row.track;
    SongRow {
        title: (&track.name).into(),
        artist: artists(track),
        album: track
            .album
            .as_ref()
            .map_or_else(SharedString::default, |album| (&album.name).into()),
        length: clock(track.duration_ms).into(),
        cover: covers.get(track.image_url.as_deref(), THUMBNAIL),
        playable: track.playable,
        current: current == Some(track.uri.as_str()),
    }
}

fn artists(track: &Track) -> SharedString {
    let names: Vec<&str> = track.artists.iter().map(|a| a.name.as_str()).collect();
    names.join(", ").into()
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

fn stage(status: &SoloistStatus) -> (SoloistStage, String) {
    match status {
        SoloistStatus::NotInstalled => (SoloistStage::NotInstalled, String::new()),
        SoloistStatus::Installing {
            received_bytes,
            total_bytes,
        } => {
            let megabytes = |bytes: u64| bytes as f64 / 1_048_576.0;
            let detail = match total_bytes {
                Some(total) => format!(
                    "{:.1} of {:.1} MB",
                    megabytes(*received_bytes),
                    megabytes(*total)
                ),
                None => format!("{:.1} MB", megabytes(*received_bytes)),
            };
            (SoloistStage::Installing, detail)
        }
        SoloistStatus::NeedsKey => (SoloistStage::NeedsKey, String::new()),
        SoloistStatus::Starting => (SoloistStage::Starting, String::new()),
        SoloistStatus::NeedsPairing { device_name } => {
            (SoloistStage::NeedsPairing, device_name.clone())
        }
        SoloistStatus::Ready { device_name } => (SoloistStage::Ready, device_name.clone()),
        SoloistStatus::Expired => (SoloistStage::Expired, String::new()),
        SoloistStatus::Failed { message } => (SoloistStage::Failed, message.clone()),
    }
}

fn needs_the_user(stage: SoloistStage) -> bool {
    !matches!(
        stage,
        SoloistStage::Checking | SoloistStage::Starting | SoloistStage::Ready
    )
}
