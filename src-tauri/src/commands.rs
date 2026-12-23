//! The commands listed in `src/lib/contract.ts`.

use std::sync::Arc;

use tauri::{AppHandle, State};
use tauri_plugin_opener::OpenerExt;

use crate::app::{App, SetupStatus};
use crate::error::{AppError, ErrorKind, Result};
use crate::model::{PlayerState, Queue, RepeatMode, Track};
use crate::player::Player;
use crate::spotify::{
    AlbumDetail, ArtistDetail, Card, Device, HomeFeed, Page, PlayRequest, PlaylistDetail, Profile,
    SearchResults, TrackRow,
};

type Shared<'a> = State<'a, Arc<App>>;

#[tauri::command]
pub async fn get_setup_status(app: Shared<'_>) -> Result<SetupStatus> {
    app.setup_status().await
}

#[tauri::command]
pub async fn save_client_id(app: Shared<'_>, client_id: String) -> Result<()> {
    app.save_client_id(&client_id).await
}

#[tauri::command]
pub async fn sign_in(app: Shared<'_>, handle: AppHandle) -> Result<Profile> {
    app.spotify
        .sign_in(|url| {
            handle
                .opener()
                .open_url(url, None::<&str>)
                .map_err(|_| AppError::new(ErrorKind::Internal, "Couldn't open your browser."))
        })
        .await?;
    app.setup_changed();
    app.spotify.profile().await
}

#[tauri::command]
pub async fn sign_out(app: Shared<'_>) -> Result<()> {
    app.spotify.sign_out().await?;
    app.setup_changed();
    Ok(())
}

#[tauri::command]
pub async fn install_soloist(app: Shared<'_>) -> Result<()> {
    app.install_soloist().await
}

#[tauri::command]
pub async fn save_soloist_key(app: Shared<'_>, key: String) -> Result<()> {
    app.player.save_key(key).await
}

#[tauri::command]
pub async fn restart_soloist(app: Shared<'_>) -> Result<()> {
    app.player.restart().await
}

/// Commands that only pass their arguments on.
macro_rules! forward {
    ($($name:ident($($arg:ident: $type:ty),*) -> $output:ty = |$app:ident| $body:expr;)*) => {
        $(
            #[tauri::command]
            pub async fn $name($app: Shared<'_>, $($arg: $type),*) -> Result<$output> {
                $body.await
            }
        )*
    };
}

forward! {
    get_profile() -> Profile = |app| app.spotify.profile();
    get_home() -> HomeFeed = |app| app.spotify.home();
    search(query: String) -> SearchResults = |app| app.spotify.search(&query);
    get_playlists(offset: u32) -> Page<Card> = |app| app.spotify.playlists(offset);
    get_saved_tracks(offset: u32) -> Page<TrackRow> = |app| app.spotify.saved_tracks(offset);
    get_saved_albums(offset: u32) -> Page<Card> = |app| app.spotify.saved_albums(offset);
    get_followed_artists() -> Vec<Card> = |app| app.spotify.followed_artists();
    get_album(id: String) -> AlbumDetail = |app| app.spotify.album(&id);
    get_album_tracks(id: String, offset: u32) -> Page<Track> = |app| app.spotify.album_tracks(&id, offset);
    get_artist(id: String) -> ArtistDetail = |app| app.spotify.artist(&id);
    get_artist_albums(id: String, offset: u32) -> Page<Card> = |app| app.spotify.artist_albums(&id, offset);
    get_playlist(id: String) -> PlaylistDetail = |app| app.spotify.playlist(&id);
    get_playlist_tracks(id: String, offset: u32) -> Page<TrackRow> = |app| app.spotify.playlist_tracks(&id, offset);

    check_saved(uris: Vec<String>) -> Vec<bool> = |app| app.spotify.check_saved(&uris);
    set_saved(uris: Vec<String>, saved: bool) -> () = |app| app.spotify.set_saved(&uris, saved);
    create_playlist(name: String, description: String) -> Card = |app| app.spotify.create_playlist(&name, &description);
    update_playlist(id: String, name: String, description: String) -> () = |app| app.spotify.update_playlist(&id, &name, &description);
    add_to_playlist(id: String, uris: Vec<String>) -> () = |app| app.spotify.add_to_playlist(&id, &uris);
    remove_from_playlist(id: String, uris: Vec<String>) -> () = |app| app.spotify.remove_from_playlist(&id, &uris);
    move_playlist_track(id: String, from: u32, insert_before: u32) -> () = |app| app.spotify.move_playlist_track(&id, from, insert_before);

    get_queue() -> Queue = |app| app.player.queue();
    play(request: PlayRequest) -> () = |app| app.play(&request);
    resume() -> () = |app| app.resume();
    pause() -> () = |app| app.player.pause();
    skip_next() -> () = |app| app.player.skip_next();
    skip_previous() -> () = |app| app.player.skip_previous();
    seek(position_ms: u64) -> () = |app| app.player.seek(position_ms);
    set_volume(volume: u8) -> () = |app| app.player.set_volume(volume);
    set_shuffle(enabled: bool) -> () = |app| app.player.set_shuffle(enabled);
    set_repeat(mode: RepeatMode) -> () = |app| app.player.set_repeat(mode);
    add_to_queue(uri: String) -> () = |app| app.player.add_to_queue(&uri);
    get_devices() -> Vec<Device> = |app| app.spotify.devices(Some(app.player.device_name()));
    transfer_playback(device_id: String) -> () = |app| app.spotify.transfer(&device_id);
}

#[tauri::command]
pub async fn get_player_state(app: Shared<'_>) -> Result<PlayerState> {
    let state = app.player.state().borrow().clone();
    Ok(state)
}
