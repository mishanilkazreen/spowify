//! Runs the app, with Slint on the main thread and the rest on tokio.

// Hides the console window in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod arranging;
mod autostart;
mod backdrop;
mod backend;
mod controller;
mod covers;
mod ears;
mod filters;
mod format;
mod frame;
mod history;
mod home;
mod library;
mod links;
mod lookahead;
mod matching;
mod media;
#[cfg(any(debug_assertions, feature = "mock", test))]
mod mock;
mod models;
mod onboarding;
mod playlist_art;
mod positions;
mod recent;
mod saved;
mod single;
#[cfg(test)]
mod snapshots;
mod theme;
mod tint;
mod ui;
#[cfg(test)]
mod ui_tests;
mod updates;

use std::error::Error;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use spowify_core::App;
use spowify_core::instance::PLAYER_LOCK;
use spowify_core::paths::Paths;
use spowify_core::player::Soloist;
use spowify_core::releases::GitHub;
use spowify_extras::Extras;
use tokio::runtime::Runtime;
use tokio::sync::mpsc;
use tracing_subscriber::EnvFilter;

use crate::backend::{Backend, Live};
use crate::controller::{Event, Request};
use crate::covers::{Fetch, Https, Loader};
use crate::ui::{Ui, connect_file_picker};

slint::include_modules!();

/// How long to wait for Soloist to stop before killing it.
const SHUTDOWN_LIMIT: Duration = Duration::from_secs(5);

fn main() -> Result<(), Box<dyn Error>> {
    let filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| "spowify=info,spowify_core=info,spowify_extras=info".into());
    tracing_subscriber::fmt().with_env_filter(filter).init();

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;
    let _context = runtime.enter();

    #[cfg(any(debug_assertions, feature = "mock"))]
    if let Some(options) = mock_options() {
        return run_mock(&runtime, options);
    }
    run_live(&runtime)
}

fn run_live(runtime: &Runtime) -> Result<(), Box<dyn Error>> {
    let paths = Paths::standard().ok_or("no home folder")?;
    let Some(primary) = single::claim(&paths.local_data_dir, PLAYER_LOCK)? else {
        return Ok(());
    };
    frame::prepare(spowify_core::saved_preferences(&paths).hardware_acceleration)?;
    let window = AppWindow::new()?;
    show_on_second_start(&primary, &window)?;
    quit_on_signal(runtime)?;

    let app = match runtime.block_on(App::start(&paths)) {
        Ok(app) => app,
        Err(error) => {
            let toast = window.global::<Toast>();
            toast.set_is_error(true);
            toast.set_text((&error.message).into());
            window.run()?;
            return Err(error.into());
        }
    };
    // Stops Soloist when this function returns, even after an error.
    let _soloist = StopSoloist(app.player.clone());
    stop_soloist_on_panic(&app.player);

    let choice = runtime.block_on(app.extras_choice());
    let extras = Extras::start(&paths, choice, app.clone())
        .inspect_err(|error| tracing::warn!(%error, "running without the extra features"))
        .ok();
    let live = Arc::new(Live::new(app, extras, GitHub::new()?));
    let _extras = StopExtras(runtime, Arc::clone(&live));

    let _ui = wire(runtime, &window, live, Arc::new(Https::new()?))?;
    window.run()?;
    Ok(())
}

#[cfg(any(debug_assertions, feature = "mock"))]
#[derive(Default)]
struct MockOptions {
    scenario: mock::Scenario,
    about: bool,
    dark: Option<bool>,
    queue: bool,
}

/// Reads the mock options. Returns `None` without `--mock`.
#[cfg(any(debug_assertions, feature = "mock"))]
fn mock_options() -> Option<MockOptions> {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    if !arguments.iter().any(|argument| argument == "--mock") {
        return None;
    }
    let mut options = MockOptions::default();
    for argument in &arguments {
        match argument.as_str() {
            "setup" => options.scenario = mock::Scenario::Setup,
            "no-pictures" => options.scenario = mock::Scenario::NoPictures,
            "error" => options.scenario = mock::Scenario::Error,
            "--about" => options.about = true,
            "--light" => options.dark = Some(false),
            "--dark" => options.dark = Some(true),
            "--queue" => options.queue = true,
            _ => {}
        }
    }
    Some(options)
}

#[cfg(any(debug_assertions, feature = "mock"))]
fn run_mock(runtime: &Runtime, options: MockOptions) -> Result<(), Box<dyn Error>> {
    // Lets the mock run beside the real app.
    let folder = std::env::temp_dir().join("spowify-mock");
    let Some(primary) = single::claim(&folder, "mock.lock")? else {
        return Ok(());
    };
    frame::prepare(false)?;
    let window = AppWindow::new()?;
    show_on_second_start(&primary, &window)?;
    quit_on_signal(runtime)?;
    if let Some(dark) = options.dark {
        window.invoke_force_scheme(dark);
    }
    if options.queue {
        window.global::<Nav>().set_side(Side::ComingUp);
    }

    let backend = Arc::new(mock::Mock::new(options.scenario));
    let _ui = wire(runtime, &window, backend, Arc::new(mock::Covers))?;
    if options.about {
        // The first setup status can open a different page.
        let window = window.as_weak();
        slint::Timer::single_shot(Duration::from_millis(200), move || {
            if let Some(window) = window.upgrade() {
                window.global::<Nav>().invoke_open(Page::About);
            }
        });
    }
    window.run()?;
    Ok(())
}

/// Connects the window to the app. Keep the returned `Ui` as long as the window.
fn wire<B: Backend, F: Fetch>(
    runtime: &Runtime,
    window: &AppWindow,
    backend: Arc<B>,
    fetcher: Arc<F>,
) -> Result<Rc<Ui>, slint::EventLoopError> {
    let (requests, incoming) = mpsc::unbounded_channel::<Request>();
    let (events, mut outcomes) = mpsc::unbounded_channel::<Event>();
    let covers = events.clone();
    let loader = Loader::start(runtime.handle(), fetcher, move |key, picture| {
        // This only fails after the window has closed.
        let _ = covers.send(Event::Cover { key, picture });
    });
    let ui = Ui::new(window, requests, loader);
    connect_file_picker(&ui, window);
    ui.apply_extras_choice(runtime.block_on(backend.extras_choice()));
    ui.apply_themes(runtime.block_on(backend.themes()));
    ui.apply_client_id(runtime.block_on(backend.client_id()));
    ui.apply_preferences(runtime.block_on(backend.preferences()));
    ui.apply_layout(runtime.block_on(backend.playlist_layout()));

    let mut setup = backend.setup_updates();
    let mut player = backend.player_state();
    let mut queue = backend.queue_updates();
    let mut update = backend.update_state();
    ui.use_media_session(media::system(window));
    ui.check_for_update_if_due(chrono::Utc::now().timestamp().unsigned_abs());
    runtime.spawn({
        let backend = Arc::clone(&backend);
        let events = events.clone();
        async move {
            // Setup updates only log errors, so ask once to show them.
            if let Err(error) = backend.setup_status().await {
                let _ = events.send(Event::Failed(error));
            }
        }
    });
    runtime.spawn(controller::serve(backend, incoming, events));

    let shown = Rc::clone(&ui);
    slint::spawn_local(async move {
        while let Some(event) = outcomes.recv().await {
            shown.event(event);
        }
    })?;
    let shown = Rc::clone(&ui);
    slint::spawn_local(async move {
        loop {
            let status = setup.borrow_and_update().clone();
            if let Some(status) = status {
                shown.setup(&status);
            }
            if setup.changed().await.is_err() {
                return;
            }
        }
    })?;
    let shown = Rc::clone(&ui);
    slint::spawn_local(async move {
        loop {
            let state = player.borrow_and_update().clone();
            shown.player(state);
            if player.changed().await.is_err() {
                return;
            }
        }
    })?;
    let shown = Rc::clone(&ui);
    slint::spawn_local(async move {
        while update.changed().await.is_ok() {
            let state = update.borrow_and_update().clone();
            shown.show_update(&state);
        }
    })?;
    let shown = Rc::clone(&ui);
    slint::spawn_local(async move {
        loop {
            let upcoming = queue.borrow_and_update().clone();
            shown.queue(upcoming);
            if queue.changed().await.is_err() {
                return;
            }
        }
    })?;
    Ok(ui)
}

fn show_on_second_start(primary: &single::Primary, window: &AppWindow) -> std::io::Result<()> {
    let window = window.as_weak();
    primary.on_second_start(move || {
        // This only fails after the window has closed.
        let _ = window.upgrade_in_event_loop(|window| frame::bring_forward(&window));
    })
}

/// Closes the window on Ctrl+C and similar signals.
fn quit_on_signal(runtime: &Runtime) -> std::io::Result<()> {
    let _context = runtime.enter();
    #[cfg(unix)]
    let signalled = {
        use tokio::signal::unix::{SignalKind, signal};
        let mut interrupt = signal(SignalKind::interrupt())?;
        let mut terminate = signal(SignalKind::terminate())?;
        let mut hangup = signal(SignalKind::hangup())?;
        async move {
            tokio::select! {
                _ = interrupt.recv() => {}
                _ = terminate.recv() => {}
                _ = hangup.recv() => {}
            }
        }
    };
    #[cfg(windows)]
    let signalled = {
        use tokio::signal::windows;
        let mut interrupt = windows::ctrl_c()?;
        let mut interrupt_break = windows::ctrl_break()?;
        let mut close = windows::ctrl_close()?;
        let mut shutdown = windows::ctrl_shutdown()?;
        async move {
            tokio::select! {
                _ = interrupt.recv() => {}
                _ = interrupt_break.recv() => {}
                _ = close.recv() => {}
                _ = shutdown.recv() => {}
            }
        }
    };
    runtime.spawn(async move {
        signalled.await;
        if let Err(error) = slint::quit_event_loop() {
            tracing::warn!(%error, "could not close the window");
        }
    });
    Ok(())
}

struct StopExtras<'a>(&'a Runtime, Arc<Live>);

impl Drop for StopExtras<'_> {
    fn drop(&mut self) {
        self.0.block_on(self.1.shutdown());
    }
}

struct StopSoloist(Soloist);

impl Drop for StopSoloist {
    fn drop(&mut self) {
        self.0.shutdown_blocking(SHUTDOWN_LIMIT);
    }
}

/// Stops Soloist on a panic, because release builds abort.
fn stop_soloist_on_panic(player: &Soloist) {
    if cfg!(panic = "abort") {
        let player = player.clone();
        let report = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            report(info);
            player.shutdown_blocking(SHUTDOWN_LIMIT);
        }));
    }
}
