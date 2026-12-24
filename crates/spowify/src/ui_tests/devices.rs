//! Tests the Connect panel and playback on other devices.

use spowify_core::spotify::{ConnectDevice, Playback as Remote, RemoteCommand};

use super::*;
use crate::Devices;
use crate::mock::devices;

fn on_the_speaker(status: PlaybackStatus) -> Remote {
    Remote {
        device: ConnectDevice {
            active: true,
            ..devices().remove(1)
        },
        state: PlayerState {
            position_at: crate::format::now_ms(),
            ..playing(status)
        },
    }
}

impl Harness {
    fn playback_arrives(&self, playback: Option<Remote>) {
        self.ui.event(Event::Playback(Ok(playback.map(Box::new))));
    }

    /// Counts the questions about other devices within a time.
    fn questions(&self, milliseconds: u64) -> usize {
        self.wait(milliseconds);
        let sent = self.all_sent();
        sent.iter()
            .filter(|request| matches!(request, Request::Playback))
            .count()
    }
}

#[test]
fn the_panel_lists_devices_and_moves_playback() {
    let app = harness();
    app.load_library();
    app.ui.player(PlayerState {
        active: true,
        ..playing(PlaybackStatus::Playing)
    });
    app.window.global::<Nav>().set_side(Side::Connect);
    app.settle();
    assert!(app.sent().iter().any(|r| matches!(r, Request::Devices)));
    app.ui.event(Event::Devices(Ok(devices())));

    let panel = app.window.global::<Devices>();
    assert!(panel.get_current().this_app);
    assert_eq!(panel.get_rows().row_count(), 3);
    app.element("Play on Living room TV, unavailable");
    app.element("Play on Kitchen speaker")
        .invoke_accessible_default_action();
    let commands = app.commands();
    assert!(
        matches!(&commands[..], [Command::Transfer(device)] if device.name == "Kitchen speaker")
    );

    let asks = |app: &Harness| {
        app.wait(11_000);
        app.sent().iter().any(|r| matches!(r, Request::Devices))
    };
    assert!(asks(&app));
    app.window.global::<Nav>().set_side(Side::Closed);
    app.wait(500);
    app.sent();
    assert!(!asks(&app));
}

#[test]
fn another_device_takes_over_the_player_bar() {
    let app = harness();
    app.load_library();
    app.questions(100);
    app.playback_arrives(Some(on_the_speaker(PlaybackStatus::Playing)));

    let panel = app.window.global::<Devices>();
    assert_eq!(panel.get_elsewhere(), "Kitchen speaker");
    let bar = app.window.global::<Playback>();
    assert!(bar.get_playing());
    assert_eq!(bar.get_title(), track_row(2).track.name.as_str());
    app.element("Playing on Kitchen speaker")
        .invoke_accessible_default_action();
    assert_eq!(app.window.global::<Nav>().get_side(), Side::Connect);
    app.sent();

    // The change shows before Spotify confirms it.
    app.element("Pause").invoke_accessible_default_action();
    assert!(matches!(
        &app.commands()[..],
        [Command::Remote { device, command: RemoteCommand::Pause }] if device == "kitchen"
    ));
    assert!(!bar.get_playing());
    bar.invoke_set_volume(30.0);
    assert!(matches!(
        &app.commands()[..],
        [Command::RemoteVolume { volume: 30, .. }]
    ));
    app.open(&playlist(0).uri);
    app.sent();
    let nav = app.window.global::<Nav>();
    nav.invoke_play_item(playlist(1).uri.into());
    assert!(matches!(&app.commands()[..], [Command::PlayOn { .. }]));

    // A paused device stays, but one that has gone gives the bar back.
    app.playback_arrives(Some(on_the_speaker(PlaybackStatus::Paused)));
    assert_eq!(panel.get_elsewhere(), "Kitchen speaker");
    app.playback_arrives(None);
    assert_eq!(panel.get_elsewhere(), "");
    assert_eq!(bar.get_title(), "");
}

#[test]
fn playing_here_wins_over_another_device() {
    let app = harness();
    app.load_library();
    app.playback_arrives(Some(on_the_speaker(PlaybackStatus::Playing)));

    app.ui.player(PlayerState {
        active: true,
        track: Some(track_row(4).track),
        ..playing(PlaybackStatus::Playing)
    });

    assert_eq!(app.window.global::<Devices>().get_elsewhere(), "");
    assert_eq!(
        app.window.global::<Playback>().get_title(),
        track_row(4).track.name.as_str()
    );
    assert_eq!(app.questions(40_000), 0);
    app.playback_arrives(Some(on_the_speaker(PlaybackStatus::Playing)));
    assert_eq!(app.window.global::<Devices>().get_elsewhere(), "");
}

#[test]
fn other_devices_are_only_followed_while_the_window_shows() {
    let app = harness();
    app.load_library();
    assert_eq!(app.questions(200), 1);
    app.playback_arrives(Some(on_the_speaker(PlaybackStatus::Playing)));
    assert_eq!(app.questions(6_000), 1);
    app.playback_arrives(None);
    assert_eq!(
        app.questions(20_000),
        0,
        "nothing plays, so there is no rush"
    );
    assert_eq!(app.questions(12_000), 1);

    let busy = AppError {
        retry_after_secs: Some(90),
        ..AppError::new(ErrorKind::RateLimited, "Slow down.")
    };
    app.ui.event(Event::Playback(Err(busy)));
    assert_eq!(app.window.global::<Notice>().get_error(), "");
    assert_eq!(app.questions(85_000), 0);
    assert_eq!(app.questions(10_000), 1);
    app.playback_arrives(None);

    let frame = app.window.global::<Frame>();
    frame.set_active(true);
    app.settle();
    app.questions(100);
    app.playback_arrives(None);
    frame.set_minimized(true);
    assert_eq!(app.questions(120_000), 0);
    frame.set_minimized(false);
    assert_eq!(app.questions(100), 1);
}

#[test]
fn a_device_without_volume_or_control_says_so() {
    let app = harness();
    app.load_library();
    let mut phone = on_the_speaker(PlaybackStatus::Playing);
    phone.device = ConnectDevice {
        active: true,
        ..devices().remove(2)
    };
    app.playback_arrives(Some(phone.clone()));
    assert!(!app.window.global::<Devices>().get_can_set_volume());

    phone.device.id = None;
    app.playback_arrives(Some(phone));
    app.sent();
    app.element("Pause").invoke_accessible_default_action();
    assert!(app.commands().is_empty());
    assert!(!app.window.global::<Notice>().get_error().is_empty());
}
