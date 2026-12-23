//! Saves pictures of the interface with made-up data, without opening a window:
//! `SPOWIFY_SNAPSHOTS=<folder> cargo test -p spowify-native -- --ignored`
//!
//! `SPOWIFY_SNAPSHOT_FILTER=album,small` only draws those whose name contains one of the words.

use std::cell::Cell;
use std::num::NonZero;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use i_slint_backend_testing::{ElementHandle, ElementQuery};
use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Platform, PointerEventButton, WindowAdapter, WindowEvent};
use slint::{ComponentHandle, LogicalPosition, LogicalSize, PlatformError, Rgb8Pixel};
use spowify_core::model::{PlaybackStatus, PlayerState};
use spowify_core::spotify::{Card, Profile};
use tokio::runtime::Runtime;
use tokio::sync::mpsc::{self, UnboundedReceiver};

use crate::backend::Backend;
use crate::controller::{self, Event, Request};
use crate::covers::Loader;
use crate::mock::{self, Mock, Scenario, album, artist, playlist, track_row};
use crate::ui::Ui;
use crate::{AppWindow, Burrow, Dialogs, Library, Nav, Page, Search, Side};

/// Together these are longer than the pauses before covers reload and searches start.
const QUIET_ROUNDS: u32 = 8;
const ROUND: Duration = Duration::from_millis(50);

struct Headless {
    screen: Rc<MinimalSoftwareWindow>,
    clock: Clock,
}

/// The time that animations and timers see.
enum Clock {
    Real(Instant),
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

impl Scene {
    fn new(scenario: Scenario) -> Self {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .expect("runtime");
        let (deliver, covers) = mpsc::unbounded_channel();
        let loader = Loader::start(
            runtime.handle(),
            Arc::new(mock::Covers),
            move |key, picture| {
                let _ = deliver.send(Event::Cover { key, picture });
            },
        );
        let window = AppWindow::new().expect("window");
        let (sender, requests) = mpsc::unbounded_channel();
        let ui = Ui::new(&window, sender, loader);
        let mock = Mock::new(scenario);
        Self {
            window,
            ui,
            mock,
            requests,
            covers,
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
        let start = format!("{} by ", track_row(song).track.name);
        let row = self.find(move |label| label.starts_with(&start));
        let tab = self.find(|label| label.starts_with("Burrow, "));
        let window = self.window.window();
        window.dispatch_event(WindowEvent::PointerPressed {
            position: row,
            button: PointerEventButton::Left,
        });
        for position in [LogicalPosition::new(row.x - 40.0, row.y), tab] {
            window.dispatch_event(WindowEvent::PointerMoved { position });
        }
    }

    /// Returns the centre of the first element whose label matches.
    fn find(&self, matches: impl Fn(&str) -> bool + 'static) -> LogicalPosition {
        let element = ElementQuery::from_root(&self.window)
            .match_predicate(move |element| {
                element
                    .accessible_label()
                    .is_some_and(|label| matches(&label))
            })
            .find_first()
            .expect("an element with that label");
        let (at, size) = (element.absolute_position(), element.size());
        LogicalPosition::new(at.x + size.width / 2.0, at.y + size.height / 2.0)
    }

    fn search(&mut self, text: &str) {
        self.window.global::<Search>().invoke_accepted(text.into());
        self.settle();
    }

    fn press(&self, label: &str) {
        ElementHandle::find_by_accessible_label(&self.window, label)
            .next()
            .unwrap_or_else(|| panic!("nothing is labelled {label:?}"))
            .invoke_accessible_default_action();
    }
}

type Arrange = fn(&mut Scene);

/// A picture to draw. `arrange` prepares the screen after everything has loaded.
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
const EVERYWHERE: [(&str, Arrange); 17] = [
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
        let close = scene.find(|label| label == "Close Kitchen Sunday");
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
];

/// Screens that are drawn once: the name, scenario, theme and size.
type Screen = (&'static str, Scenario, bool, LogicalSize, Arrange);

const ONCE: [Screen; 22] = [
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
        scene.press("Name and details");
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
        scene.press("Devices");
    }),
    ("about", Scenario::Ready, true, FULL, |scene| {
        scene.open(Page::About);
    }),
    ("setup", Scenario::Setup, true, FULL, |_| {}),
    ("setup-small", Scenario::Setup, true, SMALL, |_| {}),
    ("settings", Scenario::Ready, false, FULL, |scene| {
        scene.open(Page::Settings);
    }),
    ("signed-out", Scenario::Setup, true, FULL, |scene| {
        scene.open(Page::Home);
    }),
    ("error", Scenario::Error, true, FULL, |scene| {
        scene.press("Notifications, 1 new");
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
    shots.extend(ONCE.map(|(name, scenario, dark, size, arrange)| Shot {
        name: name.to_owned(),
        scenario,
        dark,
        size,
        arrange,
    }));
    shots
}

fn shoot(shot: &Shot, screen: &MinimalSoftwareWindow, folder: &Path) {
    let mut scene = Scene::new(shot.scenario);
    screen.set_size(shot.size);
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

/// Draws on several threads at once. Slint keeps one platform per thread.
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
