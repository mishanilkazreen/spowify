//! Starts the app's core and forwards its updates to the web interface.

use std::sync::Arc;

use serde::Serialize;
use spowify_core::App;
use spowify_core::instance::{InstanceLock, PLAYER_LOCK};
use spowify_core::paths::Paths;
use spowify_core::player::Player;
use tauri::{AppHandle, Emitter, Manager};
use tokio::sync::watch;

/// Starts everything and begins sending events to the interface.
pub fn start(handle: &AppHandle) -> std::result::Result<Arc<App>, Box<dyn std::error::Error>> {
    let paths = Paths {
        config_dir: handle.path().app_config_dir()?,
        local_data_dir: handle.path().app_local_data_dir()?,
    };
    // The native app shares the Soloist folders, so only one of the two may run.
    let lock = InstanceLock::acquire(&paths.local_data_dir, PLAYER_LOCK)?
        .ok_or("Spowify is already running")?;
    handle.manage(lock);

    let app = tauri::async_runtime::block_on(async {
        let app = App::start(&paths).await?;
        forward(handle, "player://state", app.player.state());
        forward(handle, "player://queue", app.player.queue_updates());
        forward_setup(handle, app.setup_updates());
        Ok::<_, spowify_core::error::AppError>(app)
    })?;
    Ok(app)
}

fn forward<T>(handle: &AppHandle, event: &'static str, mut updates: watch::Receiver<T>)
where
    T: Clone + Serialize + Send + Sync + 'static,
{
    let handle = handle.clone();
    tauri::async_runtime::spawn(async move {
        loop {
            let value = updates.borrow_and_update().clone();
            emit(&handle, event, value);
            if updates.changed().await.is_err() {
                return;
            }
        }
    });
}

fn forward_setup<T>(handle: &AppHandle, mut updates: watch::Receiver<Option<T>>)
where
    T: Clone + Serialize + Send + Sync + 'static,
{
    let handle = handle.clone();
    tauri::async_runtime::spawn(async move {
        loop {
            let value = updates.borrow_and_update().clone();
            if let Some(status) = value {
                emit(&handle, "setup://status", status);
            }
            if updates.changed().await.is_err() {
                return;
            }
        }
    });
}

fn emit(handle: &AppHandle, event: &str, payload: impl Serialize + Clone) {
    if let Err(error) = handle.emit(event, payload) {
        tracing::warn!(%error, event, "could not reach the interface");
    }
}
