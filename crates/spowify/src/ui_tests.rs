//! Tests the real window without showing it.

mod artist;
mod devices;
mod home;
mod measure;
mod media;
mod playlists;
mod search;
mod settings;
mod setup;
mod sidebar;
mod tips;

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use i_slint_backend_testing::ElementHandle;
use slint::platform::{Key, PointerEventButton, WindowEvent};
use slint::{ComponentHandle, LogicalPosition, LogicalSize, Model, SharedString};
use spowify_core::error::{AppError, ErrorKind};
use spowify_core::model::{NamedRef, PlaybackStatus, PlayerState, SoloistStatus};
use spowify_core::model::{Queue, QueueEntry, QueueSource};
use spowify_core::spotify::{Card, Page, PlayRequest, PlaylistDetail, SearchResults, TrackRow};
use spowify_core::{PlayerSetup, Preferences, SetupStatus};
use tokio::runtime::Runtime;
use tokio::sync::mpsc::{self, UnboundedReceiver};

use crate::backend::{Command, FoundLyrics};
use crate::controller::{Event, Placed, Request, Shelf};
use crate::covers::{CoverKey, Loader, Shape};
use crate::frame::WindowInput;
use crate::mock::{
    self, album, album_detail, album_plays, artist, artist_detail, playlist, track_row,
};
use crate::ui::Ui;
use crate::{
    AppWindow, Artist, Burrow, ColumnWidths, DialogKind, Dialogs, Frame, Home, Kind, Library,
    Lyrics, LyricsState, Nav, Notice, Order, Playback, Playlists, Saved, Saving, Search, Side,
    Songs, Theme, Toast,
};

struct Harness {
    window: AppWindow,
    ui: Rc<Ui>,
    requests: RefCell<UnboundedReceiver<Request>>,
    loader: Loader,
    /// Never runs, so requested covers stay in the queue.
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
    // A user who has set up the player, so that signing in saves nothing.
    ui.apply_preferences(Preferences {
        player_setup: PlayerSetup::Done,
        ..Preferences::default()
    });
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
        self.open(&playlist(0).uri);
        let epoch = self.epoch();
        self.ui.event(Event::Playlist {
            epoch,
            detail: Ok(Box::new(detail(playlist(0), count))),
        });
        self.wait(300);
        self.sent();
    }

    fn playlist_arrives(&self, epoch: u32, detail: PlaylistDetail) {
        self.ui.event(Event::Playlist {
            epoch,
            detail: Ok(Box::new(detail)),
        });
    }

    /// Returns where parts of the open page are, to check that nothing moves.
    fn places(&self) -> Vec<(f32, f32)> {
        let title = self.window.global::<Songs>().get_title();
        [
            format!("Play {title}"),
            "Open in Spotify".into(),
            "Order: Playlist order".into(),
        ]
        .iter()
        .map(|label| {
            let at = self.element(label).absolute_position();
            (at.x, at.y)
        })
        .collect()
    }

    /// Lets time pass in small steps, so that timers can start each other.
    fn wait(&self, milliseconds: u64) {
        for _ in 0..milliseconds / 10 {
            i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(10));
        }
    }

    /// Opens a playlist, album or artist.
    fn open(&self, uri: &str) {
        self.window.global::<Nav>().invoke_open_item(uri.into());
    }

    /// Returns the error on show, if one is.
    fn error(&self) -> String {
        let toast = self.window.global::<Toast>();
        if !toast.get_is_error() {
            return String::new();
        }
        toast.get_text().into()
    }

    fn page(&self) -> crate::Page {
        self.window.global::<Nav>().get_page()
    }

    /// Types into the focused control.
    fn type_text(&self, text: &str) {
        for letter in text.chars() {
            self.press(SharedString::from(letter.to_string()));
        }
    }

    /// Lets the search start after a pause in typing, and returns what it searches for.
    fn searched(&self) -> Vec<String> {
        i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(400));
        self.sent()
            .into_iter()
            .filter_map(|request| match request {
                Request::Search { text, .. } => Some(text),
                _ => None,
            })
            .collect()
    }

    fn suggested(&self) -> Vec<String> {
        let rows = self.window.global::<Search>().get_suggestions();
        rows.iter().map(|row| row.name.into()).collect()
    }

    fn shows_suggestions(&self) -> bool {
        self.window.global::<Search>().get_showing_suggestions()
    }

    /// Returns true if nothing happens soon, apart from slow background loading.
    fn is_idle(&self) -> bool {
        let next = slint::platform::duration_until_next_timer_update();
        next.is_none_or(|wait| wait > Duration::from_secs(2))
    }

    fn found(&self, text: &str, results: SearchResults) {
        self.ui.event(Event::Found {
            text: text.into(),
            epoch: 0,
            results: Ok(Box::new(results)),
        });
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
                Request::Songs { epoch, .. }
                | Request::Playlist { epoch, .. }
                | Request::Album { epoch, .. } => Some(*epoch),
                _ => None,
            })
            .expect("songs were asked for")
    }

    fn titles(&self) -> Vec<SharedString> {
        let rows = self.window.global::<Songs>().get_rows();
        rows.iter().map(|row| row.title).collect()
    }

    /// Returns the new requests, without those that run in the background.
    fn sent(&self) -> Vec<Request> {
        let mut requests = self.all_sent();
        requests.retain(|request| !matches!(request, Request::Playback | Request::Home(_)));
        requests
    }

    fn all_sent(&self) -> Vec<Request> {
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
        self.element_starting(&format!("{} by ", track_row(index).track.name))
    }

    fn element_starting(&self, start: &str) -> ElementHandle {
        let start = start.to_owned();
        i_slint_backend_testing::ElementQuery::from_root(&self.window)
            .match_predicate(move |element| {
                element
                    .accessible_label()
                    .is_some_and(|label| label.starts_with(&start))
            })
            .find_first()
            .expect("an element with that label")
    }

    fn press(&self, key: impl Into<SharedString>) {
        let text = key.into();
        let window = self.window.window();
        window.dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
        window.dispatch_event(WindowEvent::KeyReleased { text });
    }

    /// Presses on a song and moves to the Burrow, without letting go.
    fn drag_to_burrow(&self, song: &ElementHandle) {
        self.drag(centre(song), centre(&self.element_starting("Burrow, ")));
    }

    /// Presses at one place and moves to another, without letting go.
    fn drag(&self, from: LogicalPosition, to: LogicalPosition) {
        let window = self.window.window();
        let button = PointerEventButton::Left;
        window.dispatch_event(WindowEvent::PointerMoved { position: from });
        self.settle();
        window.dispatch_event(WindowEvent::PointerPressed {
            position: from,
            button,
        });
        for part in [0.03, 0.3, 0.6, 1.0] {
            window.dispatch_event(WindowEvent::PointerMoved {
                position: LogicalPosition::new(
                    from.x + (to.x - from.x) * part,
                    from.y + (to.y - from.y) * part,
                ),
            });
        }
        self.settle();
    }

    fn drop_at(&self, position: LogicalPosition) {
        let button = PointerEventButton::Left;
        let window = self.window.window();
        window.dispatch_event(WindowEvent::PointerReleased { position, button });
        self.settle();
    }

    fn drop_in_burrow(&self) {
        self.drop_at(centre(&self.element_starting("Burrow, ")));
    }

    /// Runs the handlers that Slint calls later.
    fn settle(&self) {
        i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(10));
    }

    fn click(&self, element: &ElementHandle) {
        self.click_at(centre(element));
    }

    /// Clicks as the window would, which reports the press before Slint sees it.
    fn click_at(&self, position: LogicalPosition) {
        let window = self.window.window();
        window.dispatch_event(WindowEvent::PointerMoved { position });
        self.settle();
        self.ui.window_input(WindowInput::Pressed(position));
        let button = PointerEventButton::Left;
        window.dispatch_event(WindowEvent::PointerPressed { position, button });
        window.dispatch_event(WindowEvent::PointerReleased { position, button });
    }
}

fn centre(element: &ElementHandle) -> LogicalPosition {
    let (at, size) = (element.absolute_position(), element.size());
    LogicalPosition::new(at.x + size.width / 2.0, at.y + size.height / 2.0)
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
    // Now playing also checks the artists.
    app.window.global::<Nav>().set_side(Side::Closed);
    app.load_songs();

    app.ui.player(playing(PlaybackStatus::Playing));

    let rows = app.window.global::<Songs>().get_rows();
    assert!(rows.row_data(2).expect("row").current);
    assert!(!rows.row_data(1).expect("row").current);
    // Songs in Liked songs are known to be saved.
    assert!(app.sent().is_empty());
    let other = PlayerState {
        track: Some(track_row(200).track),
        ..playing(PlaybackStatus::Playing)
    };
    app.ui.player(other.clone());
    app.ui.player(other);
    app.wait(200);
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
    // The button only shows on a hovered or selected row.
    app.window.global::<Songs>().set_selected(1);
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
fn the_save_popup_only_sends_changes_when_done() {
    let app = harness();
    app.load_playlist(3);
    let uri = track_row(1).track.uri;
    let menu = app.window.global::<Saving>();
    menu.invoke_open((&uri).into(), "Song".into());

    // The popup leaves out playlists the user can't edit.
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
    assert!(menu.get_has_changes());
    menu.invoke_pick(2);
    assert!(!menu.get_has_changes());
    menu.invoke_pick(2);
    menu.invoke_open((&uri).into(), "Song".into());
    menu.invoke_done();
    assert!(
        app.sent().is_empty(),
        "opening it again forgets the changes"
    );

    menu.invoke_pick(2);
    menu.invoke_done();
    assert!(matches!(
        &app.sent()[..],
        [Request::Place { playlist, inside: true, anyway: false, .. }] if playlist == "p1"
    ));
    app.ui.event(Event::Placed {
        playlist: "p1".into(),
        uri: uri.clone(),
        outcome: Ok(Placed::AlreadyThere),
    });
    assert!(rows.row_data(2).expect("row").inside);
    let toast = app.window.global::<Toast>();
    assert!(toast.get_text().contains("already"));
    app.element("Add anyway").invoke_accessible_default_action();
    assert!(matches!(
        &app.sent()[..],
        [Request::Place { playlist, anyway: true, .. }] if playlist == "p1"
    ));
    assert_eq!(toast.get_text(), "");

    menu.invoke_pick(1);
    menu.invoke_done();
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

    app.open(&playlist(0).uri);
    app.element("Settings").invoke_accessible_default_action();
    assert_eq!(nav.get_page(), crate::Page::Settings);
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
fn the_library_can_be_searched_by_itself() {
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
    press("Open Now playing");
    assert_eq!(side(), Side::NowPlaying);
    press("Hide Now playing");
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

    assert_eq!(app.error(), "Couldn't reach Spotify.");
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

fn songs_found(songs: &[u32]) -> SearchResults {
    SearchResults {
        tracks: songs.iter().map(|n| track_row(*n).track).collect(),
        ..SearchResults::default()
    }
}

#[test]
fn typing_suggests_what_is_known_and_then_what_spotify_finds() {
    let app = harness();
    app.load_library();
    app.click(&app.element("Search Spotify"));

    app.type_text("k");
    assert_eq!(app.suggested(), [playlist(0).name]);
    assert!(app.searched().is_empty(), "one letter isn't sent");

    app.type_text("it");
    assert_eq!(app.suggested(), [playlist(0).name]);
    let searched = app.searched();
    assert_eq!(searched, ["kit"]);
    assert_eq!(app.page(), crate::Page::Home, "the page stays");

    let song = track_row(11).track.name;
    app.found("kit", songs_found(&[11, 1]));
    assert_eq!(app.suggested()[..2], [playlist(0).name, song]);

    // Going back to a shorter text and forward again asks nothing twice.
    app.press(Key::Backspace);
    assert_eq!(app.suggested().len(), 3, "the longer text's results");
    assert_eq!(app.searched(), ["ki"]);
    app.type_text("t");
    assert!(app.searched().is_empty());

    app.press(Key::Escape);
    app.settle();
    assert!(!app.shows_suggestions());
    assert_eq!(app.window.global::<Search>().get_text(), "kit");
}

#[test]
fn the_keyboard_opens_a_suggestion() {
    let app = harness();
    app.load_library();
    app.click(&app.element("Search Spotify"));
    app.type_text("kit");
    app.searched();
    app.found("kit", songs_found(&[11]));

    app.press(Key::DownArrow);
    app.press(Key::DownArrow);
    app.press(Key::Return);
    let song = track_row(11).track;
    let expected = PlayRequest::Context {
        uri: song.album.and_then(|album| album.uri).expect("an album"),
        offset_uri: Some(song.uri),
    };
    assert!(matches!(&app.commands()[..], [Command::Play(request)] if *request == expected));
    app.settle();
    assert!(!app.shows_suggestions());

    // The text is now a recent search, which shows while the field is empty.
    app.window.global::<Search>().invoke_edited("".into());
    assert_eq!(app.suggested(), ["kit"]);
    app.window.global::<Search>().invoke_pick(0);
    assert_eq!(app.page(), crate::Page::Search);
    app.settle();
    assert!(!app.shows_suggestions());
}

#[test]
fn a_message_leaves_after_three_seconds_and_repeats_are_listed_once() {
    let app = harness();
    let notices = app.window.global::<Notice>().get_messages();
    let listed = notices.row_count();
    app.ui.show_error("No network.");
    app.ui.show_error("No network.");
    let notices = app.window.global::<Notice>().get_messages();
    assert_eq!(notices.row_count(), listed + 1);

    let toast = app.window.global::<Toast>();
    app.wait(2_900);
    assert_eq!(toast.get_text(), "No network.");
    app.wait(200);
    assert_eq!(toast.get_text(), "");
}

#[test]
fn a_rate_limit_is_mentioned_once() {
    let app = harness();
    app.load_library();
    let limited = || {
        let mut error = AppError::new(ErrorKind::RateLimited, "Spotify asks us to wait.");
        error.retry_after_secs = Some(30);
        Event::Failed(error)
    };
    app.ui.event(limited());
    assert_eq!(app.error(), "Spotify asks us to wait.");
    app.wait(4_000);

    app.ui.event(limited());
    assert_eq!(app.error(), "");
    app.wait(30_000);
    app.ui.event(limited());
    assert_eq!(app.error(), "Spotify asks us to wait.");
}

#[test]
fn saved_checks_are_sent_together_and_again_after_a_limit() {
    let app = harness();
    app.load_library();
    app.wait(200);
    app.sent();
    app.ui.check_saved(["spotify:track:a"].into_iter());
    app.ui
        .check_saved(["spotify:track:b", "spotify:track:a"].into_iter());
    app.wait(200);
    let sent = app.sent();
    let [Request::CheckSaved(uris)] = &sent[..] else {
        panic!("one check, not {}", sent.len());
    };
    assert_eq!(uris.len(), 2);

    let mut limited = AppError::new(ErrorKind::RateLimited, "Wait.");
    limited.retry_after_secs = Some(20);
    app.ui.event(Event::CheckedSaved {
        uris: uris.clone(),
        saved: Err(limited),
    });
    app.wait(19_000);
    assert!(app.sent().is_empty());
    assert_eq!(app.error(), "", "nobody asked for the check");
    app.wait(1_200);
    assert!(matches!(&app.sent()[..], [Request::CheckSaved(again)] if again.len() == 2));
}

#[test]
fn the_player_saying_it_is_idle_again_and_again_asks_for_nothing() {
    let app = harness();
    app.load_library();
    app.ui.player(PlayerState::default());
    app.wait(2_000);
    app.all_sent();

    for _ in 0..30 {
        app.ui.player(PlayerState::default());
        app.wait(2_000);
    }

    let asked = app.all_sent();
    let playback = asked.iter().filter(|r| matches!(r, Request::Playback));
    assert!(playback.count() <= 2);
}

#[test]
fn clicking_outside_closes_the_suggestions() {
    let app = harness();
    app.load_library();
    app.click(&app.element("Search Spotify"));
    app.type_text("kit");
    app.settle();
    assert!(app.shows_suggestions());
    let list = app.element("Suggestions");
    app.wait(300);
    assert_eq!(list.absolute_position().y, 56.0, "right below the field");

    app.click_at(LogicalPosition::new(300.0, 700.0));
    app.settle();
    assert!(!app.shows_suggestions());
    assert!(!app.window.global::<Search>().get_typing());

    app.click(&app.element("Search Spotify"));
    app.type_text("c");
    app.settle();
    app.settle();
    let suggestion = app.element("Kitchen Sunday, Playlist \u{b7} Robin");
    let position = centre(&suggestion);
    app.window
        .window()
        .dispatch_event(WindowEvent::PointerMoved { position });
    app.settle();
    assert!(app.window.get_over_suggestions());
    app.click(&suggestion);
    assert_eq!(app.page(), crate::Page::Songs);
}

#[test]
fn a_press_elsewhere_or_escape_leaves_the_search_field() {
    let app = harness();
    app.load_library();
    let search = app.window.global::<Search>();
    let type_in_search = |text: &str| {
        app.click(&app.element("Search Spotify"));
        app.type_text(text);
        app.settle();
        assert!(search.get_typing());
    };

    type_in_search("kit");
    app.click(&app.element("Settings"));
    app.settle();
    assert!(!search.get_typing());
    assert!(!app.shows_suggestions());
    assert_eq!(search.get_text(), "kit");
    assert_eq!(app.page(), crate::Page::Settings, "the button still clicks");

    // With suggestions on show, Esc keeps the text.
    type_in_search("c");
    assert!(app.shows_suggestions());
    app.press(Key::Escape);
    app.settle();
    assert!(!search.get_typing());
    assert!(!app.shows_suggestions());
    assert_eq!(search.get_text(), "kitc");

    app.press(Key::Backspace);
    assert_eq!(search.get_text(), "kitc", "the field has no keyboard");

    app.click(&app.element("Search Spotify"));
    search.set_suggesting(false);
    app.press(Key::Escape);
    app.settle();
    assert!(!search.get_typing());
    assert_eq!(search.get_text(), "");
}

#[test]
fn an_empty_search_field_shows_home() {
    let app = harness();
    app.load_library();
    app.click(&app.element("Search Spotify"));
    app.type_text("lo");
    app.press(Key::Return);
    assert_eq!(app.page(), crate::Page::Search);

    app.press(Key::Backspace);
    assert_eq!(app.page(), crate::Page::Search);
    app.press(Key::Backspace);
    assert_eq!(app.page(), crate::Page::Home);
    app.settle();
    app.type_text("w");
    assert_eq!(app.window.global::<Search>().get_text(), "w");
}

#[test]
fn a_rate_limited_search_pauses_only_the_suggestions() {
    let app = harness();
    app.load_library();
    app.click(&app.element("Search Spotify"));
    app.type_text("kit");
    app.searched();
    let mut error = AppError::new(ErrorKind::RateLimited, "Spotify is busy.");
    error.retry_after_secs = Some(30);
    app.ui.event(Event::Found {
        text: "kit".into(),
        epoch: 0,
        results: Err(error),
    });

    assert_eq!(app.suggested(), [playlist(0).name]);
    assert_eq!(app.error(), "");
    app.type_text("c");
    assert!(app.searched().is_empty());
}

#[test]
fn enter_opens_the_best_match_once_it_is_on_show() {
    let app = harness();
    app.load_library();
    app.click(&app.element("Search Spotify"));
    app.type_text("oru & pine");
    app.press(Key::Return);
    assert_eq!(app.searched(), ["oru & pine"]);

    app.found(
        "oru & pine",
        SearchResults {
            tracks: vec![track_row(1).track],
            artists: vec![artist(4)],
            ..SearchResults::default()
        },
    );
    assert_eq!(app.page(), crate::Page::Search);
    app.press(Key::Return);
    assert_eq!(app.page(), crate::Page::Artist);

    app.element("Back").invoke_accessible_default_action();
    let song = track_row(1).track;
    app.element(&format!("Play {}", song.name))
        .invoke_accessible_default_action();
    let expected = PlayRequest::Context {
        uri: song.album.and_then(|album| album.uri).expect("an album"),
        offset_uri: Some(song.uri),
    };
    assert!(matches!(&app.commands()[..], [Command::Play(request)] if *request == expected));
}

#[test]
fn a_failed_search_can_be_tried_again() {
    let app = harness();
    app.load_library();
    app.window.global::<Search>().invoke_accepted("moss".into());
    assert_eq!(app.searched(), ["moss"]);

    app.ui.event(Event::Found {
        text: "moss".into(),
        epoch: 0,
        results: Err(AppError::new(
            ErrorKind::RateLimited,
            "Spotify is busy. Try again in 30 seconds.",
        )),
    });
    app.element("Try searching again")
        .invoke_accessible_default_action();

    assert_eq!(app.searched(), ["moss"]);
}

/// Opens an album and returns the epoch of the request for its songs.
fn open_album(app: &Harness, n: u32) -> u32 {
    app.open(&album(n).uri);
    app.epoch()
}

fn album_arrives(app: &Harness, epoch: u32, n: u32) {
    app.ui.event(Event::Album {
        epoch,
        detail: Ok(Box::new(album_detail(n))),
    });
}

fn plays_arrive(app: &Harness, n: u32) {
    app.ui.event(Event::AlbumPlays {
        id: album(n).id,
        found: Some(Arc::new(album_plays(n))),
    });
}

/// Returns the play counts shown, or `None` without the column.
fn shown_plays(app: &Harness) -> Option<Vec<SharedString>> {
    let page = app.window.global::<Songs>();
    let plays = page.get_rows().iter().map(|row| row.plays).collect();
    page.get_has_plays().then_some(plays)
}

#[test]
fn an_album_asks_for_its_play_counts() {
    let app = harness();
    app.load_library();
    app.sent();
    app.open(&album(2).uri);

    let asked = |r: &Request| matches!(r, Request::AlbumPlays(id) if *id == album(2).id);
    assert!(app.sent().iter().any(asked));
}

fn assert_plays_show(app: &Harness) {
    app.wait(300);
    let plays = shown_plays(app).expect("the column shows");
    assert_eq!(plays.len(), 8);
    assert_eq!(plays[..3], ["98,765,432", "49,382,716", ""]);
    let label = app.song(16).accessible_label().unwrap_or_default();
    assert!(label.contains("98,765,432 plays"), "{label}");
}

#[test]
fn play_counts_can_come_before_the_songs() {
    let app = harness();
    app.load_library();
    let epoch = open_album(&app, 2);
    plays_arrive(&app, 2);
    album_arrives(&app, epoch, 2);
    assert_plays_show(&app);
}

#[test]
fn play_counts_can_come_after_the_songs() {
    let app = harness();
    app.load_library();
    let epoch = open_album(&app, 2);
    album_arrives(&app, epoch, 2);
    app.wait(300);
    assert_eq!(shown_plays(&app), None);
    plays_arrive(&app, 2);
    assert_plays_show(&app);
}

#[test]
fn an_album_without_play_counts_has_no_column() {
    let app = harness();
    app.load_library();
    let epoch = open_album(&app, 2);
    album_arrives(&app, epoch, 2);
    app.ui.event(Event::AlbumPlays {
        id: album(2).id,
        found: None,
    });

    assert_eq!(app.titles().len(), 8);
    assert_eq!(shown_plays(&app), None);
}

#[test]
fn play_counts_for_another_page_are_ignored() {
    let app = harness();
    app.load_library();
    let epoch = open_album(&app, 2);
    album_arrives(&app, epoch, 2);
    plays_arrive(&app, 3);
    assert_eq!(shown_plays(&app), None);

    plays_arrive(&app, 2);
    app.open(&playlist(0).uri);
    app.playlist_arrives(app.epoch(), detail(playlist(0), 5));
    assert_eq!(app.titles().len(), 5);
    assert_eq!(shown_plays(&app), None);
}

#[test]
fn signing_out_forgets_play_counts() {
    let app = harness();
    app.load_library();
    let epoch = open_album(&app, 2);
    album_arrives(&app, epoch, 2);
    plays_arrive(&app, 2);
    app.ui.setup(&SetupStatus {
        has_client_id: true,
        signed_in: false,
        soloist: SoloistStatus::NotInstalled,
    });
    app.sign_in();
    let epoch = open_album(&app, 2);
    album_arrives(&app, epoch, 2);

    assert_eq!(app.titles().len(), 8);
    assert_eq!(shown_plays(&app), None);
}

#[test]
fn an_album_can_be_played_and_saved() {
    let app = harness();
    app.load_library();
    app.open(&album(2).uri);
    app.wait(200);
    let sent = app.sent();
    let uri = album(2).uri;
    let checked = |r: &Request| matches!(r, Request::CheckSaved(uris) if *uris == [uri.clone()]);
    assert!(sent.iter().any(checked));
    let Request::Album { id, epoch } = &sent[0] else {
        panic!("the album was asked for");
    };
    assert_eq!(*id, album(2).id);
    app.ui.event(Event::Album {
        epoch: *epoch,
        detail: Ok(Box::new(album_detail(2))),
    });

    let page = app.window.global::<Songs>();
    assert_eq!(page.get_title(), album(2).name.as_str());
    assert_eq!(page.get_kind(), "Single");
    assert!(page.get_summary().contains("2023 \u{b7} 8 songs"));
    app.sent();
    app.song(17).invoke_accessible_default_action();
    let expected = PlayRequest::Context {
        uri: uri.clone(),
        offset_uri: Some(track_row(17).track.uri),
    };
    assert!(matches!(&app.commands()[..], [Command::Play(request)] if *request == expected));

    app.ui.event(Event::CheckedSaved {
        uris: vec![uri.clone()],
        saved: Ok(vec![false]),
    });
    app.element("Save to your library")
        .invoke_accessible_default_action();
    assert!(matches!(
        &app.commands()[..],
        [Command::SetSaved { saved: true, .. }]
    ));
    app.ui.event(Event::Saved { uri, saved: true });
    app.element("Remove from your library");
    let library = app.window.global::<Library>().get_rows();
    assert!(library.iter().any(|row| row.name == album(2).name.as_str()));
}

#[test]
fn following_an_artist_adds_them_to_the_library() {
    let app = harness();
    app.load_library();
    let liked_before = app.window.global::<Library>().get_rows().row_data(0);
    app.open(&artist(1).uri);
    let epoch = app
        .sent()
        .iter()
        .find_map(|request| match request {
            Request::Artist { epoch, .. } => Some(*epoch),
            _ => None,
        })
        .expect("the artist was asked for");
    app.ui.event(Event::Artist {
        epoch,
        detail: Ok(Box::new(artist_detail(1))),
    });
    let page = app.window.global::<Artist>();
    assert_eq!(page.get_name(), artist(1).name.as_str());

    let uri = artist(1).uri;
    app.ui.event(Event::CheckedSaved {
        uris: vec![uri.clone()],
        saved: Ok(vec![false]),
    });
    let library = app.window.global::<Library>().get_rows();
    let listed = || library.iter().any(|row| row.uri == uri.as_str());
    app.element(&format!("Follow {}", artist(1).name))
        .invoke_accessible_default_action();
    app.ui.event(Event::Saved {
        uri: uri.clone(),
        saved: true,
    });
    assert!(listed());
    // Following someone doesn't change the number of Liked songs.
    assert_eq!(
        library.row_data(0).map(|row| row.detail),
        liked_before.map(|row| row.detail)
    );
    app.ui.event(Event::Saved {
        uri: uri.clone(),
        saved: false,
    });
    assert!(!listed());
}

#[test]
fn names_in_song_rows_open_their_pages() {
    let app = harness();
    app.load_playlist(3);
    let track = track_row(1).track;
    assert_eq!(track.artists.len(), 2);
    app.click(&app.element(&format!("Open {}", track.artists[1].name)));
    assert_eq!(app.page(), crate::Page::Artist);
    app.element("Back").invoke_accessible_default_action();
    app.click(&app.element(&format!("Open {}", album(0).name)));
    assert_eq!(
        app.window.global::<Songs>().get_uri(),
        album(0).uri.as_str()
    );
    // Clicking a name doesn't play the song.
    assert!(app.commands().is_empty());
}

#[test]
fn songs_can_be_dragged_into_the_burrow_once() {
    let app = harness();
    app.load_playlist(3);
    let burrow = app.window.global::<Burrow>();
    app.element("Burrow, Drag songs");

    app.drag_to_burrow(&app.song(1));
    assert!(burrow.get_dragging());
    app.element("Burrow, Let go to add");
    app.drop_in_burrow();
    assert!(!burrow.get_dragging());
    assert_eq!(burrow.get_songs().row_count(), 1);
    app.element("Burrow, 1 song");

    app.drag_to_burrow(&app.song(1));
    app.element("Burrow, Already in here");
    app.drop_in_burrow();
    assert_eq!(burrow.get_songs().row_count(), 1);
    // Dragging doesn't play or select anything.
    assert!(app.commands().is_empty());
}

#[test]
fn the_burrow_works_with_the_keyboard() {
    let app = harness();
    app.load_playlist(3);
    let burrow = app.window.global::<Burrow>();
    let title = track_row(0).track.name;

    app.click(&app.song(0));
    app.press(Key::Menu);
    app.element("Put in the Burrow")
        .invoke_accessible_default_action();
    assert_eq!(burrow.get_songs().row_count(), 1);

    app.click(&app.element("Burrow, 1 song"));
    assert!(burrow.get_open());
    app.press(Key::Return);
    assert!(!burrow.get_open());
    app.press(Key::Return);
    app.wait(300);
    app.element(&format!("Take {title} out"))
        .invoke_accessible_default_action();
    assert_eq!(burrow.get_songs().row_count(), 0);
}

#[test]
fn a_playlist_made_from_the_burrow_empties_it_once_spotify_confirms() {
    let app = harness();
    app.load_playlist(5);
    let burrow = app.window.global::<Burrow>();
    let uris: Vec<_> = [3, 1].map(|n| track_row(n).track.uri).into();
    for uri in &uris {
        burrow.invoke_toggle(uri.into());
    }
    burrow.set_open(true);
    app.wait(300);
    app.element("Play all").invoke_accessible_default_action();
    let expected = PlayRequest::Tracks {
        uris: uris.clone(),
        start_index: 0,
    };
    assert!(matches!(&app.commands()[..], [Command::Play(request)] if *request == expected));

    app.element("Make a playlist")
        .invoke_accessible_default_action();
    app.window
        .global::<Dialogs>()
        .invoke_submit("Later".into(), "".into());
    app.sent();
    app.ui.event(Event::PlaylistCreated(Ok(playlist(30))));
    assert!(matches!(
        &app.sent()[..],
        [Request::Fill { playlist, uris: sent }] if playlist == "p30" && *sent == uris
    ));
    let filled = |result| Event::Filled {
        playlist: "p30".into(),
        uris: uris.clone(),
        result,
    };
    app.ui.event(filled(Err(AppError::new(
        ErrorKind::Network,
        "Couldn't reach Spotify.",
    ))));
    assert_eq!(burrow.get_songs().row_count(), 2);

    app.ui.event(filled(Ok(())));
    assert_eq!(burrow.get_songs().row_count(), 0);
    assert!(!burrow.get_open());
    assert_eq!(
        app.window.global::<Songs>().get_uri(),
        "spotify:playlist:p30"
    );
}

/// Returns a playlist as Spotify sends it, with the version `snapshot`.
fn versioned(n: u32, songs: std::ops::Range<u32>, snapshot: &str) -> PlaylistDetail {
    let card = playlist(n);
    let about = card.playlist.clone().unwrap_or_default();
    PlaylistDetail {
        description: about.description,
        owner_name: about.owner,
        editable: card.editable,
        public: about.public,
        snapshot_id: snapshot.into(),
        tracks: Some(Page {
            total: songs.end - songs.start,
            items: songs.map(track_row).collect(),
            next_offset: None,
        }),
        card,
    }
}

#[test]
fn a_playlist_header_is_complete_before_the_reply_arrives() {
    let app = harness();
    app.load_library();
    app.open(&playlist(0).uri);
    let epoch = app.epoch();
    let page = app.window.global::<Songs>();
    let header = || {
        (
            page.get_title(),
            page.get_kind(),
            page.get_description(),
            page.get_owner(),
            page.get_editable(),
        )
    };
    let (before, places) = (header(), app.places());
    assert_eq!(before.1, "Private playlist");
    assert_eq!(before.3, "Robin");
    assert!(before.4 && !before.2.is_empty());
    assert!(page.get_summary().contains("12 songs"));
    app.element("Add songs");

    app.playlist_arrives(epoch, versioned(0, 0..12, "v1"));

    assert_eq!(header(), before);
    assert_eq!(app.places(), places);
    assert!(page.get_summary().contains("12 songs, "));
}

#[test]
fn an_unknown_playlist_loads_without_moving_anything() {
    opens_in_place(0);
}

#[test]
fn an_unknown_playlist_by_someone_else_loads_without_moving_anything() {
    assert!(!playlist(2).editable);
    opens_in_place(2);
}

/// Opens a playlist that isn't in the library, and checks that its header stays in place.
fn opens_in_place(n: u32) {
    let app = harness();
    app.sign_in();
    app.sent();
    app.open(&playlist(n).uri);
    let epoch = app.epoch();
    let page = app.window.global::<Songs>();
    app.wait(100);
    assert!(!page.get_slow(), "placeholders would only flash");
    app.wait(200);
    assert!(page.get_slow());
    let head = app.places();

    app.playlist_arrives(epoch, versioned(n, 0..3, "v1"));

    assert_eq!(app.places(), head);
    assert_eq!(page.get_editable(), playlist(n).editable);
}

#[test]
fn switching_playlists_leaves_nothing_of_the_last_one() {
    let app = harness();
    app.load_library();
    app.open(&playlist(0).uri);
    let first = app.epoch();
    app.playlist_arrives(first, versioned(0, 0..12, "v1"));
    let page = app.window.global::<Songs>();
    page.set_scroll(-200.0);
    page.invoke_search("harbour".into());
    app.sent();

    app.open(&playlist(1).uri);

    assert_eq!(page.get_title(), playlist(1).name.as_str());
    assert_eq!(page.get_owner(), playlist(1).subtitle.as_str());
    assert!(page.get_summary().contains("15 songs"));
    assert_eq!(page.get_rows().row_count(), 0);
    assert_eq!(page.get_scroll(), 0.0);
    assert_eq!(page.get_text(), "");
    assert_eq!(page.get_cover().size().width, 0);
    assert!(page.get_tint() == crate::Tint::default());

    // A late reply for a page that was left changes nothing.
    app.open(&playlist(3).uri);
    let left = app.epoch();
    app.open(&playlist(1).uri);
    app.playlist_arrives(left, versioned(3, 0..5, "v1"));
    assert_eq!(page.get_title(), playlist(1).name.as_str());
    assert_eq!(page.get_rows().row_count(), 0);
}

#[test]
fn a_reopened_playlist_shows_its_songs_at_once() {
    let app = harness();
    app.load_library();
    app.open(&playlist(0).uri);
    let epoch = app.epoch();
    app.playlist_arrives(epoch, versioned(0, 0..12, "v1"));
    let page = app.window.global::<Songs>();
    page.set_scroll(-120.0);
    app.open(&playlist(1).uri);
    app.sent();

    app.open(&playlist(0).uri);

    assert_eq!(app.titles().len(), 12);
    assert_eq!(page.get_scroll(), -120.0);
    assert!(!page.get_loading());
    // The same version changes nothing.
    let epoch = app.epoch();
    app.playlist_arrives(epoch, versioned(0, 5..7, "v1"));
    assert_eq!(app.titles().len(), 12);

    // A new version replaces the songs.
    app.open(&playlist(1).uri);
    app.sent();
    app.open(&playlist(0).uri);
    let epoch = app.epoch();
    app.playlist_arrives(epoch, versioned(0, 5..18, "v2"));
    assert_eq!(app.titles().len(), 13);
    assert_eq!(app.titles()[0], track_row(5).track.name.as_str());

    // A failed check keeps them, without an error.
    app.element("Home").invoke_accessible_default_action();
    app.sent();
    app.open(&playlist(0).uri);
    let epoch = app.epoch();
    app.ui.event(Event::Playlist {
        epoch,
        detail: Err(AppError::new(ErrorKind::Network, "Offline.")),
    });
    assert_eq!(app.titles().len(), 13);
    assert_eq!(app.error(), "");
}

#[test]
fn a_changed_long_playlist_is_swapped_once_enough_has_loaded() {
    let app = harness();
    app.load_songs();
    app.window.global::<Songs>().invoke_need_more();
    app.songs_arrive(liked_page(50..100, Some(100)));
    assert_eq!(app.titles().len(), 100);
    app.element("Home").invoke_accessible_default_action();
    app.sent();

    app.window.global::<Library>().invoke_activate(0);
    app.songs_arrive(liked_page(3..53, Some(50)));
    assert_eq!(app.titles().len(), 100);
    assert_eq!(app.titles()[0], track_row(0).track.name.as_str());
    app.songs_arrive(liked_page(53..103, Some(100)));

    assert_eq!(app.titles().len(), 100);
    assert_eq!(app.titles()[0], track_row(3).track.name.as_str());
}

#[test]
fn changes_reach_remembered_pages_until_the_user_signs_out() {
    let app = harness();
    app.load_library();
    app.open(&playlist(0).uri);
    let epoch = app.epoch();
    app.playlist_arrives(epoch, versioned(0, 0..5, "v1"));
    app.open(&playlist(1).uri);
    let placed = |uri, outcome| {
        app.ui.event(Event::Placed {
            playlist: "p0".into(),
            uri,
            outcome: Ok(outcome),
        });
    };
    placed(track_row(2).track.uri, Placed::Removed);
    app.ui.event(Event::PlaylistUpdated {
        playlist: "p0".into(),
        name: "Renamed".into(),
        description: "New".into(),
        result: Ok(()),
    });

    app.open(&playlist(0).uri);
    let page = app.window.global::<Songs>();
    assert_eq!(app.titles().len(), 4);
    assert_eq!(page.get_title(), "Renamed");
    assert_eq!(page.get_description(), "New");

    app.open(&playlist(1).uri);
    app.ui.setup(&SetupStatus {
        has_client_id: true,
        signed_in: false,
        soloist: SoloistStatus::NotInstalled,
    });
    app.sign_in();
    app.open(&playlist(0).uri);
    assert!(app.titles().is_empty());
    assert_eq!(page.get_title(), "");
}

#[test]
fn liking_a_song_updates_the_liked_songs_page_behind_the_scenes() {
    let app = harness();
    app.load_songs();
    app.open(&playlist(0).uri);
    app.sent();

    app.ui.event(Event::Saved {
        uri: track_row(0).track.uri,
        saved: false,
    });

    app.window.global::<Library>().invoke_activate(0);
    assert_eq!(app.titles().len(), 49);
    assert_eq!(app.titles()[0], track_row(1).track.name.as_str());
}

/// Returns a paused song by many artists, the last without a page.
fn crowded() -> PlayerState {
    let mut state = playing(PlaybackStatus::Paused);
    let track = state.track.as_mut().expect("a song");
    track.artists = (0..12)
        .map(|n| NamedRef {
            id: (n < 11).then(|| format!("r{n}")),
            uri: (n < 11).then(|| format!("spotify:artist:r{n}")),
            name: format!("Artist {n}"),
        })
        .collect();
    state
}

fn crowded_and_playing() -> PlayerState {
    PlayerState {
        status: PlaybackStatus::Playing,
        ..crowded()
    }
}

#[test]
fn many_artists_glide_only_when_it_is_wanted() {
    let app = harness();
    app.window.global::<Nav>().set_side(Side::Closed);
    app.ui.player(crowded_and_playing());
    app.wait(1_000);
    let left = |name: &str| app.element(name).absolute_position().x;
    let start = left("Open Artist 0");
    let frame = app.window.global::<Frame>();
    app.wait(5_000);
    assert_eq!(left("Open Artist 0"), start, "the window isn't active");

    frame.set_active(true);
    app.wait(1_900);
    assert_eq!(left("Open Artist 0"), start, "it waits at the start");
    app.wait(1_100);
    let before = left("Open Artist 2");
    app.wait(1_000);
    let moved = before - left("Open Artist 2");
    assert!((moved - 30.0).abs() < 2.0, "{moved} pixels in a second");

    // Under the pointer, the nearest name comes to rest at the edge.
    let names = app.element_starting("Artist 0, Artist 1");
    assert!(names.size().width <= 210.0);
    let window = app.window.window();
    window.dispatch_event(WindowEvent::PointerMoved {
        position: centre(&names),
    });
    app.wait(3_000);
    let at_edge = |app: &Harness| {
        (0..11).any(|n| {
            ElementHandle::find_by_accessible_label(&app.window, &format!("Open Artist {n}"))
                .any(|name| (name.absolute_position().x - start).abs() < 0.01)
        })
    };
    assert!(at_edge(&app));
    window.dispatch_event(WindowEvent::PointerMoved {
        position: LogicalPosition::new(600.0, 300.0),
    });

    // The last name comes into view and rests while another name is at the edge.
    app.wait(30_000);
    let last = (0..400)
        .find_map(|_| {
            app.wait(250);
            ElementHandle::find_by_accessible_label(&app.window, "Artist 11")
                .find(|last| last.absolute_position().x + last.size().width <= start + 210.0)
        })
        .expect("the last name comes into view");
    assert_eq!(last.accessible_enabled(), Some(false));
    app.wait(500);
    assert!(at_edge(&app));

    frame.set_active(false);
    app.wait(1_000);
    assert_eq!(left("Open Artist 0"), start, "it goes back");
    app.ui.player(crowded());
    app.settle();
    let no_timer = || slint::platform::duration_until_next_timer_update().is_none();
    assert!(no_timer());

    frame.set_active(true);
    app.wait(1_000);
    assert!(!no_timer());
    app.ui.player(PlayerState::default());
    app.wait(1_000);
    assert!(no_timer(), "nothing is playing");
}

/// Returns how far the lines in the player bar and in the side panel have moved.
fn glided(app: &Harness, name: &str) -> [f32; 2] {
    let size = app.window.window().size();
    let bar = size.height as f32 - 100.0;
    let mut moved = [f32::NAN; 2];
    let label = format!("Open {name}");
    for link in ElementHandle::find_by_accessible_label(&app.window, &label) {
        let at = link.absolute_position();
        moved[usize::from(at.y < bar)] = at.x;
    }
    moved
}

#[test]
fn both_lines_of_artists_glide_together_even_while_paused() {
    let app = harness();
    app.ui.player(crowded());
    app.wait(1_000);
    let start = glided(&app, "Artist 0");
    assert!(start.iter().all(|x| x.is_finite()), "{start:?}");
    let away = |name: &str, from: [f32; 2]| {
        let now = glided(&app, name);
        [from[0] - now[0], from[1] - now[1]]
    };
    let from = glided(&app, "Artist 2");
    let frame = app.window.global::<Frame>();
    frame.set_active(true);
    app.wait(3_500);
    let [bar, panel] = away("Artist 2", from);
    assert!(bar > 20.0, "{bar}");
    assert!((bar - panel).abs() < 0.5, "{bar} and {panel}");

    // Both start again with the next song.
    let mut next = crowded();
    if let Some(track) = &mut next.track {
        track.uri = "spotify:track:next".into();
    }
    app.ui.player(next);
    app.wait(1_000);
    assert_eq!(glided(&app, "Artist 0"), start);
    app.wait(2_500);
    let [bar, panel] = away("Artist 2", from);
    assert!(bar > 20.0 && (bar - panel).abs() < 0.5, "{bar} and {panel}");

    // The panel's line joins the bar's after the panel has opened again.
    let nav = app.window.global::<Nav>();
    nav.set_side(Side::Closed);
    app.wait(1_000);
    nav.set_side(Side::NowPlaying);
    frame.set_active(false);
    app.wait(1_000);
    assert_eq!(glided(&app, "Artist 0"), start);
    frame.set_active(true);
    app.wait(3_500);
    let [bar, panel] = away("Artist 2", from);
    assert!(bar > 20.0 && (bar - panel).abs() < 0.5, "{bar} and {panel}");
}

#[test]
fn the_pointer_stops_only_the_line_under_it() {
    let app = harness();
    app.ui.player(crowded());
    app.wait(1_000);
    let [bar, _] = glided(&app, "Artist 0");
    let window = app.window.window();
    let in_bar = ElementHandle::find_by_accessible_label(&app.window, "Open Artist 0")
        .map(|link| link.absolute_position())
        .find(|at| at.x == bar)
        .map(|at| LogicalPosition::new(at.x + 20.0, at.y + 5.0))
        .expect("the line in the player bar");
    app.window.global::<Frame>().set_active(true);
    let from = glided(&app, "Artist 2");
    app.wait(3_000);
    window.dispatch_event(WindowEvent::PointerMoved { position: in_bar });
    app.wait(500);
    let held = glided(&app, "Artist 2");
    app.wait(1_000);
    let now = glided(&app, "Artist 2");
    assert_eq!(now[0], held[0], "the line under the pointer rests");
    assert!(held[1] - now[1] > 25.0, "the other one keeps moving");
    assert!(from[1] > held[1]);
}

#[test]
fn a_scroll_bar_only_shows_while_scrolling() {
    let app = harness();
    app.load_playlist(50);
    app.wait(3_000);
    let window = app.window.window();
    let thumb = || {
        ElementHandle::find_by_element_id(&app.window, "Thumb::thumb")
            .find(|thumb| thumb.computed_opacity() > 0.1)
    };
    let shown = || thumb().is_some();
    assert!(!shown());

    let page = LogicalPosition::new(600.0, 500.0);
    window.dispatch_event(WindowEvent::PointerScrolled {
        position: page,
        delta_x: 0.0,
        delta_y: -120.0,
    });
    app.wait(300);
    assert!(shown());
    assert_eq!(app.window.global::<Songs>().get_scroll(), -120.0);

    // It stays while the pointer is on it, and can be dragged.
    let on_thumb = centre(&thumb().expect("a scroll bar"));
    window.dispatch_event(WindowEvent::PointerMoved { position: on_thumb });
    app.wait(5_000);
    assert!(shown());
    let button = PointerEventButton::Left;
    window.dispatch_event(WindowEvent::PointerPressed {
        position: on_thumb,
        button,
    });
    let further = LogicalPosition::new(on_thumb.x, on_thumb.y + 50.0);
    window.dispatch_event(WindowEvent::PointerMoved { position: further });
    window.dispatch_event(WindowEvent::PointerReleased {
        position: further,
        button,
    });
    assert!(app.window.global::<Songs>().get_scroll() < -200.0);

    window.dispatch_event(WindowEvent::PointerMoved { position: page });
    app.wait(2_000);
    assert!(!shown());
    assert!(app.is_idle());
}

#[test]
fn a_slider_loses_its_handle_after_a_click() {
    let app = harness();
    app.ui.player(playing(PlaybackStatus::Paused));
    let handles = || ElementHandle::find_by_element_id(&app.window, "Slider::handle").count();
    assert_eq!(handles(), 0);

    app.click(&app.element("Volume"));
    app.settle();
    assert_eq!(handles(), 1, "the pointer is over it");
    app.window
        .window()
        .dispatch_event(WindowEvent::PointerMoved {
            position: LogicalPosition::new(600.0, 300.0),
        });
    app.settle();
    assert_eq!(handles(), 0);

    // It still has focus, so a key moves it and shows the handle.
    app.sent();
    app.press(Key::RightArrow);
    app.settle();
    assert_eq!(handles(), 1);
    assert!(matches!(&app.commands()[..], [Command::Volume(_)]));
}

#[test]
fn covers_below_the_screen_load_once_the_scrolling_slows() {
    let app = harness();
    app.load_playlist(300);
    app.wait(300);
    assert!(app.loader.waiting() > 0);
    let ahead = app.loader.waiting_ahead();
    assert!(ahead > 10, "two screens of songs, not {ahead}");

    app.window
        .window()
        .dispatch_event(WindowEvent::PointerScrolled {
            position: LogicalPosition::new(600.0, 500.0),
            delta_x: 0.0,
            delta_y: -8_000.0,
        });
    app.wait(110);
    assert_eq!(app.loader.waiting_ahead(), 0, "the page moved too fast");
    app.wait(200);
    assert!(app.loader.waiting_ahead() > 0);
    app.wait(2_000);
    assert!(app.is_idle());
}

#[test]
fn many_artists_stay_still_if_the_system_asks_for_less_motion() {
    let app = harness();
    i_slint_backend_testing::set_motion_preference(
        i_slint_backend_testing::MotionPreference::Reduced,
    );
    app.ui.player(crowded_and_playing());
    app.window.global::<Frame>().set_active(true);
    app.wait(1_000);
    let left = || app.element("Open Artist 0").absolute_position().x;
    let start = left();
    for _ in 0..20 {
        app.wait(500);
        assert_eq!(left(), start);
    }
    // Only the clock of the playing song is left.
    app.ui.player(crowded());
    app.settle();
    assert!(slint::platform::duration_until_next_timer_update().is_none());
}

#[test]
fn the_side_panel_opens_from_the_cover_and_the_edge() {
    let app = harness();
    app.ui.player(playing(PlaybackStatus::Paused));
    let nav = app.window.global::<Nav>();
    assert_eq!(nav.get_side(), Side::NowPlaying);

    app.click(&app.element("Hide Now playing"));
    assert_eq!(nav.get_side(), Side::Closed);
    app.wait(300);
    let edge = ElementHandle::find_by_accessible_label(&app.window, "Open Now playing")
        .find(|button| button.absolute_position().x > 1_000.0)
        .expect("a button at the edge");
    app.click(&edge);
    assert_eq!(nav.get_side(), Side::NowPlaying);
}

#[test]
fn the_top_bar_works_as_a_title_bar() {
    let app = harness();
    app.window.global::<Frame>().set_own_buttons(true);
    let window = app.window.window();
    let double_click = |position| {
        let button = PointerEventButton::Left;
        for _ in 0..2 {
            window.dispatch_event(WindowEvent::PointerPressed { position, button });
            window.dispatch_event(WindowEvent::PointerReleased { position, button });
        }
        app.wait(1_000);
    };
    // The search field, the logo and disabled buttons don't move or resize the window.
    for label in ["Search Spotify", "Back", "Home", "Go to Home"] {
        double_click(centre(&app.element(label)));
        assert!(!window.is_maximized(), "{label}");
    }

    double_click(LogicalPosition::new(200.0, 28.0));
    assert!(window.is_maximized());
    app.click(&app.element("Restore"));
    assert!(!window.is_maximized());
    app.click(&app.element("Maximise"));
    assert!(window.is_maximized());
    app.click(&app.element("Minimise"));
    assert!(window.is_minimized());

    // Closing goes through the same handler as the system's own close button.
    let asked = Rc::new(std::cell::Cell::new(false));
    let seen = Rc::clone(&asked);
    window.on_close_requested(move || {
        seen.set(true);
        slint::CloseRequestResponse::HideWindow
    });
    app.click(&app.element("Close"));
    assert!(asked.get());
}

#[test]
fn the_close_button_leaves_room_to_resize_the_window() {
    let app = harness();
    app.window.global::<Frame>().set_own_buttons(true);
    let window = app.window.window();
    let asked = Rc::new(std::cell::Cell::new(0));
    let seen = Rc::clone(&asked);
    window.on_close_requested(move || {
        seen.set(seen.get() + 1);
        slint::CloseRequestResponse::KeepWindowShown
    });
    let width = window.size().to_logical(window.scale_factor()).width;
    let click = |x, y| {
        let position = LogicalPosition::new(x, y);
        let button = PointerEventButton::Left;
        window.dispatch_event(WindowEvent::PointerPressed { position, button });
        window.dispatch_event(WindowEvent::PointerReleased { position, button });
        asked.get()
    };

    assert_eq!(click(width - 2.0, 28.0), 0, "right edge");
    assert_eq!(click(width - 20.0, 2.0), 0, "top edge");
    assert_eq!(click(width - 8.0, 8.0), 1, "just inside");

    app.click(&app.element("Maximise"));
    let width = window.size().to_logical(window.scale_factor()).width;
    assert_eq!(
        click(width - 1.0, 1.0),
        2,
        "the corner of a maximised window"
    );
}

#[test]
fn now_playing_shows_the_artists_without_loading_albums() {
    let app = harness();
    app.sign_in();
    app.sent();
    let mut state = playing(PlaybackStatus::Paused);
    let track = state.track.as_mut().expect("a song");
    let lead = NamedRef {
        id: Some("r1".into()),
        uri: Some(artist(1).uri),
        name: artist(1).name,
    };
    track.artists = vec![lead.clone(), track.artists[0].clone()];
    let cards = app.window.global::<crate::NowCards>();
    let nav = app.window.global::<Nav>();
    let asked = || {
        let sent = app.sent();
        let of_artist =
            |request: &&Request| matches!(request, Request::NowArtist(id) if id == "r1");
        sent.iter().filter(of_artist).count()
    };

    // Nothing is loaded for a closed panel.
    nav.set_side(Side::Closed);
    app.ui.player(state.clone());
    app.wait(20);
    assert_eq!(asked(), 0);

    nav.set_side(Side::NowPlaying);
    app.wait(20);
    app.ui.player(state.clone());
    assert_eq!(asked(), 1);
    assert_eq!(cards.get_people().row_count(), 2);

    app.ui.event(Event::NowArtist {
        id: "r1".into(),
        card: Ok(Box::new(artist(1))),
    });
    assert!(cards.get_has_picture());
    assert_eq!(cards.get_liked_songs(), "", "not counted yet");
    assert!(
        !app.sent()
            .iter()
            .any(|request| matches!(request, Request::Artist { .. } | Request::TopArtists))
    );

    app.ui.event(Event::Saved {
        uri: artist(1).uri,
        saved: true,
    });
    let label = format!("Unfollow {}", artist(1).name);
    let window = app.window.window();
    window.dispatch_event(WindowEvent::PointerScrolled {
        position: LogicalPosition::new(1_150.0, 400.0),
        delta_x: 0.0,
        delta_y: -450.0,
    });
    app.element("On this track");
    app.element(&label).invoke_accessible_default_action();
    assert!(app.commands().iter().any(
        |command| matches!(command, Command::SetSaved { uri, saved: false } if *uri == artist(1).uri)
    ));

    // The same artist isn't loaded again for their next song.
    state.track = Some(track_row(4).track);
    state.track.as_mut().expect("a song").artists = vec![lead];
    app.ui.player(state);
    assert_eq!(asked(), 0);
    assert_eq!(cards.get_people().row_count(), 1);

    window.dispatch_event(WindowEvent::PointerScrolled {
        position: LogicalPosition::new(1_150.0, 400.0),
        delta_x: 0.0,
        delta_y: 1_000.0,
    });
    app.element("Open queue").invoke_accessible_default_action();
    assert_eq!(nav.get_side(), Side::ComingUp);
}

#[test]
fn the_columns_can_be_resized_and_reset() {
    let app = harness();
    app.load_library();
    let widths = app.window.global::<ColumnWidths>();
    let edge = || centre(&app.element("Width of the library"));
    let window = app.window.window();
    let button = PointerEventButton::Left;
    let drag = |by: f32| {
        let from = edge();
        window.dispatch_event(WindowEvent::PointerMoved { position: from });
        window.dispatch_event(WindowEvent::PointerPressed {
            position: from,
            button,
        });
        for part in [0.5, 1.0] {
            let position = LogicalPosition::new(from.x + by * part, from.y);
            window.dispatch_event(WindowEvent::PointerMoved { position });
        }
        let position = LogicalPosition::new(from.x + by, from.y);
        window.dispatch_event(WindowEvent::PointerReleased { position, button });
    };
    let start = edge().x;

    drag(60.0);
    assert!(
        (edge().x - start - 60.0).abs() < 1.0,
        "it follows the pointer"
    );
    assert!(matches!(
        &app.commands()[..],
        [Command::SavePreferences(preferences)]
            if preferences.library_width == Some(widths.get_library())
    ));
    drag(900.0);
    assert_eq!(edge().x, 420.0, "it stops at the maximum");

    // A smaller window takes the room from the columns.
    window.set_size(LogicalSize::new(860.0, 560.0));
    let panel = centre(&app.element("Width of the side panel")).x;
    assert!(panel - edge().x >= 380.0);
    window.set_size(LogicalSize::new(1280.0, 820.0));
    assert_eq!(edge().x, 420.0);

    app.sent();
    i_slint_backend_testing::mock_elapsed_time(Duration::from_secs(2));
    app.click(&app.element("Width of the library"));
    app.click(&app.element("Width of the library"));
    assert_eq!(edge().x, start);
    assert!(app.commands().iter().any(|command| matches!(
        command,
        Command::SavePreferences(preferences) if preferences.library_width.is_none()
    )));
}

#[test]
fn a_hovered_song_can_be_played_and_paused() {
    let app = harness();
    app.load_songs();
    let hover = |element: &ElementHandle| {
        let at = centre(element);
        app.window
            .window()
            .dispatch_event(WindowEvent::PointerMoved { position: at });
        app.settle();
    };
    let title = |n: u32| track_row(n).track.name;
    let button = |label: &str| ElementHandle::find_by_accessible_label(&app.window, label).next();
    assert!(button(&format!("Play {}", title(4))).is_none());

    hover(&app.song(4));
    let play = button(&format!("Play {}", title(4))).expect("a play button");
    // It stays while the pointer moves onto it.
    hover(&play);
    app.click(&button(&format!("Play {}", title(4))).expect("still there"));
    assert_eq!(first_uri(&app.commands()), track_row(4).track.uri);

    app.ui.player(PlayerState {
        track: Some(track_row(4).track),
        ..playing(PlaybackStatus::Playing)
    });
    app.click(&button(&format!("Pause {}", title(4))).expect("a pause button"));
    assert!(matches!(&app.commands()[..], [Command::Pause]));

    // This one can't be played.
    app.window
        .window()
        .set_size(LogicalSize::new(1280.0, 1200.0));
    hover(&app.song(13));
    assert!(button(&format!("Play {}", title(13))).is_none());
}

#[test]
fn a_card_plays_without_opening_its_page() {
    let app = harness();
    app.load_library();
    let name = playlist(2).name;
    let card = app.element(&format!("Open {name}"));
    app.window
        .window()
        .dispatch_event(WindowEvent::PointerMoved {
            position: centre(&card),
        });
    app.settle();

    app.click(&app.element(&format!("Play {name}")));

    assert!(matches!(
        &app.commands()[..],
        [Command::Play(PlayRequest::Context { uri, offset_uri: None })] if *uri == playlist(2).uri
    ));
    assert_eq!(app.page(), crate::Page::Home);

    // The button can also be reached with the keyboard, and goes away afterwards.
    app.window
        .window()
        .dispatch_event(WindowEvent::PointerExited);
    app.wait(20);
    let play = || {
        let label = format!("Play {}", playlist(3).name);
        ElementHandle::find_by_accessible_label(&app.window, &label).next()
    };
    for _ in 0..60 {
        if play().is_some() {
            break;
        }
        app.press(Key::Tab);
        app.wait(20);
    }
    assert!(play().is_some(), "the card has the focus");
    app.press(Key::Tab);
    app.wait(20);
    app.press(Key::Return);
    assert!(matches!(
        &app.commands()[..],
        [Command::Play(PlayRequest::Context { uri, .. })] if *uri == playlist(3).uri
    ));
    app.press(Key::Tab);
    app.wait(20);
    assert!(play().is_none());
}

#[test]
fn a_song_from_the_queue_plays_with_what_follows() {
    let app = harness();
    app.sign_in();
    app.ui.player(PlayerState {
        context_uri: Some(playlist(1).uri),
        ..playing(PlaybackStatus::Playing)
    });
    let entry = |n: u32, source| QueueEntry {
        source,
        track: track_row(n).track,
    };
    app.ui.queue(Queue {
        previous: Vec::new(),
        upcoming: vec![entry(5, QueueSource::Queue), entry(6, QueueSource::Context)],
    });
    app.sent();
    let queue = app.window.global::<crate::Queue>();

    queue.invoke_play(1);
    queue.invoke_play(0);

    let sent = app.commands();
    assert!(matches!(
        &sent[0],
        Command::Play(PlayRequest::Context { uri, offset_uri: Some(song) })
            if *uri == playlist(1).uri && *song == track_row(6).track.uri
    ));
    assert_eq!(first_uri(&sent[1..]), track_row(5).track.uri);
}

#[test]
fn a_card_follows_the_pointer_while_a_song_is_dragged() {
    let app = harness();
    app.load_songs();
    let song = app.song(1);
    let title = track_row(1).track.name;

    let pointer = centre(&app.element_starting("Burrow, "));
    app.drag_to_burrow(&song);

    let burrow = app.window.global::<Burrow>();
    assert_eq!(burrow.get_dragged().title, title);
    let card = || ElementHandle::find_by_element_id(&app.window, "DragCard::card").next();
    let at = centre(&card().expect("a card"));
    assert!((at.x - pointer.x).abs() < 1.0 && (at.y - pointer.y).abs() < 1.0);
    app.drop_in_burrow();
    assert!(card().is_none());
    assert_eq!(burrow.get_songs().row_count(), 1);
}

#[test]
fn a_playlist_without_a_picture_gets_one_of_ours() {
    let app = harness();
    app.sign_in();
    let without = |n: u32| Card {
        image_url: None,
        ..playlist(n)
    };
    app.ui.event(Event::Library {
        shelf: Shelf::Playlists,
        epoch: 0,
        page: Ok(Page {
            items: vec![without(0), playlist(1)],
            total: 2,
            next_offset: None,
        }),
    });
    let width = |n: usize| {
        let rows = app.window.global::<Playlists>().get_rows();
        rows.row_data(n).expect("a playlist").cover.size().width
    };
    assert!(width(0) > 0);
    assert_eq!(width(1), 0, "its picture is still loading");

    let theme = app.window.global::<Theme>();
    app.ui.event(Event::Cover {
        key: CoverKey {
            url: playlist(1).image_url.expect("an address"),
            side: theme.get_cover_library() as u32,
            shape: Shape::Square,
        },
        picture: None,
    });
    assert!(width(1) > 0, "its picture couldn't be loaded");

    app.open(&playlist(0).uri);
    let songs = app.window.global::<Songs>();
    assert!(songs.get_cover().size().width > 0);
    assert_ne!(songs.get_tint().dark, crate::Tint::default().dark);

    // An unknown playlist may still turn out to have a picture.
    app.open("spotify:playlist:p900");
    assert_eq!(songs.get_cover().size().width, 0);
}

/// Starts a song whose lyrics are asked for.
fn with_lyrics(app: Harness) -> (Harness, PlayerState) {
    app.sign_in();
    let state = PlayerState {
        track: Some(track_row(0).track),
        position_ms: 0,
        position_at: crate::format::now_ms(),
        ..playing(PlaybackStatus::Paused)
    };
    app.ui.player(state.clone());
    (app, state)
}

impl Harness {
    /// Returns the songs whose lyrics were asked for.
    fn lyrics_asked(&self) -> Vec<String> {
        let title = |request| match request {
            Request::Lyrics { song, .. } => Some(song.title),
            _ => None,
        };
        self.sent().into_iter().filter_map(title).collect()
    }

    fn lyrics_arrive(&self, n: u32, found: Result<spowify_core::lyrics::Lyrics, AppError>) {
        let uri = track_row(n).track.uri;
        let found = found.map(FoundLyrics::from_lrclib);
        self.ui.event(Event::Lyrics { uri, found });
    }
}

#[test]
fn the_lyrics_credit_names_their_source() {
    let app = harness();
    app.sign_in();
    app.ui.player(playing(PlaybackStatus::Playing));
    app.window.global::<Lyrics>().invoke_enable(true);
    let credit = || app.window.global::<Lyrics>().get_credit();

    app.lyrics_arrive(2, Ok(mock::lyrics(2)));
    assert_eq!(credit(), "Lyrics from LRCLIB");

    let uri = track_row(2).track.uri;
    let found = Ok(FoundLyrics {
        lyrics: mock::lyrics(2),
        credit: "Lyrics from Spotify".to_owned(),
    });
    app.ui.event(Event::Lyrics { uri, found });
    assert_eq!(credit(), "Lyrics from Spotify");
}

#[test]
fn lyrics_are_only_asked_for_when_turned_on_and_visible() {
    let app = harness();
    app.window.global::<Lyrics>().invoke_enable(false);
    app.sign_in();
    app.ui.player(playing(PlaybackStatus::Playing));
    app.settle();
    assert!(app.lyrics_asked().is_empty());
    app.window.global::<Lyrics>().invoke_enable(true);
    assert_eq!(app.lyrics_asked(), [track_row(2).track.name]);
    app.lyrics_arrive(2, Ok(mock::lyrics(2)));

    let (app, mut state) = with_lyrics(app);
    app.window.global::<Nav>().set_side(Side::Closed);
    app.sent();
    let mut play = |n: u32| {
        state.track = Some(track_row(n).track);
        app.ui.player(state.clone());
    };
    play(1);
    assert!(app.lyrics_asked().is_empty());

    app.window.global::<Nav>().set_side(Side::NowPlaying);
    app.settle();
    assert_eq!(
        app.lyrics_asked().len(),
        0,
        "the first song is still being looked up"
    );
    // The song changed twice meanwhile, so only the last one is asked for.
    play(3);
    app.lyrics_arrive(0, Ok(mock::lyrics(0)));
    assert_eq!(app.lyrics_asked(), [track_row(3).track.name]);
    let lyrics = app.window.global::<Lyrics>();
    assert_eq!(lyrics.get_state(), LyricsState::Loading);

    // Turning it off ignores the answer.
    lyrics.invoke_enable(false);
    app.lyrics_arrive(3, Ok(mock::lyrics(3)));
    assert_eq!(lyrics.get_lines().row_count(), 0);
    assert!(matches!(
        &app.commands()[..],
        [Command::SavePreferences(preferences)] if !preferences.show_lyrics
    ));
}

#[test]
fn lyrics_follow_the_song() {
    let (app, mut state) = with_lyrics(harness());
    app.lyrics_arrive(0, Ok(mock::lyrics(0)));
    let lyrics = app.window.global::<Lyrics>();
    // The lines start at 10 seconds, one every 5 seconds.
    let mut at = |position_ms| {
        state.position_ms = position_ms;
        app.ui.player(state.clone());
        lyrics.get_current()
    };
    assert_eq!(at(0), -1);
    assert_eq!(at(10_000), 0);
    assert_eq!(at(29_999), 3);
    assert_eq!(at(12_000), 0);

    app.sent();
    lyrics.invoke_seek(4);
    assert!(matches!(&app.commands()[..], [Command::Seek(30_000)]));

    for (n, expected) in [
        (5, LyricsState::Plain),
        (6, LyricsState::Missing),
        (7, LyricsState::Missing),
    ] {
        state.track = Some(track_row(n).track);
        app.ui.player(state.clone());
        app.lyrics_arrive(n, Ok(mock::lyrics(n)));
        assert_eq!(lyrics.get_state(), expected);
        assert_eq!(lyrics.get_current(), -1);
    }
}

#[test]
fn the_next_line_moves_up_without_changing_the_card() {
    let (app, mut state) = with_lyrics(harness());
    app.lyrics_arrive(0, Ok(mock::lyrics(0)));
    let mut at = |position_ms| {
        state.position_ms = position_ms;
        app.ui.player(state.clone());
        app.settle();
    };
    let find = |id| ElementHandle::find_by_element_id(&app.window, id).next();
    let room = || find("LyricsPreview::passing").map(|area| area.size().height);
    let now = || find("Passing::now").expect("the current line");
    at(10_000);
    app.wait(400);
    let (tall, rest) = (room(), now().absolute_position().y);
    assert!(tall.is_some());

    at(15_000);
    app.wait(50);
    let moving = now().absolute_position().y;
    assert!(moving > rest, "{moving} and {rest}");
    app.wait(200);
    assert_eq!(now().absolute_position().y, rest);
    for line in 2..8 {
        at(10_000 + line * 5_000);
        app.wait(300);
        assert_eq!(room(), tall, "line {line}");
    }

    // A line that takes two rows gives way to the next one from where that was.
    at(25_000);
    app.wait(400);
    let two_rows = now().size().height;
    at(30_000);
    let moving = now().absolute_position().y - rest;
    assert!(two_rows > now().size().height);
    assert!(
        (moving - two_rows - 8.0).abs() < 8.0,
        "{moving} of {two_rows}"
    );

    // Seeking shows the new line at once.
    at(100_000);
    app.wait(20);
    assert_eq!(now().absolute_position().y, rest);
}

#[test]
fn failed_lyrics_can_be_tried_again() {
    let (app, state) = with_lyrics(harness());
    app.sent();
    let error = AppError::new(ErrorKind::Network, "Couldn't get lyrics from LRCLIB.");
    app.lyrics_arrive(0, Err(error));
    app.ui.player(state);
    assert!(app.lyrics_asked().is_empty());

    app.element("Try again").invoke_accessible_default_action();
    assert_eq!(app.lyrics_asked().len(), 1);
}

#[test]
fn the_full_view_stays_on_the_current_line_until_the_user_scrolls() {
    let (app, mut state) = with_lyrics(harness());
    app.lyrics_arrive(0, Ok(mock::lyrics(0)));
    let lyrics = app.window.global::<Lyrics>();
    app.element("Open lyrics")
        .invoke_accessible_default_action();
    app.settle();
    assert!(lyrics.get_open());
    let mut sing = |line: u64| {
        state.position_ms = 10_000 + line * 5_000;
        app.ui.player(state.clone());
        app.wait(600);
    };
    // Finds the line by its place in the list, because the words repeat.
    let middle = |line: usize| {
        let mut lines = ElementHandle::find_by_element_type_name(&app.window, "LyricLine");
        let line = lines.find(|element| element.accessible_item_index() == Some(line));
        centre(&line.expect("a line")).y
    };
    sing(10);
    let place = middle(10);
    sing(16);
    assert!((middle(16) - place).abs() < 1.0);

    let back = || ElementHandle::find_by_accessible_label(&app.window, "Sync").next();
    assert!(back().is_none());
    app.window
        .window()
        .dispatch_event(WindowEvent::PointerScrolled {
            position: LogicalPosition::new(640.0, 400.0),
            delta_x: 0.0,
            delta_y: 300.0,
        });
    app.wait(600);
    let scrolled = middle(16);
    assert!(scrolled > place + 200.0);
    sing(17);
    assert_eq!(middle(16), scrolled, "it stays where the user scrolled");
    app.click(&back().expect("a way back"));
    app.wait(600);
    assert!((middle(17) - place).abs() < 1.0);
    assert!(back().is_none());

    app.press(Key::Escape);
    assert!(!lyrics.get_open());
}

#[test]
fn the_bars_leave_the_lyrics_while_nothing_moves() {
    let (app, _) = with_lyrics(harness());
    app.lyrics_arrive(0, Ok(mock::lyrics(0)));
    app.window.global::<Lyrics>().set_open(true);
    app.settle();
    let place = || {
        let y = |part| {
            let mut parts = ElementHandle::find_by_element_type_name(&app.window, part);
            parts.next().expect("a part").absolute_position().y
        };
        (y("TopBar"), y("LyricLine"))
    };
    let point_at = |x| {
        let position = LogicalPosition::new(x, 400.0);
        let window = app.window.window();
        window.dispatch_event(WindowEvent::PointerMoved { position });
        app.wait(400);
    };
    point_at(600.0);
    let shown = place();
    assert_eq!(shown.0, 0.0);

    app.wait(3_000);
    let hidden = place();
    assert!(hidden.0 < -30.0);
    assert_eq!(hidden.1, shown.1, "the lyrics stay in place");
    assert!(app.is_idle());

    point_at(601.0);
    assert_eq!(place(), shown);

    // The bars stay while a control has the keyboard focus or a slider is held.
    app.press(Key::Tab);
    app.wait(5_000);
    assert_eq!(place(), shown);
    let position = centre(&app.element("Volume"));
    let button = PointerEventButton::Left;
    let window = app.window.window();
    window.dispatch_event(WindowEvent::PointerPressed { position, button });
    app.wait(5_000);
    assert_eq!(place(), shown);
    window.dispatch_event(WindowEvent::PointerReleased { position, button });
    app.wait(4_000);
    assert_eq!(place(), hidden);

    // Opening a page closes the lyrics.
    point_at(600.0);
    app.click(&app.element("Settings"));
    app.settle();
    assert!(!app.window.global::<Lyrics>().get_open());
    assert_eq!(app.page(), crate::Page::Settings);
}

#[test]
fn liked_songs_are_counted_slowly_and_shown_when_complete() {
    let app = harness();
    app.sign_in();
    app.ui.player(playing(PlaybackStatus::Paused));
    let lead = artist(0);
    app.ui.event(Event::NowArtist {
        id: lead.id.clone(),
        card: Ok(Box::new(artist(0))),
    });
    let liked = || {
        let count = app.window.global::<crate::NowCards>().get_liked_songs();
        (!count.is_empty()).then(|| count.to_string())
    };
    let asked = |wait| {
        app.wait(wait);
        app.sent().into_iter().find_map(|request| match request {
            Request::LikedPage { offset, epoch } => Some((offset, epoch)),
            _ => None,
        })
    };
    let page = |songs: std::ops::Range<u32>, total, next_offset| {
        Ok(Page {
            total,
            ..liked_page(songs, next_offset)
        })
    };

    assert_eq!(asked(9_000), None, "the page loads first");
    let (offset, epoch) = asked(2_000).expect("a page");
    assert_eq!(offset, 0);
    let arrives = |epoch, page| app.ui.event(Event::LikedPage { epoch, page });
    arrives(epoch, page(0..4, 8, Some(4)));
    assert_eq!(asked(4_000), Some((4, epoch)));
    assert_eq!(liked(), None);

    // A limit stops the count for as long as Spotify says.
    let mut limit = AppError::new(ErrorKind::RateLimited, "Spotify is busy.");
    limit.retry_after_secs = Some(40);
    arrives(epoch, Err(limit));
    assert_eq!(asked(39_000), None);
    assert_eq!(asked(2_000), Some((4, epoch)));

    // The list changed elsewhere, so it starts again.
    arrives(epoch, page(4..8, 9, None));
    let (offset, epoch) = asked(4_000).expect("a page");
    assert_eq!(offset, 0);
    arrives(epoch, page(0..8, 8, None));
    assert_eq!(liked().as_deref(), Some("8"));

    app.ui.event(Event::Saved {
        uri: track_row(2).track.uri,
        saved: false,
    });
    assert_eq!(liked().as_deref(), Some("7"));
    app.ui.event(Event::Saved {
        uri: track_row(2).track.uri,
        saved: true,
    });
    assert_eq!(liked().as_deref(), Some("8"));
}

#[test]
fn the_focus_ring_only_follows_the_keyboard() {
    let app = harness();
    app.load_library();
    let ring = || {
        app.settle();
        app.window.global::<crate::Held>().get_ring()
    };
    let row = |n: u32| app.element_starting(&playlist(n).name);

    app.click(&row(0));
    assert!(!ring());
    app.click(&row(1));
    assert!(!ring(), "a second click");
    app.press(Key::DownArrow);
    assert!(ring());
    app.click(&row(0));
    assert!(!ring());

    app.press(Key::Tab);
    assert!(ring());
    app.click(&app.element("Settings"));
    assert!(!ring());
}

#[test]
fn the_playing_mark_moves_until_the_window_is_minimised() {
    let app = harness();
    app.load_library();
    app.ui.player(PlayerState {
        context_uri: Some(playlist(1).uri),
        ..playing(PlaybackStatus::Playing)
    });
    let heights = || -> Vec<f32> {
        ElementHandle::find_by_element_id(&app.window, "PlayingMark::line")
            .map(|bar| bar.size().height)
            .collect()
    };
    let frame = app.window.global::<Frame>();
    frame.set_active(true);
    app.wait(500);
    let before = heights();
    assert_eq!(
        before.len(),
        12,
        "in the library, on the tile and on the card"
    );
    app.wait(300);
    assert_ne!(heights(), before);

    frame.set_active(false);
    app.wait(500);
    let unfocused = heights();
    app.wait(300);
    assert_ne!(heights(), unfocused, "the window can still be seen");

    frame.set_minimized(true);
    app.wait(500);
    let resting = heights();
    app.wait(500);
    assert_eq!(heights(), resting);

    frame.set_minimized(false);
    app.ui.player(PlayerState {
        context_uri: Some(playlist(1).uri),
        ..playing(PlaybackStatus::Paused)
    });
    app.wait(1_000);
    assert!(app.is_idle());
}

#[test]
fn the_side_panel_slides_while_the_page_grows() {
    let app = harness();
    app.load_library();
    app.wait(500);
    let part = |id| ElementHandle::find_by_element_type_name(&app.window, id).next();
    let page = || part("Content").expect("a page").size().width;
    let panel = || part("SidePanel").map(|panel| panel.absolute_position().x);
    let (narrow, open) = (page(), panel().expect("a panel"));

    app.window.global::<Nav>().set_side(Side::Closed);
    app.wait(60);
    assert!(panel().expect("still there") > open);
    assert!(page() > narrow);
    app.wait(400);
    assert_eq!(panel(), None);
    let wide = page();

    app.window.global::<Nav>().set_side(Side::NowPlaying);
    app.wait(60);
    assert!(page() < wide && page() > narrow);
    app.wait(400);
    assert_eq!((page(), panel()), (narrow, Some(open)));
    assert!(app.is_idle());
}

#[test]
fn the_burrow_grows_with_its_songs() {
    let app = harness();
    app.load_playlist(5);
    let height = || {
        let tray = ElementHandle::find_by_element_type_name(&app.window, "BurrowTray").next();
        tray.expect("the tray").size().height
    };
    let burrow = app.window.global::<Burrow>();
    burrow.invoke_toggle(track_row(0).track.uri.into());
    app.wait(400);
    let closed = height();

    burrow.set_open(true);
    app.wait(60);
    let halfway = height();
    app.wait(400);
    let one = height();
    assert!(closed < halfway && halfway < one);

    burrow.invoke_toggle(track_row(1).track.uri.into());
    app.wait(60);
    assert!(height() > one && height() < one + 50.0);
    app.wait(400);
    assert_eq!(height(), one + 50.0);

    burrow.set_open(false);
    app.wait(400);
    assert_eq!(height(), closed);
}

#[test]
fn escape_cancels_a_drag() {
    let app = harness();
    app.load_playlist(3);
    let burrow = app.window.global::<Burrow>();
    app.drag_to_burrow(&app.song(1));
    assert!(burrow.get_over());

    app.press(Key::Escape);
    assert!(!burrow.get_dragging());
    app.drop_in_burrow();
    assert_eq!(burrow.get_songs().row_count(), 0);

    // A song that is let go elsewhere isn't added either.
    app.drag_to_burrow(&app.song(1));
    let position = LogicalPosition::new(700.0, 300.0);
    let button = PointerEventButton::Left;
    let window = app.window.window();
    window.dispatch_event(WindowEvent::PointerMoved { position });
    assert!(!burrow.get_near());
    window.dispatch_event(WindowEvent::PointerReleased { position, button });
    app.settle();
    assert!(!burrow.get_dragging());
    assert_eq!(burrow.get_songs().row_count(), 0);
    assert!(app.commands().is_empty());
}

#[test]
fn about_is_a_part_of_the_settings() {
    let app = harness();
    app.sign_in();
    app.window.global::<Nav>().invoke_open(crate::Page::About);
    app.wait(400);

    let version = app.element(&format!("Spowify {}", env!("CARGO_PKG_VERSION")));
    let y = version.absolute_position().y;
    assert!(y > 56.0 && y < 744.0, "{y}");
    app.click(&app.element("Go to Home"));
    assert_eq!(app.page(), crate::Page::Home);
}
