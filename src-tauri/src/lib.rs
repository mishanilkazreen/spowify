mod app;
mod commands;
mod dev_env;
pub mod error;
pub mod model;
pub mod player;
mod settings;
pub mod spotify;

use std::sync::Arc;
use std::time::Duration;

use tauri::{Manager, RunEvent};
use tracing_subscriber::EnvFilter;

/// Closing the app waits this long for Soloist before killing it.
const SHUTDOWN_LIMIT: Duration = Duration::from_secs(5);

pub fn run() {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| "undertone_lib=info".into());
    tracing_subscriber::fmt().with_env_filter(filter).init();

    tauri::Builder::default()
        // Two copies would fight over one Soloist.
        .plugin(tauri_plugin_single_instance::init(|handle, _, _| {
            if let Some(window) = handle.get_webview_window("main") {
                // Bringing the window forward is a courtesy, so failure is fine.
                let _ = window.unminimize();
                let _ = window.set_focus();
            }
        }))
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            let state = app::start(app.handle())?;
            app.manage(state);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_setup_status,
            commands::save_client_id,
            commands::sign_in,
            commands::sign_out,
            commands::install_soloist,
            commands::save_soloist_key,
            commands::restart_soloist,
            commands::get_profile,
            commands::get_home,
            commands::search,
            commands::get_playlists,
            commands::get_saved_tracks,
            commands::get_saved_albums,
            commands::get_followed_artists,
            commands::get_album,
            commands::get_album_tracks,
            commands::get_artist,
            commands::get_artist_albums,
            commands::get_playlist,
            commands::get_playlist_tracks,
            commands::check_saved,
            commands::set_saved,
            commands::create_playlist,
            commands::update_playlist,
            commands::add_to_playlist,
            commands::remove_from_playlist,
            commands::move_playlist_track,
            commands::get_player_state,
            commands::get_queue,
            commands::play,
            commands::resume,
            commands::pause,
            commands::skip_next,
            commands::skip_previous,
            commands::seek,
            commands::set_volume,
            commands::set_shuffle,
            commands::set_repeat,
            commands::add_to_queue,
            commands::get_devices,
            commands::transfer_playback,
        ])
        .build(tauri::generate_context!())
        .expect("failed to start Undertone")
        .run(|handle, event| {
            if let RunEvent::Exit = event
                && let Some(state) = handle.try_state::<Arc<app::App>>()
            {
                state.player.shutdown_blocking(SHUTDOWN_LIMIT);
            }
        });
}
