//! The real window driven without a screen: what the user does, and what gets asked for.

use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use i_slint_backend_testing::ElementHandle;
use slint::platform::{Key, PointerEventButton, WindowEvent};
use slint::{ComponentHandle, LogicalPosition, LogicalSize, Model, SharedString};
use tokio::runtime::Runtime;
use tokio::sync::mpsc::{self, UnboundedReceiver};
use undertone_core::SetupStatus;
use undertone_core::error::{AppError, ErrorKind};
use undertone_core::model::{PlaybackStatus, PlayerState, SoloistStatus};
use undertone_core::spotify::{Page, PlayRequest};

use crate::backend::Command;
use crate::controller::{Event, Request};
use crate::covers::Loader;
use crate::mock::{self, track_row};
use crate::ui::Ui;
use crate::{AppWindow, Nav, Notice, Playback, Playlists, Side, Songs};

struct Harness {
    window: AppWindow,
    ui: Rc<Ui>,
    requests: UnboundedReceiver<Request>,
    loader: Loader,
    /// Never driven, so requested covers stay in the loader's queue.
    _runtime: Runtime,
}

fn harness() -> Harness {
    i_slint_backend_testing::init_no_event_loop();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .expect("runtime");
    let loader = Loader::start(runtime.handle(), Arc::new(mock::Covers), |_, _| {});
    let window = AppWindow::new().expect("window");
    window.window().set_size(LogicalSize::new(1280.0, 820.0));
    let (sender, requests) = mpsc::unbounded_channel();
    let ui = Ui::new(&window, sender, loader.clone());
    Harness {
        window,
        ui,
        requests,
        loader,
        _runtime: runtime,
    }
}

impl Harness {
    fn sign_in(&mut self) {
        self.ui.setup(&SetupStatus {
            has_client_id: true,
            signed_in: true,
            soloist: SoloistStatus::Ready {
                device_name: "test".into(),
            },
        });
    }

    fn load_songs(&mut self) {
        self.sign_in();
        self.ui.event(Event::Songs {
            epoch: 0,
            page: Ok(Page {
                items: (0..50).map(track_row).collect(),
                total: 230,
                next_offset: Some(50),
            }),
        });
        self.sent();
    }

    fn sent(&mut self) -> Vec<Request> {
        std::iter::from_fn(|| self.requests.try_recv().ok()).collect()
    }

    fn commands(&mut self) -> Vec<Command> {
        self.sent()
            .into_iter()
            .filter_map(|request| match request {
                Request::Do(command) => Some(command),
                _ => None,
            })
            .collect()
    }

    fn element(&self, label: &str) -> ElementHandle {
        ElementHandle::find_by_accessible_label(&self.window, label)
            .next()
            .unwrap_or_else(|| panic!("nothing is labelled {label:?}"))
    }

    fn song(&self, index: u32) -> ElementHandle {
        let start = format!("{} by ", track_row(index).track.name);
        i_slint_backend_testing::ElementQuery::from_root(&self.window)
            .match_predicate(move |element| {
                element
                    .accessible_label()
                    .is_some_and(|label| label.starts_with(&start))
            })
            .find_first()
            .expect("the song's row")
    }

    fn press(&self, key: impl Into<SharedString>) {
        let text = key.into();
        let window = self.window.window();
        window.dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
        window.dispatch_event(WindowEvent::KeyReleased { text });
    }

    fn click(&self, element: &ElementHandle) {
        let (at, size) = (element.absolute_position(), element.size());
        let position = LogicalPosition::new(at.x + size.width / 2.0, at.y + size.height / 2.0);
        let button = PointerEventButton::Left;
        let window = self.window.window();
        window.dispatch_event(WindowEvent::PointerPressed { position, button });
        window.dispatch_event(WindowEvent::PointerReleased { position, button });
    }
}

fn first_uri(commands: &[Command]) -> &str {
    match commands {
        [Command::Play(PlayRequest::Tracks { uris, .. })] => &uris[0],
        _ => panic!("expected one song to be played"),
    }
}

fn playing(status: PlaybackStatus) -> PlayerState {
    PlayerState {
        status,
        track: Some(track_row(2).track),
        volume: 70,
        ..PlayerState::default()
    }
}

#[test]
fn the_keyboard_selects_and_plays_a_song() {
    let mut app = harness();
    app.load_songs();

    app.click(&app.song(0));
    app.press(Key::DownArrow);
    app.press(Key::DownArrow);
    app.press(Key::Return);

    assert_eq!(app.window.global::<Songs>().get_selected(), 2);
    assert_eq!(first_uri(&app.commands()), track_row(2).track.uri);
}

#[test]
fn jumping_to_the_end_scrolls_there_and_loads_the_next_page() {
    let mut app = harness();
    app.load_songs();
    app.click(&app.song(0));

    app.press(Key::End);
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(100));

    assert_eq!(app.window.global::<Songs>().get_selected(), 49);
    app.song(49);
    assert!(matches!(
        app.sent()[..],
        [Request::Songs { offset: 50, .. }]
    ));
}

#[test]
fn a_screen_reader_can_play_a_song() {
    let mut app = harness();
    app.load_songs();

    app.song(3).invoke_accessible_default_action();

    assert_eq!(first_uri(&app.commands()), track_row(3).track.uri);
}

#[test]
fn the_transport_follows_the_player() {
    let mut app = harness();
    app.load_songs();

    app.ui.player(playing(PlaybackStatus::Playing));
    app.sent();
    app.element("Pause").invoke_accessible_default_action();
    assert!(matches!(app.commands()[..], [Command::Pause]));

    app.ui.player(playing(PlaybackStatus::Paused));
    app.element("Play").invoke_accessible_default_action();
    assert!(matches!(app.commands()[..], [Command::Resume]));

    app.element("Mute").invoke_accessible_default_action();
    assert!(matches!(app.commands()[..], [Command::Volume(0)]));
    app.ui.player(PlayerState {
        volume: 0,
        ..playing(PlaybackStatus::Paused)
    });
    app.element("Unmute").invoke_accessible_default_action();
    assert!(matches!(app.commands()[..], [Command::Volume(70)]));
}

#[test]
fn a_new_song_is_marked_and_checked_for_being_saved() {
    let mut app = harness();
    app.load_songs();

    app.ui.player(playing(PlaybackStatus::Playing));

    let uri = track_row(2).track.uri;
    assert!(matches!(&app.sent()[..], [Request::CheckSaved(asked)] if *asked == uri));
    let rows = app.window.global::<Songs>().get_rows();
    assert!(rows.row_data(2).expect("row").current);
    assert!(!rows.row_data(1).expect("row").current);

    // An answer about some other song is ignored.
    app.ui.event(Event::Saved {
        uri: "spotify:track:other".into(),
        saved: true,
    });
    assert!(!app.window.global::<Playback>().get_saved());
    app.ui.event(Event::Saved {
        uri: uri.clone(),
        saved: true,
    });
    app.element("Remove from saved songs")
        .invoke_accessible_default_action();
    assert!(matches!(
        &app.commands()[..],
        [Command::SetSaved { saved: false, .. }]
    ));
}

#[test]
fn only_the_covers_on_screen_are_asked_for() {
    let mut app = harness();
    app.load_songs();

    app.song(0);

    let waiting = app.loader.waiting();
    assert!((1..30).contains(&waiting), "{waiting} covers");
}

#[test]
fn the_right_column_switches_views_and_closes() {
    let app = harness();
    let side = || app.window.global::<Nav>().get_side();
    let press = |label| app.element(label).invoke_accessible_default_action();
    assert_eq!(side(), Side::NowPlaying);

    press("Show what is coming up");
    assert_eq!(side(), Side::ComingUp);
    press("Show what is coming up");
    assert_eq!(side(), Side::Closed);
    press("Show the now playing panel");
    assert_eq!(side(), Side::NowPlaying);
    press("Close Now playing");
    assert_eq!(side(), Side::Closed);
}

#[test]
fn a_failed_page_is_shown_and_can_be_retried() {
    let mut app = harness();
    app.sign_in();
    app.sent();

    app.ui.event(Event::Songs {
        epoch: 0,
        page: Err(AppError::new(ErrorKind::Network, "Couldn't reach Spotify.")),
    });

    assert_eq!(
        app.window.global::<Notice>().get_error(),
        "Couldn't reach Spotify."
    );
    app.element("Try loading songs again")
        .invoke_accessible_default_action();
    assert!(matches!(app.sent()[..], [Request::Songs { offset: 0, .. }]));
}

#[test]
fn signing_out_empties_the_lists_and_drops_late_pages() {
    let mut app = harness();
    app.load_songs();

    app.ui.setup(&SetupStatus {
        has_client_id: true,
        signed_in: false,
        soloist: SoloistStatus::Starting,
    });
    app.ui.event(Event::Songs {
        epoch: 0,
        page: Ok(Page {
            items: vec![track_row(50)],
            total: 230,
            next_offset: Some(51),
        }),
    });

    assert_eq!(app.window.global::<Songs>().get_rows().row_count(), 0);
    assert_eq!(app.window.global::<Playlists>().get_rows().row_count(), 0);
}
