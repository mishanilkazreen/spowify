//! Draws the interface into memory with invented data and saves pictures of it,
//! so that looks can be checked without opening a window:
//! `UNDERTONE_SNAPSHOTS=<folder> cargo test -p undertone-native -- --ignored`

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use i_slint_backend_testing::ElementHandle;
use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Platform, WindowAdapter};
use slint::{ComponentHandle, LogicalSize, PlatformError};
use tokio::runtime::Runtime;
use tokio::sync::mpsc::{self, UnboundedReceiver};

use crate::backend::Backend;
use crate::controller::{self, Event, Request};
use crate::covers::Loader;
use crate::mock::{self, Mock, Scenario};
use crate::ui::Ui;
use crate::{AppWindow, Nav, Side, Tab};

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
            move |key, pixels| {
                let _ = deliver.send(Event::Cover { key, pixels });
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

    /// Answers requests and delivers covers until the interface stops asking.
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
        scene
            .draw()
            .save(folder.join(format!("native-{name}.png")))
            .expect("saves");
        scene.window.hide().expect("hides");
    };
    let full = (1280.0, 820.0);
    let nothing = |_: &mut Scene| {};

    shoot("songs-dark", Scenario::Ready, true, full, &nothing);
    shoot("songs-light", Scenario::Ready, false, full, &nothing);
    shoot("min-size", Scenario::Ready, true, (860.0, 560.0), &nothing);
    shoot("queue", Scenario::Ready, true, full, &|scene| {
        scene.window.global::<Nav>().set_side(Side::ComingUp);
    });
    shoot("devices", Scenario::Ready, true, full, &|scene| {
        scene.press("Devices");
    });
    shoot("setup", Scenario::Setup, true, full, &nothing);
    shoot("about", Scenario::Ready, true, full, &|scene| {
        scene.window.global::<Nav>().set_tab(Tab::About);
    });
    shoot("error", Scenario::Error, true, full, &nothing);
}
