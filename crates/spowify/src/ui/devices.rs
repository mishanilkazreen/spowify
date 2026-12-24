//! Handles the Connect panel and playback on other devices.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use slint::{ComponentHandle, Model, ModelRc, Timer, TimerMode, VecModel};
use spowify_core::error::Result;
use spowify_core::model::{PlayerState, RepeatMode};
use spowify_core::spotify::{ConnectDevice, PlayRequest, Playback, RemoteCommand};

use super::Ui;
use super::player::is_playing;
use crate::backend::{Command, HelpPage};
use crate::controller::Request;
use crate::format::{now_ms, position_ms};
use crate::{AppWindow, DeviceKind, DeviceRow, Devices, Frame, Theme};

/// How often to load the devices while the panel is open.
const REFRESH: Duration = Duration::from_secs(10);
/// The longest wait between those loads while nothing changes.
const REFRESH_SLOWEST: Duration = Duration::from_secs(30);
/// Gives Spotify time to carry out a change before asking for the result.
const SETTLE: Duration = Duration::from_secs(1);
/// How often to ask what another device plays.
const FOLLOW: Duration = Duration::from_secs(5);
/// The longest wait while another device keeps playing the same song.
const FOLLOW_SLOWEST: Duration = Duration::from_secs(15);
/// How often to ask while nothing is known to play, at first.
const LOOK: Duration = Duration::from_secs(30);
/// The longest wait while nothing changes.
const IDLE_SLOWEST: Duration = Duration::from_secs(120);
/// How long to wait after an error if Spotify doesn't say.
const REST: Duration = Duration::from_secs(60);
/// Positions this close together count as the same.
const DRIFT_MS: u64 = 1_500;

#[derive(Default)]
pub struct DeviceState {
    /// Every device in Spotify's last answer.
    known: RefCell<Vec<ConnectDevice>>,
    /// The devices in the panel's rows.
    shown: RefCell<Vec<ConnectDevice>>,
    /// What this app plays, or last played.
    here: RefCell<PlayerState>,
    /// What another device plays.
    elsewhere: RefCell<Option<Playback>>,
    is_watched: Cell<bool>,
    /// The number of answers in a row that changed nothing.
    quiet: Cell<u32>,
    refresh: Timer,
    follow: Timer,
}

impl DeviceState {
    pub fn clear(&self) {
        self.known.take();
        self.shown.take();
        self.elsewhere.take();
        self.follow.stop();
    }

    /// Returns what this app plays, or last played.
    pub fn here(&self) -> PlayerState {
        self.here.borrow().clone()
    }

    fn remote_id(&self) -> Option<String> {
        self.elsewhere.borrow().as_ref()?.device.id.clone()
    }
}

impl Ui {
    pub(super) fn connect_devices(self: &Rc<Self>, window: &AppWindow) {
        let devices = window.global::<Devices>();
        devices.on_watch(self.on_value(|ui, open: bool| ui.watch_devices(open)));
        devices.on_back_in_window(self.on(|ui| {
            ui.follow_soon(Duration::ZERO);
            ui.refresh_home();
        }));
        devices.on_choose(self.on_index(|ui, index| ui.choose_device(index)));
        devices.on_missing_help(self.on(|ui| {
            ui.run(Command::OpenHelp(HelpPage::MissingDevice));
        }));
        devices.on_supported_help(self.on(|ui| {
            ui.run(Command::OpenHelp(HelpPage::SupportedDevices));
        }));
    }

    fn is_visible(&self) -> bool {
        let window = self.window.upgrade();
        window.is_some_and(|window| !window.global::<Frame>().get_minimized())
    }

    /// Loads the devices regularly while the panel is open.
    fn watch_devices(&self, open: bool) {
        self.devices.is_watched.set(open);
        if !open {
            return self.devices.refresh.stop();
        }
        self.load_devices();
        let ui = self.myself.clone();
        self.devices
            .refresh
            .start(TimerMode::Repeated, REFRESH, move || {
                if let Some(ui) = ui.upgrade().filter(|ui| ui.is_visible()) {
                    ui.load_devices();
                }
            });
    }

    fn load_devices(&self) {
        if !self.is_signed_in() {
            return;
        }
        let is_first = self.devices.known.borrow().is_empty();
        self.with_window(|window| window.global::<Devices>().set_loading(is_first));
        self.send(Request::Devices);
    }

    pub(super) fn devices_arrived(&self, devices: Result<Vec<ConnectDevice>>) {
        self.with_window(|window| window.global::<Devices>().set_loading(false));
        match devices {
            Ok(devices) => {
                let refresh = &self.devices.refresh;
                let wait = if *self.devices.known.borrow() == devices {
                    (refresh.interval() + REFRESH).min(REFRESH_SLOWEST)
                } else {
                    REFRESH
                };
                if refresh.running() && refresh.interval() != wait {
                    refresh.set_interval(wait);
                }
                self.devices.known.replace(devices);
            }
            // Later answers can fail quietly, because the last list still shows.
            Err(error) if self.devices.known.borrow().is_empty() => {
                self.report(&error);
            }
            Err(_) => {}
        }
        self.show_devices();
    }

    pub(super) fn show_devices(&self) {
        let is_here = self.devices.here.borrow().active;
        let elsewhere = self.devices.elsewhere.borrow();
        let known = self.devices.known.borrow();
        let current = if is_here {
            known.iter().find(|device| device.is_this_app)
        } else {
            let elsewhere = elsewhere.as_ref().map(|playback| &playback.device);
            elsewhere.or_else(|| known.iter().find(|device| device.active))
        };
        let others: Vec<_> = known
            .iter()
            .filter(|device| current.is_none_or(|current| !is_same(device, current)))
            .cloned()
            .collect();
        self.with_window(|window| {
            let devices = window.global::<Devices>();
            if *self.devices.shown.borrow() != others || devices.get_rows().row_count() == 0 {
                let rows: Vec<_> = others.iter().map(device_row).collect();
                devices.set_rows(ModelRc::new(VecModel::from(rows)));
            }
            devices.set_has_current(current.is_some());
            devices.set_current(current.map(device_row).unwrap_or_default());
            devices.set_can_set_volume(
                current.is_some_and(|device| device.is_this_app || device.supports_volume),
            );
            let other = elsewhere.as_ref().map(|playback| &playback.device);
            devices.set_elsewhere(
                other
                    .map(|device| (&device.name).into())
                    .unwrap_or_default(),
            );
            devices.set_elsewhere_kind(other.map(kind).unwrap_or_default());
            window.global::<Theme>().set_elsewhere(other.is_some());
        });
        self.devices.shown.replace(others);
    }

    fn choose_device(&self, index: i32) {
        let device = usize::try_from(index)
            .ok()
            .and_then(|index| self.devices.shown.borrow().get(index).cloned());
        if let Some(device) = device {
            self.run(Command::Transfer(device));
            self.follow_soon(SETTLE);
            let ui = self.myself.clone();
            Timer::single_shot(SETTLE, move || {
                if let Some(ui) = ui.upgrade().filter(|ui| ui.devices.is_watched.get()) {
                    ui.load_devices();
                }
            });
        }
    }

    /// Shows the state of this app's player, unless another device is playing.
    pub fn player(&self, state: PlayerState) {
        let was_here = self.devices.here.replace(state.clone()).active;
        if state.active {
            self.devices.follow.stop();
            self.devices.elsewhere.take();
        } else if was_here {
            self.follow_soon(SETTLE);
        }
        if was_here != state.active {
            self.show_devices();
        }
        if self.devices.elsewhere.borrow().is_none() {
            self.show_player(state);
        }
    }

    /// Asks what other devices play after a while, at the usual pace from then on.
    fn follow_soon(&self, wait: Duration) {
        self.devices.quiet.set(0);
        self.follow_after(wait);
    }

    /// Asks what other devices play after a while, and keeps asking.
    pub(super) fn follow_after(&self, wait: Duration) {
        if !self.is_signed_in() {
            return;
        }
        let ui = self.myself.clone();
        self.devices
            .follow
            .start(TimerMode::SingleShot, wait, move || {
                // Coming back to the window starts this again.
                let Some(ui) = ui.upgrade().filter(|ui| ui.is_visible()) else {
                    return;
                };
                if !ui.devices.here.borrow().active {
                    ui.send(Request::Playback);
                }
            });
    }

    pub(super) fn playback_arrived(&self, playback: Result<Option<Box<Playback>>>) {
        if self.devices.here.borrow().active {
            return;
        }
        let playback = match playback {
            Ok(playback) => playback.map(|playback| *playback),
            Err(error) => {
                let wait = error.retry_after_secs.map_or(REST, Duration::from_secs);
                return self.follow_after(wait);
            }
        };
        let before = self.devices.elsewhere.take();
        // A paused device only stays if it was playing before.
        let now = playback.filter(|now| {
            let was_there = before
                .as_ref()
                .is_some_and(|b| is_same(&b.device, &now.device));
            !now.device.is_this_app
                && now.state.track.is_some()
                && (was_there || is_playing(now.state.status))
        });
        let state = match (&before, &now) {
            (None, None) => None,
            (Some(before), Some(now)) if is_unchanged(&before.state, &now.state) => None,
            (_, Some(now)) => Some(now.state.clone()),
            (Some(_), None) => Some(self.devices.here.borrow().clone()),
        };
        let quiet = if state.is_some() {
            0
        } else {
            self.devices.quiet.get() + 1
        };
        self.devices.quiet.set(quiet);
        self.follow_after(next_question(now.as_ref(), quiet));
        self.devices.elsewhere.replace(now);
        self.show_devices();
        if let Some(state) = state {
            self.show_player(state);
        }
    }

    /// Controls the device that is playing.
    pub(super) fn control(&self, here: Command, elsewhere: RemoteCommand) {
        let Some(device) = self.devices.remote_id() else {
            if self.devices.elsewhere.borrow().is_some() {
                return self.show_error("Spotify doesn't let other apps control that device.");
            }
            return self.run(here);
        };
        self.run(Command::Remote {
            device,
            command: elsewhere,
        });
        self.expect_elsewhere(|state| foresee(state, elsewhere));
    }

    pub(super) fn set_volume(&self, volume: u8) {
        let Some(device) = self.devices.remote_id() else {
            return self.run(Command::Volume(volume));
        };
        self.run(Command::RemoteVolume { device, volume });
        self.expect_elsewhere(|state| state.volume = volume);
    }

    /// Starts playback on the device that is playing.
    pub(super) fn play(&self, request: PlayRequest) {
        self.playing_liked_songs.set(false);
        match self.devices.remote_id() {
            Some(device) => {
                self.run(Command::PlayOn { device, request });
                self.follow_soon(SETTLE);
            }
            None => self.run(Command::Play(request)),
        }
    }

    /// Shows a change on the other device before Spotify confirms it.
    fn expect_elsewhere(&self, change: impl FnOnce(&mut PlayerState)) {
        let state = {
            let mut elsewhere = self.devices.elsewhere.borrow_mut();
            elsewhere.as_mut().map(|playback| {
                let state = &mut playback.state;
                let now = now_ms();
                state.position_ms = position_ms(state, now);
                state.position_at = now;
                change(state);
                state.clone()
            })
        };
        if let Some(state) = state {
            self.show_player(state);
            self.follow_soon(SETTLE);
        }
    }
}

/// Returns how long to wait before asking again, given how often nothing has changed.
fn next_question(elsewhere: Option<&Playback>, quiet: u32) -> Duration {
    let Some(playback) = elsewhere else {
        return (LOOK * (1 << quiet.min(2))).min(IDLE_SLOWEST);
    };
    let state = &playback.state;
    let slower = FOLLOW * (quiet.min(11) + 1);
    let Some(track) = state.track.as_ref().filter(|_| is_playing(state.status)) else {
        return slower.min(REST);
    };
    let left = track
        .duration_ms
        .saturating_sub(position_ms(state, now_ms()));
    // Asks again just after the song ends.
    let end = Duration::from_millis(left) + SETTLE;
    slower.min(FOLLOW_SLOWEST).min(end.max(FOLLOW))
}

fn foresee(state: &mut PlayerState, command: RemoteCommand) {
    use spowify_core::model::PlaybackStatus;
    match command {
        RemoteCommand::Resume => state.status = PlaybackStatus::Playing,
        RemoteCommand::Pause => state.status = PlaybackStatus::Paused,
        RemoteCommand::Seek(position) => state.position_ms = position,
        RemoteCommand::Shuffle(on) => state.shuffle = on,
        RemoteCommand::Repeat(mode) => state.repeat = mode,
        // Only the device knows which song comes next.
        RemoteCommand::Next | RemoteCommand::Previous => {}
    }
}

fn is_unchanged(before: &PlayerState, now: &PlayerState) -> bool {
    let time = now_ms();
    let uri = |state: &PlayerState| state.track.as_ref().map(|track| track.uri.clone());
    let modes = |state: &PlayerState| -> (bool, RepeatMode, u8) {
        (state.shuffle, state.repeat, state.volume)
    };
    uri(before) == uri(now)
        && before.status == now.status
        && before.context_uri == now.context_uri
        && modes(before) == modes(now)
        && position_ms(before, time).abs_diff(position_ms(now, time)) < DRIFT_MS
}

fn is_same(a: &ConnectDevice, b: &ConnectDevice) -> bool {
    a.is_this_app == b.is_this_app && a.id == b.id && a.name == b.name
}

fn device_row(device: &ConnectDevice) -> DeviceRow {
    DeviceRow {
        name: (&device.name).into(),
        kind: kind(device),
        usable: device.is_this_app || (device.id.is_some() && !device.restricted),
        this_app: device.is_this_app,
    }
}

fn kind(device: &ConnectDevice) -> DeviceKind {
    match device.kind.to_ascii_lowercase().as_str() {
        "computer" | "chromebook" => DeviceKind::Computer,
        "smartphone" => DeviceKind::Phone,
        "tablet" => DeviceKind::Tablet,
        "speaker" | "avr" | "audiodongle" | "castaudio" => DeviceKind::Speaker,
        "tv" | "stb" | "castvideo" => DeviceKind::Tv,
        "automobile" | "carthing" => DeviceKind::Car,
        "gameconsole" => DeviceKind::Console,
        "smartwatch" => DeviceKind::Watch,
        _ => DeviceKind::Other,
    }
}
