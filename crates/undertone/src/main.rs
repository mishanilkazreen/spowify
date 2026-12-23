//! Undertone's native interface: Slint on the main thread, everything else on tokio.

// No console window behind the app in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod backend;
mod controller;
mod covers;
mod format;
mod library;
#[cfg(any(debug_assertions, feature = "mock", test))]
mod mock;
mod models;
mod single;
#[cfg(test)]
mod snapshots;
mod ui;
#[cfg(test)]
mod ui_tests;

use std::error::Error;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use slint::winit_030::WinitWindowAccessor;
use tokio::runtime::Runtime;
use tokio::sync::mpsc;
use tracing_subscriber::EnvFilter;
use undertone_core::App;
use undertone_core::instance::PLAYER_LOCK;
use undertone_core::paths::Paths;
use undertone_core::player::Soloist;

use crate::backend::{Backend, Live};
use crate::controller::{Event, Request};
use crate::covers::{Fetch, Https, Loader};
use crate::ui::Ui;

slint::include_modules!();

/// Closing the app waits this long for Soloist before killing it.
const SHUTDOWN_LIMIT: Duration = Duration::from_secs(5);

fn main() -> Result<(), Box<dyn Error>> {
    let filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| "undertone_native=info,undertone_core=info".into());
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
    let window = AppWindow::new()?;
    show_on_second_start(&primary, &window)?;
    quit_on_signal(runtime)?;

    let app = match runtime.block_on(App::start(&paths)) {
        Ok(app) => app,
        Err(error) => {
            window.global::<Notice>().set_error((&error.message).into());
            window.run()?;
            return Err(error.into());
        }
    };
    // Dropped when this function returns, however it does.
    let _soloist = StopSoloist(app.player.clone());
    stop_soloist_on_panic(&app.player);

    let _ui = wire(
        runtime,
        &window,
        Arc::new(Live(app)),
        Arc::new(Https::new()?),
    )?;
    window.run()?;
    Ok(())
}

#[cfg(any(debug_assertions, feature = "mock"))]
#[derive(Default)]
struct MockOptions {
    scenario: mock::Scenario,
    tab: Option<Tab>,
    dark: Option<bool>,
    queue: bool,
}

/// `None` unless `--mock` was given.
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
            "error" => options.scenario = mock::Scenario::Error,
            "--about" => options.tab = Some(Tab::About),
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
    // Its own lock, so that it can run beside the real app.
    let folder = std::env::temp_dir().join("undertone-mock");
    let Some(primary) = single::claim(&folder, "mock.lock")? else {
        return Ok(());
    };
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
    if let Some(tab) = options.tab {
        // After the first setup status, which picks a tab of its own.
        let window = window.as_weak();
        slint::Timer::single_shot(Duration::from_millis(200), move || {
            if let Some(window) = window.upgrade() {
                window.global::<Nav>().set_tab(tab);
            }
        });
    }
    window.run()?;
    Ok(())
}

/// Connects the window to the app. The returned `Ui` must live as long as the window.
fn wire<B: Backend, F: Fetch>(
    runtime: &Runtime,
    window: &AppWindow,
    backend: Arc<B>,
    fetcher: Arc<F>,
) -> Result<Rc<Ui>, slint::EventLoopError> {
    let (requests, incoming) = mpsc::unbounded_channel::<Request>();
    let (events, mut outcomes) = mpsc::unbounded_channel::<Event>();
    let covers = events.clone();
    let loader = Loader::start(runtime.handle(), fetcher, move |key, pixels| {
        // Nobody is left to tell once the window has closed.
        let _ = covers.send(Event::Cover { key, pixels });
    });
    let ui = Ui::new(window, requests, loader);

    let mut setup = backend.setup_updates();
    let mut player = backend.player_state();
    let mut queue = backend.queue_updates();
    runtime.spawn({
        let backend = Arc::clone(&backend);
        let events = events.clone();
        async move {
            // The updates only log a failure to read this, so ask once to show it.
            if let Err(error) = backend.setup_status().await {
                let _ = events.send(Event::Failed(error.message));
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
        // Fails only once the window has closed.
        let _ = window.upgrade_in_event_loop(|window| {
            window.window().with_winit_window(|window| {
                window.set_minimized(false);
                window.focus_window();
            });
        });
    })
}

/// Ctrl+C and its relatives close the window, so that shutdown runs as usual.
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

struct StopSoloist(Soloist);

impl Drop for StopSoloist {
    fn drop(&mut self) {
        self.0.shutdown_blocking(SHUTDOWN_LIMIT);
    }
}

/// Release builds abort on panic, which skips `StopSoloist`.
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
