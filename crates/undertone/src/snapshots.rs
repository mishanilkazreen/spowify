//! Saves pictures of the interface with made-up data, without opening a window:
//! `UNDERTONE_SNAPSHOTS=<folder> cargo test -p undertone-native -- --ignored`

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use i_slint_backend_testing::ElementHandle;
use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Platform, WindowAdapter};
use slint::{ComponentHandle, LogicalSize, PlatformError};
use tokio::runtime::Runtime;
use tokio::sync::mpsc::{self, UnboundedReceiver};

use crate::backend::Backend;
use crate::controller::{self, Event, Request};
use crate::covers::Loader;
use crate::mock::{self, Mock, Scenario, track_row};
use crate::ui::Ui;
use crate::{AppWindow, Dialogs, Library, Nav, Page, Playlists, Side};

struct Headless(Rc<MinimalSoftwareWindow>);

impl Platform for Headless {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        Ok(self.0.clone())
    }
}

struct Scene {
    window: AppWindow,
    ui: Rc<Ui>,
    mock: Mock,
    requests: UnboundedReceiver<Request>,
    covers: UnboundedReceiver<Event>,
    runtime: Runtime,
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
        }
    }

    fn start(&mut self) {
        let status = self.mock.setup_updates().borrow().clone();
        self.ui.setup(&status.expect("a status"));
        self.ui.player(self.mock.player_state().borrow().clone());
        self.ui.queue(self.mock.queue_updates().borrow().clone());
    }

    /// Answers requests and delivers covers until everything has loaded.
    fn settle(&mut self) {
        for _ in 0..5 {
            self.draw();
            while let Ok(request) = self.requests.try_recv() {
                let event = self
                    .runtime
                    .block_on(controller::handle(&self.mock, request));
                if let Some(event) = event {
                    self.ui.event(event);
                }
            }
            std::thread::sleep(Duration::from_millis(150));
            while let Ok(cover) = self.covers.try_recv() {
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

    /// Opens a playlist by its position on Home.
    fn open_playlist(&mut self, index: i32) {
        self.window.global::<Playlists>().invoke_open(index);
        self.settle();
    }

    fn press(&self, label: &str) {
        ElementHandle::find_by_accessible_label(&self.window, label)
            .next()
            .unwrap_or_else(|| panic!("nothing is labelled {label:?}"))
            .invoke_accessible_default_action();
    }
}

#[test]
#[ignore = "writes screenshots into UNDERTONE_SNAPSHOTS"]
fn save_snapshots() {
    let folder = PathBuf::from(std::env::var_os("UNDERTONE_SNAPSHOTS").expect("a folder"));
    std::fs::create_dir_all(&folder).expect("creates the folder");
    let screen = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    slint::platform::set_platform(Box::new(Headless(screen.clone()))).expect("first platform");

    let shoot = |name: &str, scenario, dark, size: (f32, f32), arrange: &dyn Fn(&mut Scene)| {
        let mut scene = Scene::new(scenario);
        screen.set_size(LogicalSize::new(size.0, size.1));
        scene.window.invoke_force_scheme(dark);
        scene.window.show().expect("shows");
        scene.start();
        scene.settle();
        arrange(&mut scene);
        scene.settle();
        let started = Instant::now();
        let picture = scene.draw();
        println!("{name}: drawn in {:?}", started.elapsed());
        picture
            .save(folder.join(format!("native-{name}.png")))
            .expect("saves");
        scene.window.hide().expect("hides");
    };
    let full = (1440.0, 900.0);
    let small = (860.0, 560.0);
    let nothing = |_: &mut Scene| {};

    for (theme, dark) in [("dark", true), ("light", false)] {
        for (size_name, size) in [("", full), ("-small", small)] {
            let shoot = |name: &str, arrange: &dyn Fn(&mut Scene)| {
                let name = format!("{name}-{theme}{size_name}");
                shoot(&name, Scenario::Ready, dark, size, arrange);
            };
            shoot("home", &nothing);
            shoot("playlist", &|scene| scene.open_playlist(0));
            shoot("playlists", &|scene| scene.open(Page::Playlists));
            shoot("liked", &|scene| {
                scene.window.global::<Library>().invoke_activate(0);
            });
            shoot("queue", &|scene| {
                scene.window.global::<Nav>().set_side(Side::ComingUp);
            });
            shoot("activity", &|scene| {
                scene.window.global::<Nav>().set_side(Side::Activity);
            });
            shoot("save-menu", &|scene| {
                scene.open_playlist(0);
                let song = track_row(1).track.name;
                scene.press(&format!("Change where {song} is saved"));
            });
            shoot("filter-menu", &|scene| scene.press("Sort and filter"));
            shoot("new-playlist", &|scene| scene.press("New playlist"));
        }
    }
    shoot("order-menu", Scenario::Ready, true, full, &|scene| {
        scene.open_playlist(0);
        scene.press("Order: Playlist order");
    });
    shoot("details", Scenario::Ready, true, full, &|scene| {
        scene.open_playlist(0);
        scene.press("Name and details");
    });
    shoot("add-songs", Scenario::Ready, true, full, &|scene| {
        scene.open_playlist(0);
        scene.press("Add songs");
        scene.settle();
        scene.window.global::<Dialogs>().invoke_search("i".into());
    });
    shoot("search-empty", Scenario::Ready, true, full, &|scene| {
        scene.window.global::<Library>().invoke_search("zzz".into());
    });
    shoot("profile-menu", Scenario::Ready, true, full, &|scene| {
        scene.press("Your profile");
    });
    shoot("devices", Scenario::Ready, true, full, &|scene| {
        scene.press("Devices");
    });
    shoot("about", Scenario::Ready, true, full, &|scene| {
        scene.open(Page::About);
    });
    for (name, size) in [("setup", full), ("setup-small", small)] {
        shoot(name, Scenario::Setup, true, size, &nothing);
    }
    shoot("settings", Scenario::Ready, false, full, &|scene| {
        scene.open(Page::Settings);
    });
    shoot("signed-out", Scenario::Setup, true, full, &|scene| {
        scene.open(Page::Home);
    });
    shoot("error", Scenario::Error, true, full, &|scene| {
        scene.press("Notifications, 1 new");
    });
}
