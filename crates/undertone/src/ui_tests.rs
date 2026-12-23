//! Tests the real window without showing it. They check which requests user actions send.

use std::cell::RefCell;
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
use undertone_core::model::{Queue, QueueEntry, QueueSource};
use undertone_core::spotify::{Card, Page, PlayRequest, PlaylistDetail, TrackRow};

use crate::backend::Command;
use crate::controller::{Event, Placed, Request, Shelf};
use crate::covers::Loader;
use crate::mock::{self, playlist, track_row};
use crate::ui::Ui;
use crate::{
    AppWindow, DialogKind, Dialogs, Home, Kind, Library, Nav, Notice, Order, Playback, Playlists,
    Saved, Saving, Side, Songs,
};

struct Harness {
    window: AppWindow,
    ui: Rc<Ui>,
    requests: RefCell<UnboundedReceiver<Request>>,
    loader: Loader,
    /// This runtime never runs, so requested covers stay in the queue.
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
        requests: RefCell::new(requests),
        loader,
        _runtime: runtime,
    }
}

impl Harness {
    fn sign_in(&self) {
        self.ui.setup(&SetupStatus {
            has_client_id: true,
            signed_in: true,
            soloist: SoloistStatus::Ready {
                device_name: "test".into(),
            },
        });
    }

    /// Signs in and loads the first page of playlists.
    fn load_library(&self) {
        self.sign_in();
        self.ui.event(Event::Library {
            shelf: Shelf::Playlists,
            epoch: 0,
            page: Ok(Page {
                items: (0..6).map(playlist).collect(),
                total: 6,
                next_offset: None,
            }),
        });
        self.sent();
    }

    /// Opens Liked songs and loads its first page.
    fn load_songs(&self) {
        self.sign_in();
        self.window.global::<Library>().invoke_activate(0);
        self.songs_arrive(liked_page(0..50, Some(50)));
        self.sent();
    }

    /// Opens a playlist with `count` songs.
    fn load_playlist(&self, count: u32) {
        self.load_library();
        self.window.global::<Playlists>().invoke_open(0);
        let epoch = self.epoch();
        self.ui.event(Event::Playlist {
            epoch,
            detail: Ok(Box::new(detail(playlist(0), count))),
        });
        self.sent();
    }

    fn songs_arrive(&self, page: Page<TrackRow>) {
        let epoch = self.epoch();
        self.ui.event(Event::Songs {
            epoch,
            page: Ok(page),
        });
    }

    /// Returns the epoch of the last request for songs.
    fn epoch(&self) -> u32 {
        self.sent()
            .iter()
            .rev()
            .find_map(|request| match request {
                Request::Songs { epoch, .. } | Request::Playlist { epoch, .. } => Some(*epoch),
                _ => None,
            })
            .expect("songs were asked for")
    }

    fn titles(&self) -> Vec<SharedString> {
        let rows = self.window.global::<Songs>().get_rows();
        rows.iter().map(|row| row.title).collect()
    }

    fn sent(&self) -> Vec<Request> {
        std::iter::from_fn(|| self.requests.borrow_mut().try_recv().ok()).collect()
    }

    fn commands(&self) -> Vec<Command> {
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

fn liked_page(songs: std::ops::Range<u32>, next_offset: Option<u32>) -> Page<TrackRow> {
    Page {
        items: songs.map(track_row).collect(),
        total: 230,
        next_offset,
    }
}

fn detail(card: Card, songs: u32) -> PlaylistDetail {
    PlaylistDetail {
        card,
        description: "Soup &amp; bread".into(),
        owner_name: "Robin".into(),
        editable: true,
        public: true,
        snapshot_id: String::new(),
        tracks: Some(Page {
            items: (0..songs).map(track_row).collect(),
            total: songs,
            next_offset: None,
        }),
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
    let app = harness();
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
    let app = harness();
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
    let app = harness();
    app.load_songs();

    app.song(3).invoke_accessible_default_action();

    assert_eq!(first_uri(&app.commands()), track_row(3).track.uri);
}

#[test]
fn the_transport_follows_the_player() {
    let app = harness();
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
    let app = harness();
    app.load_songs();

    app.ui.player(playing(PlaybackStatus::Playing));

    let rows = app.window.global::<Songs>().get_rows();
    assert!(rows.row_data(2).expect("row").current);
    assert!(!rows.row_data(1).expect("row").current);
    // Songs in Liked songs are known to be saved, so only other songs are checked.
    assert!(app.sent().is_empty());
    let other = PlayerState {
        track: Some(track_row(200).track),
        ..playing(PlaybackStatus::Playing)
    };
    app.ui.player(other.clone());
    app.ui.player(other);
    let uri = track_row(200).track.uri;
    assert!(matches!(&app.sent()[..], [Request::CheckSaved(asked)] if *asked == [uri.clone()]));

    app.ui.event(Event::CheckedSaved {
        uris: vec![uri],
        saved: Ok(vec![false]),
    });
    assert_eq!(app.window.global::<Playback>().get_saved(), Saved::No);
}

#[test]
fn a_plus_saves_a_song_and_only_then_turns_into_a_tick() {
    let app = harness();
    app.load_playlist(3);
    let uri = track_row(1).track.uri;
    let title = track_row(1).track.name;
    app.ui.event(Event::CheckedSaved {
        uris: vec![uri.clone()],
        saved: Ok(vec![false]),
    });

    let saved = |app: &Harness| {
        let rows = app.window.global::<Songs>().get_rows();
        rows.row_data(1).expect("row").saved
    };
    app.element(&format!("Add {title} to Liked songs"))
        .invoke_accessible_default_action();
    assert!(matches!(
        &app.commands()[..],
        [Command::SetSaved { saved: true, .. }]
    ));
    assert_eq!(saved(&app), Saved::No);

    app.ui.event(Event::Saved { uri, saved: true });
    assert_eq!(saved(&app), Saved::Yes);
    app.element(&format!("Change where {title} is saved"));
}

#[test]
fn the_save_menu_adds_to_and_removes_from_playlists() {
    let app = harness();
    app.load_playlist(3);
    let uri = track_row(1).track.uri;
    let menu = app.window.global::<Saving>();
    menu.invoke_open((&uri).into(), "Song".into());

    // The menu leaves out playlists the user can't edit.
    let rows = menu.get_rows();
    let names: Vec<_> = rows.iter().map(|row| row.name.to_string()).collect();
    let mine = [0, 1, 3, 4].map(|n| playlist(n).name);
    assert_eq!(names[0], "Liked songs");
    assert_eq!(names[1..], mine);
    // The open playlist contains the song.
    assert!(rows.row_data(1).expect("row").inside);
    assert!(!rows.row_data(2).expect("row").inside);

    app.sent();
    menu.invoke_pick(2);
    menu.invoke_pick(2);
    assert!(matches!(
        &app.sent()[..],
        [Request::Place { playlist, inside: true, .. }] if playlist == "p1"
    ));
    app.ui.event(Event::Placed {
        playlist: "p1".into(),
        uri: uri.clone(),
        outcome: Ok(Placed::AlreadyThere),
    });
    assert!(rows.row_data(2).expect("row").inside);
    assert!(menu.get_note().contains("already"));

    menu.invoke_pick(1);
    assert!(matches!(
        &app.sent()[..],
        [Request::Place { inside: false, .. }]
    ));
    app.ui.event(Event::Placed {
        playlist: "p0".into(),
        uri,
        outcome: Ok(Placed::Removed),
    });
    assert_eq!(app.titles().len(), 2);
    assert!(
        app.window
            .global::<Songs>()
            .get_summary()
            .contains("2 songs")
    );
}

#[test]
fn back_and_forward_step_through_the_pages() {
    let app = harness();
    app.load_library();
    let nav = app.window.global::<Nav>();
    assert!(!nav.get_can_go_back());

    app.window.global::<Playlists>().invoke_open(0);
    app.element("About Undertone")
        .invoke_accessible_default_action();
    assert_eq!(nav.get_page(), crate::Page::About);
    app.element("Back").invoke_accessible_default_action();
    assert_eq!(nav.get_page(), crate::Page::Songs);
    assert_eq!(
        app.window.global::<Songs>().get_title(),
        playlist(0).name.as_str()
    );

    app.element("Home").invoke_accessible_default_action();
    assert_eq!(nav.get_page(), crate::Page::Home);
    assert!(!nav.get_can_go_forward());
}

#[test]
fn alt_and_the_arrows_go_back_and_forward() {
    let app = harness();
    app.load_songs();
    app.click(&app.song(0));
    let nav = app.window.global::<Nav>();
    let window = app.window.window();

    window.dispatch_event(WindowEvent::KeyPressed {
        text: Key::Alt.into(),
    });
    app.press(Key::LeftArrow);
    assert_eq!(nav.get_page(), crate::Page::Home);
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(100));
    app.press(Key::RightArrow);
    assert_eq!(nav.get_page(), crate::Page::Songs);
}

#[test]
fn a_playlist_plays_in_its_own_order_until_it_is_sorted() {
    let app = harness();
    app.load_playlist(5);
    assert_eq!(
        app.window.global::<Songs>().get_description(),
        "Soup & bread"
    );

    app.song(2).invoke_accessible_default_action();
    let expected = PlayRequest::Context {
        uri: playlist(0).uri,
        offset_uri: Some(track_row(2).track.uri),
    };
    assert!(matches!(&app.commands()[..], [Command::Play(request)] if *request == expected));

    app.window.global::<Songs>().invoke_pick_order(Order::Title);
    let titles = app.titles();
    assert!(titles.is_sorted_by_key(|title| title.to_lowercase()));
    app.window.global::<Songs>().invoke_activate(0);
    let first = (0..5)
        .map(|n| track_row(n).track)
        .find(|track| track.name == titles[0].as_str())
        .expect("the first song");
    assert_eq!(first_uri(&app.commands()), first.uri);
}

#[test]
fn searching_a_playlist_loads_the_rest_of_it() {
    let app = harness();
    app.load_songs();

    app.window.global::<Songs>().invoke_search("harbour".into());

    let page = app.window.global::<Songs>();
    assert_eq!(page.get_rows().row_count(), 5);
    app.songs_arrive(liked_page(50..100, Some(100)));
    assert!(page.get_rows().row_count() > 5);
    assert!(matches!(
        app.sent()[..],
        [Request::Songs { offset: 100, .. }]
    ));
}

#[test]
fn the_search_field_filters_the_library() {
    let app = harness();
    app.load_library();
    let library = app.window.global::<Library>();
    assert_eq!(library.get_rows().row_count(), 7);

    library.invoke_search("kitchen".into());
    assert_eq!(library.get_rows().row_count(), 1);
    library.invoke_search("".into());
    library.invoke_pick_kind(Kind::Mine);

    // Liked songs and the user's four playlists.
    assert_eq!(library.get_rows().row_count(), 5);
}

#[test]
fn coming_up_shows_when_each_song_starts() {
    let app = harness();
    app.load_library();
    app.ui.player(PlayerState {
        position_at: crate::format::now_ms(),
        ..playing(PlaybackStatus::Playing)
    });
    let entry = |n| QueueEntry {
        source: QueueSource::Context,
        track: track_row(n).track,
    };
    app.ui.queue(Queue {
        previous: Vec::new(),
        upcoming: vec![entry(3), entry(4)],
    });

    let rows = app.window.global::<crate::Queue>().get_rows();
    let times = || rows.iter().map(|row| row.time).collect::<Vec<_>>();
    assert!(times().iter().all(|time| time.contains(':')));

    app.ui.player(playing(PlaybackStatus::Paused));
    assert_eq!(times(), ["", ""]);
}

#[test]
fn a_new_playlist_takes_the_song_it_was_made_for() {
    let app = harness();
    app.load_library();
    let uri = track_row(1).track.uri;
    app.window
        .global::<Saving>()
        .invoke_open((&uri).into(), "Song".into());
    app.window.global::<Saving>().invoke_new_playlist();
    let dialogs = app.window.global::<Dialogs>();
    assert_eq!(dialogs.get_kind(), DialogKind::NewPlaylist);

    dialogs.invoke_submit("Fresh".into(), "".into());
    assert!(matches!(
        &app.sent()[..],
        [Request::CreatePlaylist { name, .. }] if name == "Fresh"
    ));
    app.ui.event(Event::PlaylistCreated(Ok(Card {
        name: "Fresh".into(),
        ..playlist(30)
    })));

    assert_eq!(dialogs.get_finished(), 1);
    assert!(matches!(
        &app.sent()[..],
        [Request::Place { playlist, inside: true, .. }] if playlist == "p30"
    ));
    let first = app.window.global::<Playlists>().get_rows().row_data(0);
    assert_eq!(first.expect("row").name, "Fresh");
}

#[test]
fn a_dialog_stays_open_to_say_what_went_wrong() {
    let app = harness();
    app.load_library();
    let dialogs = app.window.global::<Dialogs>();
    dialogs.invoke_open(DialogKind::NewPlaylist);
    dialogs.invoke_submit("Fresh".into(), "".into());

    let error = AppError::new(ErrorKind::Network, "Couldn't reach Spotify.");
    app.ui.event(Event::PlaylistCreated(Err(error)));

    assert_eq!(dialogs.get_finished(), 0);
    assert_eq!(dialogs.get_error(), "Couldn't reach Spotify.");
    assert!(!dialogs.get_busy());
}

#[test]
fn only_the_covers_on_screen_are_asked_for() {
    let app = harness();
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

    press("Coming up panel");
    assert_eq!(side(), Side::ComingUp);
    press("Coming up panel");
    assert_eq!(side(), Side::Closed);
    press("Now playing panel");
    assert_eq!(side(), Side::NowPlaying);
    press("Close Now playing");
    assert_eq!(side(), Side::Closed);
}

#[test]
fn a_failed_page_is_shown_and_can_be_retried() {
    let app = harness();
    app.sign_in();
    app.window.global::<Library>().invoke_activate(0);
    let epoch = app.epoch();

    app.ui.event(Event::Songs {
        epoch,
        page: Err(AppError::new(ErrorKind::Network, "Couldn't reach Spotify.")),
    });

    assert_eq!(
        app.window.global::<Notice>().get_error(),
        "Couldn't reach Spotify."
    );
    assert_eq!(app.window.global::<Notice>().get_unread(), 1);
    app.element("Try loading songs again")
        .invoke_accessible_default_action();
    assert!(matches!(app.sent()[..], [Request::Songs { offset: 0, .. }]));
}

#[test]
fn signing_out_empties_the_lists_and_drops_late_pages() {
    let app = harness();
    app.load_playlist(3);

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
    app.ui.event(Event::Library {
        shelf: Shelf::Playlists,
        epoch: 0,
        page: Ok(Page {
            items: vec![playlist(9)],
            total: 1,
            next_offset: None,
        }),
    });

    assert_eq!(app.window.global::<Songs>().get_rows().row_count(), 0);
    assert_eq!(app.window.global::<Playlists>().get_rows().row_count(), 0);
    assert!(!app.window.global::<Home>().get_can_carry_on());
    assert_eq!(app.window.global::<Nav>().get_page(), crate::Page::Home);
}
