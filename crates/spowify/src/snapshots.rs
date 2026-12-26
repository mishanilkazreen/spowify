//! Saves pictures of the interface with made-up data, without opening a window:
//! `SPOWIFY_SNAPSHOTS=<folder> cargo test -p spowify -- --ignored`
//!
//! `SPOWIFY_SNAPSHOT_FILTER=album,small` only draws those whose name contains one of the words.
//! `SPOWIFY_SNAPSHOT_SCALE=1.5` draws them sharper, for larger pictures.

use std::cell::Cell;
use std::num::NonZero;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use i_slint_backend_testing::{AccessibleRole, ElementHandle, ElementQuery};
use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Key, Platform, PointerEventButton, WindowAdapter, WindowEvent};
use slint::{
    ComponentHandle, LogicalPosition, LogicalSize, Model, PlatformError, Rgb8Pixel, SharedString,
};
use spowify_core::error::{AppError, ErrorKind};
use spowify_core::model::{PlaybackStatus, PlayerState, SoloistStatus, Track};
use spowify_core::spotify::{AccountProblem, Card, Playback, PlaylistCover, Profile};
use spowify_core::{ExtrasChoice, PlaylistLayout, Preferences, SetupStatus, ThemeMode, Zoom};
use tokio::runtime::Runtime;
use tokio::sync::mpsc::{self, UnboundedReceiver};

use crate::backend::Backend;
use crate::controller::{self, Event, Placed, Request, SetupAction};
use crate::covers::{Fetch, Loader};
use crate::frame::WindowInput;
use crate::mock::{self, Mock, Scenario, album, artist, playlist, track_row};
use crate::ui::Ui;
use crate::{
    AppWindow, Artist, Burrow, ColumnWidths, Dialogs, Library, Lyrics, Nav, Options, Page,
    ReleaseKind, Search, Setup, Side, Songs,
};

/// Longer than the pauses before covers reload and searches start.
const QUIET_ROUNDS: u32 = 8;
const ROUND: Duration = Duration::from_millis(50);

struct Headless {
    screen: Rc<MinimalSoftwareWindow>,
    clock: Clock,
}

/// The time that animations and timers see.
enum Clock {
    Real(Instant),
    /// Runs until the test stops it at a time.
    Stoppable(Instant, Rc<Cell<Option<Duration>>>),
    /// Only moves when the test changes it.
    Set(Rc<Cell<Duration>>),
}

impl Platform for Headless {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        Ok(self.screen.clone())
    }

    fn duration_since_start(&self) -> Duration {
        match &self.clock {
            Clock::Real(start) => start.elapsed(),
            Clock::Stoppable(start, stopped) => stopped.get().unwrap_or_else(|| start.elapsed()),
            Clock::Set(time) => time.get(),
        }
    }
}

struct Scene {
    window: AppWindow,
    ui: Rc<Ui>,
    mock: Mock,
    requests: UnboundedReceiver<Request>,
    covers: UnboundedReceiver<Event>,
    runtime: Runtime,
    /// False to leave requests unanswered, as if the network were slow.
    answers: bool,
}

/// Makes up covers as slowly as a real download.
struct SlowCovers;

/// A guess at how long Spotify's servers take to send a cover.
const COVER_DELAY: Duration = Duration::from_millis(80);

impl Fetch for SlowCovers {
    async fn fetch(&self, url: &str) -> Result<Vec<u8>, String> {
        tokio::time::sleep(COVER_DELAY).await;
        mock::Covers.fetch(url).await
    }
}

impl Scene {
    fn new(scenario: Scenario) -> Self {
        Self::with_covers(scenario, mock::Covers)
    }

    fn with_covers(scenario: Scenario, covers: impl Fetch) -> Self {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .expect("runtime");
        let (deliver, arrived) = mpsc::unbounded_channel();
        let loader = Loader::start(runtime.handle(), Arc::new(covers), move |key, picture| {
            let _ = deliver.send(Event::Cover { key, picture });
        });
        let window = AppWindow::new().expect("window");
        let (sender, requests) = mpsc::unbounded_channel();
        let ui = Ui::new(&window, sender, loader);
        ui.apply_preferences(Preferences::default());
        let mock = Mock::new(scenario);
        Self {
            window,
            ui,
            mock,
            requests,
            covers: arrived,
            runtime,
            answers: true,
        }
    }

    fn start(&mut self) {
        let status = self.mock.setup_updates().borrow().clone();
        self.ui.setup(&status.expect("a status"));
        self.ui.player(self.mock.player_state().borrow().clone());
        self.ui.queue(self.mock.queue_updates().borrow().clone());
    }

    /// Reports a setup status with a saved Client ID.
    fn status(&self, signed_in: bool, soloist: SoloistStatus) {
        self.ui.setup(&SetupStatus {
            has_client_id: true,
            signed_in,
            soloist,
        });
    }

    fn type_client_id(&self, text: &str) {
        let field = ElementHandle::find_by_accessible_label(&self.window, "Spotify Client ID")
            .next()
            .expect("the field");
        field.set_accessible_value(text.to_owned());
    }

    /// Presses the sign-in button and leaves the browser open.
    fn start_sign_in(&mut self) {
        self.status(false, SoloistStatus::NotInstalled);
        self.press("Get started");
        self.answers = false;
        self.window.global::<Setup>().invoke_sign_in();
    }

    /// Signs in and leaves the account check unanswered.
    fn finish_sign_in(&mut self) {
        self.start_sign_in();
        self.status(true, SoloistStatus::NotInstalled);
        self.ui.event(Event::SignInEnded(Ok(())));
    }

    /// Signs in as a user who hasn't chosen about the extra features.
    fn open_extras(&mut self) {
        self.ui.apply_extras_choice(Some(ExtrasChoice::NotAsked));
        self.finish_sign_in();
        self.ui.event(Event::Account(None));
    }

    /// Answers requests and delivers covers until nothing new has happened for a while.
    fn settle(&mut self) {
        let mut quiet = 0;
        while quiet < QUIET_ROUNDS {
            quiet += 1;
            self.draw();
            while let Ok(request) = self.requests.try_recv() {
                if !self.answers {
                    continue;
                }
                quiet = 0;
                let event = self
                    .runtime
                    .block_on(controller::handle(&self.mock, request));
                if let Some(event) = event {
                    self.ui.event(event);
                }
            }
            thread::sleep(ROUND);
            while let Ok(cover) = self.covers.try_recv() {
                quiet = 0;
                self.ui.event(cover);
            }
        }
    }

    /// Answers what is waiting.
    fn answer(&mut self) {
        while let Ok(request) = self.requests.try_recv() {
            let event = self
                .runtime
                .block_on(controller::handle(&self.mock, request));
            if let Some(event) = event {
                self.ui.event(event);
            }
        }
        while let Ok(cover) = self.covers.try_recv() {
            self.ui.event(cover);
        }
    }

    fn draw(&self) -> image::RgbaImage {
        slint::platform::update_timers_and_animations();
        let pixels = self.window.window().take_snapshot().expect("a picture");
        image::RgbaImage::from_raw(pixels.width(), pixels.height(), pixels.as_bytes().to_vec())
            .expect("whole rows")
    }

    fn open(&mut self, page: Page) {
        self.window.global::<Nav>().invoke_open(page);
        self.settle();
    }

    /// Opens a playlist, album or artist.
    fn open_item(&mut self, card: &Card) {
        self.window
            .global::<Nav>()
            .invoke_open_item((&card.uri).into());
        self.settle();
    }

    /// Plays a song by `count` artists.
    fn crowd(&self, count: usize) {
        let mut state = self.mock.player_state().borrow().clone();
        if let Some(track) = &mut state.track {
            let names = track.artists.iter().cycle().take(count).cloned();
            track.artists = names.collect();
        }
        self.ui.player(state);
    }

    /// Opens a page that keeps loading.
    fn open_unanswered(&mut self, uri: &str) {
        self.answers = false;
        self.window.global::<Nav>().invoke_open_item(uri.into());
        // Longer than it takes for the placeholders to show.
        thread::sleep(Duration::from_millis(200));
    }

    fn pause(&self) {
        let state = self.mock.player_state().borrow().clone();
        self.ui.player(PlayerState {
            status: PlaybackStatus::Paused,
            ..state
        });
    }

    /// Puts songs in the Burrow and opens it.
    fn fill_burrow(&self, songs: std::ops::Range<u32>) {
        let burrow = self.window.global::<Burrow>();
        for n in songs {
            burrow.invoke_toggle(track_row(n).track.uri.into());
        }
        burrow.set_open(true);
    }

    /// Holds a song from the playlist page over the Burrow.
    fn drag(&self, song: u32) {
        let row = self.song(song);
        self.drag_to(row, self.find(|label| label.starts_with("Burrow, ")));
    }

    /// Returns the centre of a song's row.
    fn song(&self, song: u32) -> LogicalPosition {
        let start = format!("{} by ", track_row(song).track.name);
        self.find(move |label| label.starts_with(&start))
    }

    /// Returns the centre of a playlist's row in the library.
    fn library_row(&self, n: u32) -> LogicalPosition {
        let start = format!("{}, ", playlist(n).name);
        self.find(move |label| label.starts_with(&start))
    }

    /// Drags a row without letting go.
    fn drag_to(&self, from: LogicalPosition, to: LogicalPosition) {
        let window = self.window.window();
        window.dispatch_event(WindowEvent::PointerMoved { position: from });
        self.draw();
        window.dispatch_event(WindowEvent::PointerPressed {
            position: from,
            button: PointerEventButton::Left,
        });
        for position in [LogicalPosition::new(from.x - 40.0, from.y), to] {
            window.dispatch_event(WindowEvent::PointerMoved { position });
        }
    }

    fn right_click(&self, position: LogicalPosition) {
        let button = PointerEventButton::Right;
        let window = self.window.window();
        window.dispatch_event(WindowEvent::PointerMoved { position });
        window.dispatch_event(WindowEvent::PointerPressed { position, button });
        window.dispatch_event(WindowEvent::PointerReleased { position, button });
    }

    /// Opens the details and reads a made-up picture into them.
    fn choose_picture(&mut self) {
        self.window.global::<Songs>().invoke_change_picture();
        self.settle();
        let file = mock::png(640, 480, [40, 90, 200]);
        let picture = self.runtime.block_on(PlaylistCover::from_picture(file));
        self.ui.event(Event::PictureRead(picture));
    }

    /// Lets another device play instead of this one.
    fn play_elsewhere(&mut self, device: usize) {
        self.ui.player(PlayerState::default());
        self.ui.event(Event::Playback(Ok(Some(Box::new(Playback {
            device: mock::devices().remove(device),
            state: self.mock.player_state().borrow().clone(),
        })))));
        self.answers = false;
    }

    /// Scrolls Home down in steps, so that its parts load.
    fn scroll_home(&mut self, steps: u32) {
        let size = self.window.window().size();
        let page = LogicalPosition::new(size.width as f32 / 2.0, size.height as f32 / 2.0);
        for _ in 0..steps {
            self.wheel(page, -400.0);
            self.settle();
        }
    }

    fn load_liked(&mut self) {
        self.ui.load_liked_after(Duration::ZERO);
        for _ in 0..12 {
            self.settle();
            thread::sleep(Duration::from_millis(600));
        }
    }

    /// Shows only one kind of search result.
    fn show_only(&mut self, filter: &str) {
        self.search("e");
        self.press(&format!("Show only {filter}"));
        self.settle();
    }

    /// Returns the centre of the first element whose label matches.
    fn find(&self, matches: impl Fn(&str) -> bool + 'static) -> LogicalPosition {
        let element = ElementQuery::from_root(&self.window)
            .match_predicate(move |element| {
                element.accessible_role() != Some(AccessibleRole::Text)
                    && element
                        .accessible_label()
                        .is_some_and(|label| matches(&label))
            })
            .find_first()
            .expect("an element with that label");
        let (at, size) = (element.absolute_position(), element.size());
        LogicalPosition::new(at.x + size.width / 2.0, at.y + size.height / 2.0)
    }

    /// Moves the pointer onto the first element whose label matches.
    fn hover(&self, matches: impl Fn(&str) -> bool + 'static) {
        let position = self.find(matches);
        let window = self.window.window();
        window.dispatch_event(WindowEvent::PointerMoved { position });
    }

    /// Waits over a button until its tooltip shows.
    fn show_tip(&mut self, matches: impl Fn(&str) -> bool + 'static) {
        self.hover(matches);
        self.settle();
        thread::sleep(Duration::from_millis(1_000));
        self.settle();
    }

    fn wheel(&self, position: LogicalPosition, delta_y: f32) {
        let window = self.window.window();
        window.dispatch_event(WindowEvent::PointerScrolled {
            position,
            delta_x: 0.0,
            delta_y,
        });
    }

    fn scroll_panel(&self, delta_y: f32) {
        let close = self.find(|label| label == "Hide Now playing");
        self.wheel(LogicalPosition::new(close.x, close.y + 100.0), delta_y);
    }

    fn set_columns(&self, library: f32, panel: f32) {
        self.ui.apply_preferences(Preferences {
            own_order: false,
            order_explained: true,
            library_width: Some(library),
            panel_width: Some(panel),
            show_lyrics: true,
            ..Preferences::default()
        });
    }

    /// Stops at 42 seconds of a song.
    fn show_lyrics(&mut self, song: u32) {
        self.show_lyrics_of(track_row(song).track);
    }

    /// Shows lyrics with a cover in two colours, beside the page or in the whole window.
    fn show_lyrics_on(&mut self, colours: &str, open: bool) {
        self.show_lyrics_of(Track {
            image_url: Some(format!("https://covers.invalid/{colours}")),
            ..track_row(0).track
        });
        self.window.global::<Lyrics>().set_open(open);
    }

    fn show_lyrics_of(&mut self, track: Track) {
        let state = self.mock.player_state().borrow().clone();
        self.ui.player(PlayerState {
            track: Some(track),
            position_ms: 42_000,
            status: PlaybackStatus::Paused,
            ..state
        });
        self.settle();
    }

    /// Shows lyrics in the whole window while the song plays.
    fn play_lyrics_at(&mut self, position_ms: u64) {
        let state = self.mock.player_state().borrow().clone();
        self.ui.player(PlayerState {
            position_ms,
            status: PlaybackStatus::Playing,
            ..state
        });
        self.window.global::<Lyrics>().set_open(true);
        self.settle();
    }

    /// Opens Settings and saves a purple theme.
    fn save_own_theme(&mut self) {
        self.open(Page::Settings);
        self.ui.apply_preferences(Preferences {
            theme: ThemeMode::Custom,
            ..Preferences::default()
        });
        self.press("New theme");
        self.settle();
        let options = self.window.global::<Options>();
        options.invoke_save_theme(
            r##"{"base": "dark", "colors": {"background": "#1b1422", "surface": "#261c30", "accent": "#c678dd", "on-accent": "#1b1422"}}"##.into(),
        );
    }

    /// Types into the search field.
    fn type_search(&self, text: &str) {
        self.click(self.find(|label| label == "Search Spotify"));
        for letter in text.chars() {
            self.key(letter);
        }
    }

    fn click(&self, position: LogicalPosition) {
        let button = PointerEventButton::Left;
        let window = self.window.window();
        window.dispatch_event(WindowEvent::PointerPressed { position, button });
        window.dispatch_event(WindowEvent::PointerReleased { position, button });
    }

    fn key(&self, key: impl Into<SharedString>) {
        let text = key.into();
        let window = self.window.window();
        window.dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
        window.dispatch_event(WindowEvent::KeyReleased { text });
    }

    fn search(&mut self, text: &str) {
        self.window.global::<Search>().invoke_accepted(text.into());
        self.settle();
    }

    fn has(&self, label: &str) -> bool {
        let mut found = ElementHandle::find_by_accessible_label(&self.window, label);
        found.next().is_some()
    }

    fn press(&self, label: &str) {
        ElementHandle::find_by_accessible_label(&self.window, label)
            .find(|element| element.accessible_role() != Some(AccessibleRole::Text))
            .unwrap_or_else(|| panic!("nothing is labelled {label:?}"))
            .invoke_accessible_default_action();
    }
}

type Arrange = fn(&mut Scene);

/// A picture to draw after `arrange`.
struct Shot {
    name: String,
    scenario: Scenario,
    dark: bool,
    size: LogicalSize,
    arrange: Arrange,
}

const FULL: LogicalSize = LogicalSize::new(1440.0, 900.0);
const SMALL: LogicalSize = LogicalSize::new(860.0, 560.0);

/// Screens that are drawn in both themes and both sizes.
const EVERYWHERE: [(&str, Arrange); 53] = [
    ("artist-plain", |scene| {
        scene.mock.turn_extras_off();
        scene.open_item(&artist(1));
    }),
    ("playlist-someone", |scene| scene.open_item(&playlist(2))),
    ("artist-many", |scene| {
        scene.load_liked();
        scene.open_item(&artist(0));
    }),
    ("artist-end", |scene| {
        scene.open_item(&artist(0));
        scene.scroll_home(4);
    }),
    ("artist-newcomer", |scene| scene.open_item(&artist(9))),
    ("releases", |scene| {
        scene.open_item(&artist(0));
        let artist = scene.window.global::<Artist>();
        artist.invoke_show_all(ReleaseKind::Singles);
    }),
    ("home-middle", |scene| scene.scroll_home(2)),
    ("home-end", |scene| scene.scroll_home(9)),
    ("connect", |scene| {
        scene.window.global::<Nav>().set_side(Side::Connect);
    }),
    ("elsewhere", |scene| {
        scene.window.global::<Nav>().set_side(Side::Connect);
        scene.settle();
        scene.play_elsewhere(1);
    }),
    ("playlist-menu", |scene| {
        scene.right_click(scene.library_row(1))
    }),
    ("page-menu", |scene| {
        scene.open_item(&playlist(0));
        scene.press("More options");
    }),
    ("song-menu", |scene| {
        scene.open_item(&playlist(0));
        scene.right_click(scene.song(1));
    }),
    ("reorder-song", |scene| {
        scene.open_item(&playlist(0));
        let to = scene.song(0);
        scene.drag_to(scene.song(2), LogicalPosition::new(to.x, to.y - 20.0));
    }),
    ("song-to-playlist", |scene| {
        scene.open_item(&playlist(0));
        scene.drag_to(scene.song(1), scene.library_row(1));
    }),
    ("reorder-library", |scene| {
        let to = scene.library_row(0);
        let layout = PlaylistLayout {
            pinned: vec![playlist(0).id],
            order: Vec::new(),
        };
        scene.ui.apply_layout(layout);
        scene.drag_to(
            scene.library_row(2),
            LogicalPosition::new(to.x, to.y + 26.0),
        );
    }),
    ("already-there", |scene| {
        scene.ui.event(Event::Placed {
            playlist: playlist(0).id,
            uri: track_row(1).track.uri,
            outcome: Ok(Placed::AlreadyThere),
        });
    }),
    ("home", |_| {}),
    ("playlist", |scene| scene.open_item(&playlist(0))),
    ("album", |scene| scene.open_item(&album(5))),
    ("artist", |scene| scene.open_item(&artist(1))),
    ("search", |scene| scene.search("e")),
    ("playlists", |scene| scene.open(Page::Playlists)),
    ("liked", |scene| {
        scene.window.global::<Library>().invoke_activate(0);
    }),
    ("queue", |scene| {
        scene.window.global::<Nav>().set_side(Side::ComingUp);
    }),
    ("activity", |scene| {
        scene.window.global::<Nav>().set_side(Side::Activity);
    }),
    ("save-menu", |scene| {
        scene.open_item(&playlist(0));
        let song = track_row(1).track.name;
        scene.press(&format!("Change where {song} is saved"));
    }),
    ("burrow", |scene| {
        scene.open_item(&playlist(0));
        scene.fill_burrow(1..7);
    }),
    ("burrow-drag", |scene| {
        scene.open_item(&playlist(0));
        scene.drag(1);
    }),
    ("playlist-opening", |scene| {
        scene.open_unanswered(&playlist(0).uri);
    }),
    ("now-playing", |scene| {
        // Turns the wheel over the panel, to show the cards below the song.
        let close = scene.find(|label| label == "Hide Now playing");
        scene
            .window
            .window()
            .dispatch_event(WindowEvent::PointerScrolled {
                position: LogicalPosition::new(close.x, close.y + 100.0),
                delta_x: 0.0,
                delta_y: -2_000.0,
            });
    }),
    ("panel-closed", |scene| {
        scene.crowd(12);
        scene.window.global::<Nav>().set_side(Side::Closed);
        scene.settle();
    }),
    ("filter-menu", |scene| scene.press("Sort and filter")),
    ("new-playlist", |scene| scene.press("New playlist")),
    ("hover-song", |scene| {
        scene.open_item(&playlist(0));
        let song = track_row(2).track.name;
        scene.hover(move |label| label.starts_with(&song));
    }),
    ("hover-tile", |scene| {
        let name = playlist(1).name;
        scene.hover(move |label| label == format!("Open {name}"));
    }),
    ("hover-card", |scene| {
        scene.open(Page::Playlists);
        let name = playlist(1).name;
        scene.hover(move |label| label == format!("Open {name}"));
    }),
    ("scroll-bar", |scene| {
        scene.open_item(&playlist(0));
        scene.settle();
        scene.wheel(LogicalPosition::new(450.0, 400.0), -300.0);
    }),
    ("wide-columns", |scene| scene.set_columns(420.0, 460.0)),
    ("artist-card", |scene| scene.scroll_panel(-600.0)),
    ("lyrics-card", |scene| {
        scene.show_lyrics(0);
        scene.scroll_panel(-2_000.0);
    }),
    ("lyrics", |scene| {
        scene.show_lyrics(0);
        scene.window.global::<Lyrics>().set_open(true);
    }),
    ("lyrics-resting", |scene| {
        scene.show_lyrics(0);
        scene.window.global::<Lyrics>().set_open(true);
        scene.settle();
        thread::sleep(Duration::from_millis(3_200));
    }),
    ("suggestions", |scene| {
        scene.type_search("ki");
        scene.settle();
        scene.key(Key::DownArrow);
    }),
    ("playing-mark", |scene| {
        scene.window.global::<crate::Frame>().set_active(true);
        scene.open_item(&playlist(0));
    }),
    ("keyboard-ring", |scene| {
        scene.open_item(&playlist(0));
        let song = format!("{} by ", track_row(0).track.name);
        scene.click(scene.find(move |label| label.starts_with(&song)));
        scene.key(Key::DownArrow);
    }),
    ("liked-count", |scene| {
        scene.load_liked();
        scene.scroll_panel(-600.0);
    }),
    ("floating-message", |scene| {
        scene
            .ui
            .show_error("Spotify can't be reached. Check your connection.");
    }),
    ("notifications-full", |scene| {
        for n in 1..=20 {
            let message = format!("Message {n}: Spotify can't be reached. Check your connection.");
            scene.ui.show_error(&message);
        }
        scene.press("Notifications, 20 new");
    }),
    ("details-picture", |scene| {
        scene.open_item(&playlist(0));
        scene.choose_picture();
    }),
    ("details-picture-hover", |scene| {
        scene.open_item(&playlist(0));
        scene.press("Playlist details");
        scene.settle();
        // Parts of a popup report their place inside it, so this is the picture's place in the window.
        let position = LogicalPosition::new(618.0, 342.0);
        let window = scene.window.window();
        window.dispatch_event(WindowEvent::PointerMoved { position });
    }),
    ("banner-hover", |scene| {
        scene.hover(|label| label.starts_with("Carry on with "));
    }),
    ("home-playing", |scene| {
        scene.window.global::<crate::Frame>().set_active(true);
        let state = scene.mock.player_state().borrow().clone();
        scene.ui.player(PlayerState {
            context_uri: Some(playlist(1).uri),
            ..state
        });
    }),
];

/// A picture drawn some milliseconds after `act`, while something still moves.
struct Halfway {
    name: &'static str,
    after_ms: u64,
    prepare: Arrange,
    act: Arrange,
}

const HALFWAY: [Halfway; 10] = [
    Halfway {
        name: "shelf-moving",
        after_ms: 60,
        prepare: |scene| {
            for _ in 0..10 {
                if scene.has("More new albums") {
                    break;
                }
                scene.scroll_home(1);
            }
        },
        act: |scene| scene.press("More new albums"),
    },
    Halfway {
        name: "line-changing",
        after_ms: 50,
        prepare: |scene| scene.show_lyrics(0),
        act: |scene| {
            let lyrics = scene.window.global::<Lyrics>();
            lyrics.set_current(lyrics.get_current() + 1);
        },
    },
    Halfway {
        name: "panel-closing",
        after_ms: 60,
        prepare: |_| {},
        act: |scene| scene.window.global::<Nav>().set_side(Side::Closed),
    },
    Halfway {
        name: "panel-opening",
        after_ms: 60,
        prepare: |scene| scene.window.global::<Nav>().set_side(Side::Closed),
        act: |scene| scene.window.global::<Nav>().set_side(Side::NowPlaying),
    },
    Halfway {
        name: "burrow-opening",
        after_ms: 50,
        prepare: |scene| {
            scene.fill_burrow(1..5);
            scene.window.global::<Burrow>().set_open(false);
        },
        act: |scene| scene.window.global::<Burrow>().set_open(true),
    },
    Halfway {
        name: "burrow-closing",
        after_ms: 50,
        prepare: |scene| scene.fill_burrow(1..5),
        act: |scene| scene.window.global::<Burrow>().set_open(false),
    },
    Halfway {
        name: "burrow-growing",
        after_ms: 50,
        prepare: |scene| scene.fill_burrow(1..3),
        act: |scene| scene.fill_burrow(3..4),
    },
    Halfway {
        name: "menu-opening",
        after_ms: 40,
        prepare: |_| {},
        act: |scene| scene.press("Sort and filter"),
    },
    Halfway {
        name: "dialog-opening",
        after_ms: 40,
        prepare: |_| {},
        act: |scene| scene.press("New playlist"),
    },
    Halfway {
        name: "bars-leaving",
        after_ms: 3_060,
        prepare: |scene| scene.show_lyrics(0),
        act: |scene| scene.window.global::<Lyrics>().set_open(true),
    },
];

/// Screens that are drawn once: the name, scenario, theme and size.
type Screen = (&'static str, Scenario, bool, LogicalSize, Arrange);

const ONCE: [Screen; 82] = [
    ("settings-dark", Scenario::Ready, true, FULL, |scene| {
        scene.open(Page::Settings);
    }),
    ("settings-player", Scenario::Ready, true, FULL, |scene| {
        scene.open(Page::Settings);
        scene.press("Jump to Player");
    }),
    (
        "settings-player-small",
        Scenario::Ready,
        false,
        SMALL,
        |scene| {
            scene.open(Page::Settings);
            scene.press("Jump to Player");
        },
    ),
    ("settings-library", Scenario::Ready, false, FULL, |scene| {
        scene.open(Page::Settings);
        scene.press("Jump to Library");
    }),
    (
        "settings-theme-editor",
        Scenario::Ready,
        true,
        FULL,
        |scene| {
            scene.open(Page::Settings);
            scene.ui.apply_preferences(Preferences {
                theme: ThemeMode::Custom,
                ..Preferences::default()
            });
            scene.press("New theme");
            scene.settle();
            scene.press("New theme");
        },
    ),
    (
        "settings-theme-empty",
        Scenario::Ready,
        false,
        SMALL,
        |scene| {
            scene.open(Page::Settings);
            scene.ui.apply_preferences(Preferences {
                theme: ThemeMode::Custom,
                ..Preferences::default()
            });
            scene.press("Jump to Display");
        },
    ),
    ("settings-theme-own", Scenario::Ready, true, FULL, |scene| {
        scene.save_own_theme();
    }),
    (
        "settings-theme-folded",
        Scenario::Ready,
        true,
        FULL,
        |scene| {
            scene.save_own_theme();
            scene.window.global::<ColumnWidths>().set_folded(true);
        },
    ),
    ("lyrics-playing-1", Scenario::Ready, true, FULL, |scene| {
        scene.play_lyrics_at(38_000);
    }),
    ("lyrics-playing-2", Scenario::Ready, true, FULL, |scene| {
        scene.play_lyrics_at(43_000);
    }),
    ("lyrics-playing-3", Scenario::Ready, true, FULL, |scene| {
        scene.play_lyrics_at(53_000);
    }),
    ("lyrics-playing-4", Scenario::Ready, true, FULL, |scene| {
        scene.play_lyrics_at(58_000);
    }),
    (
        "settings-theme-error",
        Scenario::Ready,
        true,
        SMALL,
        |scene| {
            scene.open(Page::Settings);
            scene.ui.apply_preferences(Preferences {
                theme: ThemeMode::Custom,
                ..Preferences::default()
            });
            scene.press("Jump to Display");
            scene.press("New theme");
            scene.settle();
            let options = scene.window.global::<Options>();
            options.invoke_save_theme(r#"{"base": "dim"}"#.into());
        },
    ),
    ("settings-dropdown", Scenario::Ready, true, FULL, |scene| {
        scene.open(Page::Settings);
        scene.press("Jump to Player");
        scene.settle();
        scene.press("Volume levelling");
    }),
    (
        "settings-quality-tip",
        Scenario::Ready,
        true,
        FULL,
        |scene| {
            scene.open(Page::Settings);
            scene.press("Jump to Player");
            scene.settle();
            scene.show_tip(|label| label == "Audio quality");
        },
    ),
    ("settings-system", Scenario::Ready, true, SMALL, |scene| {
        scene.open(Page::Settings);
        scene.press("Jump to System");
        scene.settle();
        scene.press("Check for updates");
    }),
    ("contrast-home", Scenario::Ready, true, FULL, |scene| {
        scene.ui.apply_preferences(Preferences {
            contrast: true,
            ..Preferences::default()
        });
    }),
    (
        "contrast-songs-light",
        Scenario::Ready,
        false,
        FULL,
        |scene| {
            scene.ui.apply_preferences(Preferences {
                contrast: true,
                ..Preferences::default()
            });
            scene.open_item(&playlist(0));
        },
    ),
    ("contrast-settings", Scenario::Ready, true, FULL, |scene| {
        scene.ui.apply_preferences(Preferences {
            contrast: true,
            ..Preferences::default()
        });
        scene.open(Page::Settings);
    }),
    ("compact-songs", Scenario::Ready, true, FULL, |scene| {
        scene.ui.apply_preferences(Preferences {
            compact: true,
            ..Preferences::default()
        });
        scene.open_item(&playlist(0));
    }),
    ("zoom-large", Scenario::Ready, true, FULL, |scene| {
        scene.ui.apply_preferences(Preferences {
            zoom: Zoom::Large,
            ..Preferences::default()
        });
    }),
    ("folded-library", Scenario::Ready, true, FULL, |scene| {
        scene.window.global::<ColumnWidths>().set_folded(true);
        scene.fill_burrow(1..3);
        scene.window.global::<Burrow>().set_open(false);
    }),
    (
        "folded-library-tip",
        Scenario::Ready,
        false,
        SMALL,
        |scene| {
            scene.window.global::<ColumnWidths>().set_folded(true);
            scene.settle();
            scene.show_tip(|label| label.starts_with("Liked songs"));
        },
    ),
    ("tip-repeat", Scenario::Ready, true, SMALL, |scene| {
        scene.show_tip(|label| label.starts_with("Repeat"));
    }),
    ("tip-save", Scenario::Ready, false, SMALL, |scene| {
        scene.show_tip(|label| {
            label.starts_with("Change where") || label.ends_with("to Liked songs")
        });
    }),
    ("tip-device", Scenario::Ready, true, SMALL, |scene| {
        scene.show_tip(|label| label == "Connect to a device");
    }),
    ("tip-volume", Scenario::Ready, false, SMALL, |scene| {
        scene.show_tip(|label| label == "Mute");
    }),
    ("tip-close", Scenario::Ready, true, SMALL, |scene| {
        scene.show_tip(|label| label == "Close");
    }),
    ("tip-cover", Scenario::Ready, false, SMALL, |scene| {
        scene.show_tip(|label| label == "Hide Now playing");
    }),
    ("tip-profile", Scenario::Ready, true, SMALL, |scene| {
        let name = "Somebody with a very long name that doesn't fit on a single line of a tip";
        scene
            .window
            .global::<crate::Profile>()
            .set_name(name.into());
        scene.show_tip(|label| label == "Your profile");
    }),
    ("cover-bright", Scenario::Ready, true, FULL, |scene| {
        scene.show_lyrics_on("ffffff-ffee33", true);
    }),
    (
        "cover-bright-light",
        Scenario::Ready,
        false,
        FULL,
        |scene| {
            scene.show_lyrics_on("ffffff-ffee33", true);
        },
    ),
    ("cover-black", Scenario::Ready, true, FULL, |scene| {
        scene.show_lyrics_on("050505-101018", true);
    }),
    ("cover-black-light", Scenario::Ready, false, FULL, |scene| {
        scene.show_lyrics_on("050505-101018", true);
    }),
    ("cover-two", Scenario::Ready, true, FULL, |scene| {
        scene.show_lyrics_on("e03030-2050d0", true);
    }),
    ("cover-two-light", Scenario::Ready, false, FULL, |scene| {
        scene.show_lyrics_on("e03030-2050d0", true);
    }),
    ("cover-grey", Scenario::Ready, true, FULL, |scene| {
        scene.show_lyrics_on("808080-a0a0a0", true);
    }),
    ("cover-grey-light", Scenario::Ready, false, FULL, |scene| {
        scene.show_lyrics_on("808080-a0a0a0", true);
    }),
    ("cover-yellow", Scenario::Ready, true, FULL, |scene| {
        scene.show_lyrics_on("ffe600-ff5500", true);
    }),
    (
        "cover-yellow-light",
        Scenario::Ready,
        false,
        FULL,
        |scene| {
            scene.show_lyrics_on("ffe600-ff5500", true);
        },
    ),
    ("cover-card", Scenario::Ready, true, FULL, |scene| {
        scene.show_lyrics_on("ffe600-ff5500", false);
    }),
    ("cover-card-light", Scenario::Ready, false, FULL, |scene| {
        scene.show_lyrics_on("e03030-2050d0", false);
    }),
    ("search-songs", Scenario::Ready, true, FULL, |scene| {
        scene.show_only("songs");
    }),
    ("search-artists", Scenario::Ready, false, SMALL, |scene| {
        scene.show_only("artists");
    }),
    ("search-albums", Scenario::Ready, true, SMALL, |scene| {
        scene.show_only("albums");
    }),
    ("search-playlists", Scenario::Ready, false, FULL, |scene| {
        scene.show_only("playlists");
    }),
    ("liked-by", Scenario::Ready, false, FULL, |scene| {
        scene.load_liked();
        scene.open_item(&artist(0));
        scene.window.global::<Artist>().invoke_open_liked();
    }),
    ("playlist-slim", Scenario::Ready, true, FULL, |scene| {
        scene.open_item(&playlist(4));
        scene.scroll_home(2);
    }),
    ("picture-sign-in", Scenario::Ready, false, FULL, |scene| {
        scene.open_item(&playlist(0));
        scene.choose_picture();
        let dialogs = scene.window.global::<Dialogs>();
        dialogs.invoke_submit(dialogs.get_name(), dialogs.get_description());
        scene.ui.event(Event::CanUploadCovers(Ok(false)));
        scene.answers = false;
    }),
    ("picture-drop", Scenario::Ready, true, FULL, |scene| {
        scene.open_item(&playlist(0));
        scene.press("Playlist details");
        scene.settle();
        scene.ui.window_input(WindowInput::FileOver);
    }),
    ("remove-playlist", Scenario::Ready, true, FULL, |scene| {
        scene.open_item(&playlist(0));
        scene.press("More options");
        scene.settle();
        scene.press("Remove from library");
    }),
    ("elsewhere-phone", Scenario::Ready, true, FULL, |scene| {
        scene.play_elsewhere(2);
    }),
    ("lyrics-end", Scenario::Ready, false, SMALL, |scene| {
        scene.show_lyrics(0);
        scene.window.global::<Lyrics>().set_open(true);
        scene.settle();
        scene.wheel(LogicalPosition::new(400.0, 300.0), -9_000.0);
    }),
    ("no-pictures", Scenario::NoPictures, true, FULL, |_| {}),
    (
        "no-pictures-light",
        Scenario::NoPictures,
        false,
        FULL,
        |scene| {
            scene.open(Page::Playlists);
        },
    ),
    (
        "no-pictures-page",
        Scenario::NoPictures,
        true,
        FULL,
        |scene| {
            scene.open_item(&playlist(3));
        },
    ),
    ("lyrics-plain", Scenario::Ready, true, FULL, |scene| {
        scene.show_lyrics(5);
        scene.window.global::<Lyrics>().set_open(true);
    }),
    ("lyrics-none", Scenario::Ready, false, SMALL, |scene| {
        scene.show_lyrics(7);
        scene.window.global::<Lyrics>().set_open(true);
    }),
    ("lyrics-scrolled", Scenario::Ready, true, SMALL, |scene| {
        scene.show_lyrics(0);
        scene.window.global::<Lyrics>().set_open(true);
        scene.settle();
        scene.wheel(LogicalPosition::new(400.0, 300.0), 200.0);
    }),
    (
        "lyrics-instrumental",
        Scenario::Ready,
        false,
        FULL,
        |scene| {
            scene.show_lyrics(6);
        },
    ),
    ("narrow-columns", Scenario::Ready, true, FULL, |scene| {
        scene.set_columns(216.0, 240.0);
    }),
    ("settings-end", Scenario::Ready, true, SMALL, |scene| {
        scene.open(Page::Settings);
        scene.settle();
        scene.wheel(LogicalPosition::new(400.0, 300.0), -2_000.0);
    }),
    ("playlist-unknown", Scenario::Ready, true, FULL, |scene| {
        scene.open_unanswered("spotify:playlist:p900");
    }),
    ("artist-opening", Scenario::Ready, true, FULL, |scene| {
        scene.open_unanswered(&artist(1).uri);
    }),
    ("album-opening", Scenario::Ready, true, FULL, |scene| {
        scene.open_unanswered(&album(5).uri);
    }),
    ("playlist-wide", Scenario::Ready, true, FULL, |scene| {
        scene.open_item(&playlist(5));
    }),
    ("playlist-tall", Scenario::Ready, false, FULL, |scene| {
        scene.open_item(&playlist(6));
    }),
    ("profile-initial", Scenario::Ready, true, FULL, |scene| {
        scene.ui.event(Event::Profile(Ok(Profile {
            id: "robin".into(),
            name: "Robin".into(),
            image_url: None,
        })));
    }),
    ("paused", Scenario::Ready, true, FULL, |scene| {
        scene.pause();
        // Leaves time for the ears to fold.
        scene.settle();
        scene.settle();
    }),
    ("library-end", Scenario::Ready, true, FULL, |scene| {
        let row = scene.find(|label| label.starts_with("Liked songs"));
        for _ in 0..20 {
            scene
                .window
                .window()
                .dispatch_event(WindowEvent::PointerScrolled {
                    position: row,
                    delta_x: 0.0,
                    delta_y: -1_000.0,
                });
            scene.draw();
        }
    }),
    ("order-menu", Scenario::Ready, true, FULL, |scene| {
        scene.open_item(&playlist(0));
        scene.press("Order: Playlist order");
    }),
    ("details", Scenario::Ready, true, FULL, |scene| {
        scene.open_item(&playlist(0));
        scene.press("Playlist details");
    }),
    ("add-songs", Scenario::Ready, true, FULL, |scene| {
        scene.open_item(&playlist(0));
        scene.press("Add songs");
        scene.settle();
        scene.window.global::<Dialogs>().invoke_search("i".into());
    }),
    ("search-nothing", Scenario::Ready, true, FULL, |scene| {
        scene.search("zzz");
    }),
    ("search-artist", Scenario::Ready, false, FULL, |scene| {
        scene.search("the quiet kettles");
    }),
    ("library-search", Scenario::Ready, true, FULL, |scene| {
        scene.press("Search your library");
        scene.window.global::<Library>().invoke_search("low".into());
    }),
    ("profile-menu", Scenario::Ready, true, FULL, |scene| {
        scene.press("Your profile");
    }),
    ("devices", Scenario::Ready, true, FULL, |scene| {
        scene.press("Connect to a device");
    }),
    ("about", Scenario::Ready, true, FULL, |scene| {
        scene.open(Page::About);
    }),
    ("settings", Scenario::Ready, false, FULL, |scene| {
        scene.open(Page::Settings);
    }),
    ("licences", Scenario::Ready, true, FULL, |scene| {
        scene.open(Page::About);
        scene.press("Open-source licences");
    }),
    ("error", Scenario::Error, true, FULL, |scene| {
        scene.click(scene.find(|label| label.starts_with("Notifications")));
    }),
];

const PAIRING_NAME: &str = "Spowify (DESKTOP)";

fn pairing() -> SoloistStatus {
    SoloistStatus::NeedsPairing {
        device_name: PAIRING_NAME.into(),
    }
}

fn failure(message: &str) -> AppError {
    AppError::new(ErrorKind::Internal, message)
}

/// Every step and state of the setup. Each scene starts at the welcome.
const SETUP: [(&str, Arrange); 24] = [
    ("welcome", |_| {}),
    ("app", |scene| scene.press("Get started")),
    ("app-wrong", |scene| {
        scene.press("Get started");
        scene.type_client_id("https://developer.spotify.com/dashboard");
    }),
    ("app-ready", |scene| {
        scene.press("Get started");
        scene.type_client_id("0123456789abcdef0123456789abcdef");
        scene.press("Copy");
    }),
    ("sign-in", |scene| {
        scene.status(false, SoloistStatus::NotInstalled);
        scene.press("Get started");
    }),
    ("sign-in-waiting", |scene| scene.start_sign_in()),
    ("sign-in-error", |scene| {
        scene.start_sign_in();
        let error = failure(
            "Couldn't start sign-in because port 8989 is in use by another program. Close it, then \
             try again.",
        );
        scene.ui.event(Event::SignInEnded(Err(error)));
    }),
    ("sign-in-checking", |scene| scene.finish_sign_in()),
    ("free-account", |scene| {
        scene.finish_sign_in();
        scene
            .ui
            .event(Event::Account(Some(AccountProblem::NoPremium)));
    }),
    ("refused-account", |scene| {
        scene.finish_sign_in();
        scene
            .ui
            .event(Event::Account(Some(AccountProblem::Refused)));
    }),
    ("extras", |scene| scene.open_extras()),
    ("extras-waiting", |scene| {
        scene.open_extras();
        scene.press("Continue");
    }),
    ("extras-error", |scene| {
        scene.open_extras();
        scene.press("Continue");
        let error = failure("Couldn't reach Spotify.");
        scene.ui.event(Event::ExtrasEnded(Err(error)));
    }),
    ("extras-alone", |scene| {
        scene.ui.apply_extras_choice(Some(ExtrasChoice::NotAsked));
        scene.status(true, pairing());
        // The scene reports being signed out first, so the step is counted.
        scene.window.global::<Setup>().set_step_number(0);
    }),
    ("player", |scene| {
        scene.status(true, SoloistStatus::NotInstalled)
    }),
    ("player-downloading", |scene| {
        scene.status(true, SoloistStatus::NotInstalled);
        scene.status(
            true,
            SoloistStatus::Installing {
                received_bytes: 12 << 20,
                total_bytes: Some(31 << 20),
            },
        );
    }),
    ("player-key", |scene| {
        scene.status(true, SoloistStatus::NeedsKey)
    }),
    ("player-error", |scene| {
        scene.status(true, SoloistStatus::NotInstalled);
        let error = failure("Could not download Soloist. Check your connection and try again.");
        scene
            .ui
            .event(Event::SetupEnded(SetupAction::Install, Err(error)));
    }),
    ("pairing-starting", |scene| {
        scene.status(true, SoloistStatus::NeedsKey);
        scene.ui.event(Event::SetupEnded(SetupAction::Key, Ok(())));
        scene.status(true, SoloistStatus::Starting);
    }),
    ("pairing", |scene| scene.status(true, pairing())),
    ("pairing-help", |scene| {
        scene.status(true, pairing());
        scene.window.global::<Setup>().set_pairing_stuck(true);
    }),
    ("pairing-failed", |scene| {
        scene.status(true, pairing());
        let message = "Soloist keeps stopping. Restart the player, or enter the key again.";
        scene.status(
            true,
            SoloistStatus::Failed {
                message: message.into(),
            },
        );
    }),
    ("done", |scene| {
        scene.status(true, pairing());
        scene.status(
            true,
            SoloistStatus::Ready {
                device_name: PAIRING_NAME.into(),
            },
        );
    }),
    ("key-again", |scene| {
        scene.status(true, pairing());
        scene.window.global::<Setup>().invoke_edit_key();
    }),
];

fn shots() -> Vec<Shot> {
    let mut shots = Vec::new();
    for (theme, dark) in [("dark", true), ("light", false)] {
        for (size_name, size) in [("", FULL), ("-small", SMALL)] {
            shots.extend(EVERYWHERE.map(|(name, arrange)| Shot {
                name: format!("{name}-{theme}{size_name}"),
                scenario: Scenario::Ready,
                dark,
                size,
                arrange,
            }));
        }
    }
    for (theme, dark) in [("dark", true), ("light", false)] {
        for (size_name, size) in [("", FULL), ("-small", SMALL)] {
            shots.extend(SETUP.map(|(name, arrange)| Shot {
                name: format!("setup-{name}-{theme}{size_name}"),
                scenario: Scenario::Setup,
                dark,
                size,
                arrange,
            }));
        }
    }
    shots.extend(ONCE.map(|(name, scenario, dark, size, arrange)| Shot {
        name: name.to_owned(),
        scenario,
        dark,
        size,
        arrange,
    }));
    shots
}

/// Returns how many pixels a snapshot draws for each logical one, from `SPOWIFY_SNAPSHOT_SCALE`.
fn snapshot_scale() -> f32 {
    let set = std::env::var("SPOWIFY_SNAPSHOT_SCALE").ok();
    set.and_then(|scale| scale.parse().ok()).unwrap_or(1.0)
}

fn shoot(shot: &Shot, screen: &MinimalSoftwareWindow, folder: &Path) {
    let mut scene = Scene::new(shot.scenario);
    let scale = snapshot_scale();
    screen.dispatch_event(WindowEvent::ScaleFactorChanged {
        scale_factor: scale,
    });
    screen.set_size(slint::PhysicalSize::new(
        (shot.size.width * scale) as u32,
        (shot.size.height * scale) as u32,
    ));
    scene.window.invoke_force_scheme(shot.dark);
    scene.window.show().expect("shows");
    scene.start();
    scene.settle();
    (shot.arrange)(&mut scene);
    scene.settle();
    let picture = scene.draw();
    picture
        .save(folder.join(format!("native-{}.png", shot.name)))
        .expect("saves");
    scene.window.hide().expect("hides");
}

#[test]
#[ignore = "writes screenshots into SPOWIFY_SNAPSHOTS"]
fn save_movements() {
    let folder = PathBuf::from(std::env::var_os("SPOWIFY_SNAPSHOTS").expect("a folder"));
    std::fs::create_dir_all(&folder).expect("creates the folder");
    let screen = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    let start = Instant::now();
    let stopped = Rc::new(Cell::new(None));
    slint::platform::set_platform(Box::new(Headless {
        screen: Rc::clone(&screen),
        clock: Clock::Stoppable(start, Rc::clone(&stopped)),
    }))
    .expect("first platform on this thread");
    for (theme, dark, size) in [("dark", true, FULL), ("light-small", false, SMALL)] {
        for shot in &HALFWAY {
            let mut scene = Scene::new(Scenario::Ready);
            screen.set_size(size);
            scene.window.invoke_force_scheme(dark);
            scene.window.show().expect("shows");
            scene.start();
            scene.settle();
            (shot.prepare)(&mut scene);
            scene.settle();
            let began = start.elapsed();
            stopped.set(Some(began));
            scene.draw();
            (shot.act)(&mut scene);
            for ms in (0..=shot.after_ms).step_by(10) {
                stopped.set(Some(began + Duration::from_millis(ms)));
                scene.draw();
            }
            let path = folder.join(format!("native-moving-{}-{theme}.png", shot.name));
            scene.draw().save(path).expect("saves");
            scene.window.hide().expect("hides");
            stopped.set(None);
        }
    }
}

/// Draws on several threads, because Slint keeps one platform per thread.
#[test]
#[ignore = "writes screenshots into SPOWIFY_SNAPSHOTS"]
fn save_snapshots() {
    let folder = PathBuf::from(std::env::var_os("SPOWIFY_SNAPSHOTS").expect("a folder"));
    std::fs::create_dir_all(&folder).expect("creates the folder");
    let filter = std::env::var("SPOWIFY_SNAPSHOT_FILTER").unwrap_or_default();
    let mut shots = shots();
    shots.retain(|shot| filter.split(',').any(|word| shot.name.contains(word)));
    assert!(!shots.is_empty(), "no snapshot matches {filter:?}");

    let started = Instant::now();
    let next = AtomicUsize::new(0);
    let threads = thread::available_parallelism().map_or(1, NonZero::get);
    thread::scope(|scope| {
        for _ in 0..threads.min(shots.len()) {
            scope.spawn(|| {
                let screen = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
                slint::platform::set_platform(Box::new(Headless {
                    screen: screen.clone(),
                    clock: Clock::Real(Instant::now()),
                }))
                .expect("first platform on this thread");
                while let Some(shot) = shots.get(next.fetch_add(1, Ordering::Relaxed)) {
                    shoot(shot, &screen, &folder);
                }
            });
        }
    });
    println!("{} pictures in {:?}", shots.len(), started.elapsed());
}

#[test]
fn nothing_is_redrawn_once_the_ears_have_folded() {
    let screen = MinimalSoftwareWindow::new(RepaintBufferType::ReusedBuffer);
    let time = Rc::new(Cell::new(Duration::ZERO));
    slint::platform::set_platform(Box::new(Headless {
        screen: screen.clone(),
        clock: Clock::Set(Rc::clone(&time)),
    }))
    .expect("first platform on this thread");
    let mut scene = Scene::new(Scenario::Ready);
    screen.set_size(SMALL);
    scene.window.show().expect("shows");
    scene.start();

    let width = SMALL.width as usize;
    let mut pixels = vec![Rgb8Pixel::default(); width * SMALL.height as usize];
    let mut redraws_after = |ms| {
        time.set(time.get() + Duration::from_millis(ms));
        slint::platform::update_timers_and_animations();
        screen.draw_if_needed(|renderer| {
            renderer.render(&mut pixels, width);
        })
    };
    // Draws the raised ears and lets every other timer finish.
    for _ in 0..10 {
        redraws_after(200);
    }

    scene.pause();
    assert!(redraws_after(0));
    assert!(redraws_after(100));
    assert!(redraws_after(300));
    redraws_after(200);
    redraws_after(100);
    assert!(!redraws_after(100));
    assert!(!redraws_after(5_000));
}

#[test]
#[ignore = "measures how long resizing takes"]
fn time_resizing() {
    let screen = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    let platform = Headless {
        screen: Rc::clone(&screen),
        clock: Clock::Real(Instant::now()),
    };
    slint::platform::set_platform(Box::new(platform)).expect("platform");
    let mut scene = Scene::new(Scenario::Ready);
    screen.set_size(slint::PhysicalSize::new(1440, 900));
    scene.window.show().expect("shown");
    scene.start();
    scene.settle();
    for page in [Page::Home, Page::Songs] {
        if page == Page::Songs {
            scene.open_item(&playlist(0));
        }
        let mut times = Vec::new();
        for step in 0..40 {
            let started = Instant::now();
            screen.set_size(slint::PhysicalSize::new(1440 - step * 8, 900 - step * 4));
            slint::platform::update_timers_and_animations();
            scene.draw();
            times.push(started.elapsed());
        }
        times.sort();
        println!("{page:?}: median {:?}, slowest {:?}", times[20], times[39]);
    }
}

/// The number of songs on show whose cover hasn't arrived.
fn missing_covers(scene: &Scene) -> usize {
    let rows = scene.window.global::<Songs>().get_rows();
    let scroll = scene.window.global::<Songs>().get_scroll();
    // The height of the header on this size of window.
    let first = ((-scroll - 330.0) / 53.0).max(0.0) as usize;
    (first..(first + 11).min(rows.row_count()))
        .filter_map(|index| rows.row_data(index))
        .filter(|row| row.cover.size().width == 0)
        .count()
}

#[test]
#[ignore = "measures how long covers take to appear"]
fn time_covers() {
    let screen = MinimalSoftwareWindow::new(RepaintBufferType::ReusedBuffer);
    let platform = Headless {
        screen: Rc::clone(&screen),
        clock: Clock::Real(Instant::now()),
    };
    slint::platform::set_platform(Box::new(platform)).expect("platform");
    let mut scene = Scene::with_covers(Scenario::Ready, SlowCovers);
    screen.set_size(FULL);
    let mut painter = Painter::new(&screen, FULL);
    scene.window.show().expect("shown");
    scene.start();
    scene.settle();
    let many = (0..1_100 - 81).map(|n| track_row(300 + n).track.uri);
    let add = crate::backend::Command::AddToPlaylist {
        playlist: playlist(23).id,
        uris: many.collect(),
    };
    scene
        .runtime
        .block_on(scene.mock.run(add))
        .expect("adds songs");

    let started = Instant::now();
    scene
        .window
        .global::<Nav>()
        .invoke_open_item((&playlist(23).uri).into());
    loop {
        scene.answer();
        painter.paint();
        let shown = scene.window.global::<Songs>().get_rows().row_count() > 0;
        if shown && missing_covers(&scene) == 0 {
            break;
        }
        thread::sleep(Duration::from_millis(4));
    }
    println!("First screen of covers: {:.0?}", started.elapsed());
    thread::sleep(Duration::from_millis(600));

    let page = LogicalPosition::new(700.0, 600.0);
    for (what, step) in [("steady", 10.0_f32), ("quick", 40.0)] {
        let (mut frames, mut blank, mut rows_ended) = (0, 0, 0);
        for _ in 0..250 {
            let started = Instant::now();
            scene
                .window
                .window()
                .dispatch_event(WindowEvent::PointerScrolled {
                    position: page,
                    delta_x: 0.0,
                    delta_y: -step,
                });
            scene.answer();
            painter.paint();
            let missing = missing_covers(&scene);
            frames += usize::from(missing > 0);
            blank += missing;
            let songs = scene.window.global::<Songs>();
            let end = 330.0 + songs.get_rows().row_count() as f32 * 53.0;
            rows_ended += usize::from(end < 760.0 - songs.get_scroll());
            thread::sleep(Duration::from_millis(16).saturating_sub(started.elapsed()));
        }
        println!(
            "{what} scroll: {frames} of 250 frames had a blank cover, {blank} blank rows in all, \
             {rows_ended} frames reached the end of the loaded songs"
        );
    }
}

/// Only repaints what changed, like the real window.
struct Painter {
    screen: Rc<MinimalSoftwareWindow>,
    pixels: Vec<Rgb8Pixel>,
    width: usize,
}

impl Painter {
    fn new(screen: &Rc<MinimalSoftwareWindow>, size: LogicalSize) -> Self {
        let width = size.width as usize;
        Self {
            screen: Rc::clone(screen),
            pixels: vec![Rgb8Pixel::default(); width * size.height as usize],
            width,
        }
    }

    fn paint(&mut self) {
        slint::platform::update_timers_and_animations();
        self.screen.draw_if_needed(|renderer| {
            renderer.render(&mut self.pixels, self.width);
        });
    }
}

#[test]
#[ignore = "measures how long the setup's backdrop takes"]
fn time_backdrop() {
    let screen = MinimalSoftwareWindow::new(RepaintBufferType::ReusedBuffer);
    let platform = Headless {
        screen: Rc::clone(&screen),
        clock: Clock::Real(Instant::now()),
    };
    slint::platform::set_platform(Box::new(platform)).expect("platform");
    let mut scene = Scene::new(Scenario::Setup);
    screen.set_size(FULL);
    let mut painter = Painter::new(&screen, FULL);
    scene.window.show().expect("shown");
    scene.start();
    scene.settle();

    let (mut drawn, mut painted) = (Vec::new(), Vec::new());
    for _ in 0..100 {
        let started = Instant::now();
        scene.window.global::<Setup>().invoke_drift(0.04);
        drawn.push(started.elapsed());
        let started = Instant::now();
        painter.paint();
        painted.push(started.elapsed());
    }
    report("Drawing the colours", drawn);
    report("Repainting the window", painted);
}

fn report(what: &str, mut times: Vec<Duration>) {
    times.sort();
    let limit = Duration::from_millis(16);
    let slow = times.iter().filter(|time| **time > limit).count();
    println!(
        "{what}: median {:.1?}, slowest {:.1?}, {slow} of {} frames over 16 ms",
        times[times.len() / 2],
        times[times.len() - 1],
        times.len()
    );
}

impl Scene {
    /// Turns the wheel over a place until `steps` frames are drawn, and returns their times.
    fn scroll(
        &mut self,
        painter: &mut Painter,
        position: LogicalPosition,
        steps: u32,
        delta_y: f32,
    ) -> Vec<Duration> {
        let mut times = Vec::new();
        for _ in 0..steps {
            let started = Instant::now();
            self.window
                .window()
                .dispatch_event(WindowEvent::PointerScrolled {
                    position,
                    delta_x: 0.0,
                    delta_y,
                });
            while let Ok(cover) = self.covers.try_recv() {
                self.ui.event(cover);
            }
            painter.paint();
            times.push(started.elapsed());
            // Leaves time for covers to load, as a real display would.
            thread::sleep(Duration::from_millis(8).saturating_sub(started.elapsed()));
        }
        times
    }
}

#[test]
#[ignore = "measures how long scrolling takes"]
fn time_scrolling() {
    let screen = MinimalSoftwareWindow::new(RepaintBufferType::ReusedBuffer);
    let platform = Headless {
        screen: Rc::clone(&screen),
        clock: Clock::Real(Instant::now()),
    };
    slint::platform::set_platform(Box::new(platform)).expect("platform");
    let mut scene = Scene::new(Scenario::Ready);
    screen.set_size(FULL);
    let mut painter = Painter::new(&screen, FULL);
    scene.window.show().expect("shown");
    scene.start();
    scene.settle();
    painter.paint();

    let (page, library) = (
        LogicalPosition::new(700.0, 600.0),
        LogicalPosition::new(100.0, 400.0),
    );
    report("Library", scene.scroll(&mut painter, library, 100, -20.0));
    report("Home", scene.scroll(&mut painter, page, 60, -10.0));

    let extra = (200..209).map(|n| track_row(n).track.uri).collect();
    let add = crate::backend::Command::AddToPlaylist {
        playlist: playlist(23).id,
        uris: extra,
    };
    scene
        .runtime
        .block_on(scene.mock.run(add))
        .expect("adds songs");
    scene.open_item(&playlist(23));
    painter.paint();
    // Loads the rest of the songs before measuring.
    scene.window.global::<Songs>().invoke_need_more();
    scene.settle();
    painter.paint();
    let songs = scene.window.global::<Songs>().get_rows();
    assert_eq!(songs.row_count(), 90);
    let arriving = scene.scroll(&mut painter, page, 200, -21.0);
    report("90 songs, covers arriving", arriving);
    scene.settle();
    let back = scene.scroll(&mut painter, page, 200, 21.0);
    report("90 songs, covers loaded", back);

    scene.search("e");
    painter.paint();
    report("Search", scene.scroll(&mut painter, page, 60, -10.0));
}

#[test]
#[ignore = "measures what the setup's waiting dots cost"]
fn time_waiting() {
    let screen = MinimalSoftwareWindow::new(RepaintBufferType::ReusedBuffer);
    let platform = Headless {
        screen: Rc::clone(&screen),
        clock: Clock::Real(Instant::now()),
    };
    slint::platform::set_platform(Box::new(platform)).expect("platform");
    let mut scene = Scene::new(Scenario::Setup);
    screen.set_size(FULL);
    let mut painter = Painter::new(&screen, FULL);
    scene.window.show().expect("shown");
    scene.start();
    scene.status(true, pairing());
    scene.settle();
    for active in [false, true] {
        scene.window.global::<crate::Frame>().set_active(active);
        scene.settle();
        painter.paint();
        let mut busy = Duration::ZERO;
        let mut frames = 0;
        let began = Instant::now();
        while began.elapsed() < Duration::from_secs(8) {
            let started = Instant::now();
            slint::platform::update_timers_and_animations();
            if screen.draw_if_needed(|renderer| {
                renderer.render(&mut painter.pixels, painter.width);
            }) {
                frames += 1;
            }
            busy += started.elapsed();
            thread::sleep(Duration::from_millis(5));
        }
        let share = busy.as_secs_f64() / began.elapsed().as_secs_f64() * 100.0;
        println!("Waiting, window active {active}: {frames} frames, {share:.2} % of one core");
    }
}

#[test]
#[ignore = "measures how smoothly things move"]
fn time_movements() {
    let screen = MinimalSoftwareWindow::new(RepaintBufferType::ReusedBuffer);
    let platform = Headless {
        screen: Rc::clone(&screen),
        clock: Clock::Real(Instant::now()),
    };
    slint::platform::set_platform(Box::new(platform)).expect("platform");
    let mut scene = Scene::new(Scenario::Ready);
    screen.set_size(FULL);
    let mut painter = Painter::new(&screen, FULL);
    scene.window.show().expect("shown");
    scene.start();
    scene.settle();
    for page in [Page::Home, Page::Songs] {
        if page == Page::Songs {
            scene.open_item(&playlist(0));
        }
        for side in [Side::Closed, Side::NowPlaying] {
            painter.paint();
            scene.window.global::<Nav>().set_side(side);
            let mut times = Vec::new();
            let began = Instant::now();
            while began.elapsed() < Duration::from_millis(220) {
                let started = Instant::now();
                painter.paint();
                times.push(started.elapsed());
                thread::sleep(Duration::from_millis(16).saturating_sub(started.elapsed()));
            }
            report(&format!("{page:?}, panel to {side:?}"), times);
            scene.settle();
        }
    }

    for active in [false, true] {
        scene.window.global::<crate::Frame>().set_active(active);
        scene.settle();
        let mut busy = Duration::ZERO;
        let began = Instant::now();
        while began.elapsed() < Duration::from_secs(5) {
            let started = Instant::now();
            painter.paint();
            busy += started.elapsed();
            thread::sleep(Duration::from_millis(5));
        }
        let share = busy.as_secs_f64() / began.elapsed().as_secs_f64() * 100.0;
        println!("Playing, window active {active}: {share:.2} % of one core");
    }
}
