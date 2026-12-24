//! Loads and edits playlists.

use std::time::Duration;

use reqwest::Method;
use serde_json::{Value, json};

use crate::error::{AppError, ErrorKind, Result};

use super::views::{self, Card, Page, PlaylistDetail, TrackRow};
use super::{PlaylistCover, SpotifyClient, http, ids, internal, invalid, lock, wire};

const TRACKS_LIMIT: &str = "100";
const EDIT_BATCH: usize = 100;
/// How often to look again if a removed song still shows up.
const REMOVAL_CHECKS: u32 = 3;
const REMOVAL_WAIT: Duration = Duration::from_millis(400);
const OWNER_ONLY: &str = "Only the playlist's owner can change this.";
const ITEM_KINDS: &[&str] = &["track", "episode"];
const ITEM_TYPES: &str = "track,episode";

/// Changes to a playlist's details. `None` leaves a detail as it is.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PlaylistEdit {
    pub name: Option<String>,
    pub description: Option<String>,
    pub public: Option<bool>,
    /// Turning this on also makes the playlist private, as Spotify requires.
    pub collaborative: Option<bool>,
}

/// A playlist's details, as Spotify has them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlaylistSettings {
    pub name: String,
    /// Spotify escapes this like HTML.
    pub description: String,
    pub public: bool,
    pub collaborative: bool,
}

/// Moves neighbouring songs. Positions are [`TrackRow`] positions before the move.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlaylistMove {
    pub first: u32,
    pub count: u32,
    /// The songs go in front of this position. The playlist's length moves them to the end.
    pub insert_before: u32,
}

impl SpotifyClient {
    /// Loads a playlist and its first page of tracks.
    pub async fn playlist(&self, id: &str) -> Result<PlaylistDetail> {
        let path = format!("/playlists/{}", ids::id(id)?);
        let query = [("additional_types", ITEM_TYPES)];
        let (mut playlist, me) =
            tokio::try_join!(self.get::<wire::Playlist>(&path, &query), self.profile())?;

        self.remember_snapshot(id, playlist.snapshot_id.clone());
        let song_count = playlist.items.as_ref().and_then(|items| items.total);
        let tracks = playlist
            .items
            .take()
            .filter(|paging| paging.items.is_some())
            .map(|paging| views::positioned_page(paging, 0, views::playlist_row));
        let card = views::playlist_card(playlist, Some(&me.id))
            .ok_or_else(|| internal("Spotify sent an unexpected response."))?;
        let about = card.playlist.clone().unwrap_or_default();

        Ok(PlaylistDetail {
            editable: card.editable,
            card: Card { song_count, ..card },
            description: about.description,
            owner_name: about.owner,
            public: about.public,
            snapshot_id: about.snapshot_id,
            tracks,
        })
    }

    pub async fn playlist_tracks(&self, id: &str, offset: u32) -> Result<Page<TrackRow>> {
        let paging: wire::Paging<wire::PlaylistEntry> = self
            .get(
                &items_path(id)?,
                &[
                    ("limit", TRACKS_LIMIT),
                    ("offset", &offset.to_string()),
                    ("additional_types", ITEM_TYPES),
                ],
            )
            .await?;
        Ok(views::positioned_page(paging, offset, views::playlist_row))
    }

    /// Checks whether a playlist contains a song.
    pub async fn playlist_contains(&self, id: &str, uri: &str) -> Result<bool> {
        ids::uri(uri, ITEM_KINDS)?;
        let mut offset = 0;
        loop {
            let page = self.playlist_tracks(id, offset).await?;
            if page.items.iter().any(|row| row.track.uri == uri) {
                return Ok(true);
            }
            match page.next_offset {
                Some(next) => offset = next,
                None => return Ok(false),
            }
        }
    }

    /// Creates a private playlist.
    pub async fn create_playlist(&self, name: &str, description: &str) -> Result<Card> {
        let body = json!({
            "name": playlist_name(name)?,
            "description": description,
            "public": false,
        });
        let response = self
            .send(Method::POST, "/me/playlists", &[], Some(&body))
            .await?;
        let card = views::playlist_card(http::read_json(response).await?, None)
            .ok_or_else(|| internal("Spotify sent an unexpected response."))?;
        Ok(Card {
            editable: true,
            owned: true,
            song_count: Some(0),
            ..card
        })
    }

    pub async fn update_playlist(&self, id: &str, name: &str, description: &str) -> Result<()> {
        let path = format!("/playlists/{}", ids::id(id)?);
        let body = json!({"name": playlist_name(name)?, "description": description});
        self.send(Method::PUT, &path, &[], Some(&body))
            .await
            .map_err(|error| explain_forbidden(error, OWNER_ONLY))?;
        Ok(())
    }

    pub async fn playlist_settings(&self, id: &str) -> Result<PlaylistSettings> {
        let path = format!("/playlists/{}", ids::id(id)?);
        let query = [("fields", "name,description,public,collaborative")];
        let playlist: wire::Playlist = self.get(&path, &query).await?;
        Ok(PlaylistSettings {
            name: playlist.name.unwrap_or_default(),
            description: playlist.description.unwrap_or_default(),
            public: playlist.public.unwrap_or(false),
            collaborative: playlist.collaborative.unwrap_or(false),
        })
    }

    /// Changes a playlist's details and returns what Spotify saved, or `None` if that can't be
    /// read. Spotify sometimes ignores a change to `public`.
    pub async fn edit_playlist(
        &self,
        id: &str,
        edit: &PlaylistEdit,
    ) -> Result<Option<PlaylistSettings>> {
        let path = format!("/playlists/{}", ids::id(id)?);
        self.send(Method::PUT, &path, &[], Some(&edit_body(edit)?))
            .await
            .map_err(|error| explain_forbidden(error, OWNER_ONLY))?;
        Ok(self.playlist_settings(id).await.ok())
    }

    /// Replaces a playlist's cover. Fails if [`Self::can_upload_covers`] is false.
    pub async fn upload_playlist_cover(&self, id: &str, cover: &PlaylistCover) -> Result<()> {
        let path = format!("/playlists/{}/images", ids::id(id)?);
        if !self.can_upload_covers().await? {
            return Err(AppError::new(
                ErrorKind::Forbidden,
                "Sign in again to let Spowify change playlist covers.",
            ));
        }
        self.send_body(Method::PUT, &path, &[], http::Body::Jpeg(&cover.base64()))
            .await
            .map_err(|error| explain_forbidden(error, OWNER_ONLY))?;
        Ok(())
    }

    /// Removes a playlist from the user's library. Spotify has no way to delete one.
    pub async fn remove_playlist(&self, id: &str) -> Result<()> {
        let uri = format!("spotify:playlist:{}", ids::id(id)?);
        self.set_saved(&[uri], false).await
    }

    /// Adds songs to the end of a playlist. If a batch of 100 fails, earlier ones stay added.
    pub async fn add_to_playlist(&self, id: &str, uris: &[String]) -> Result<()> {
        ids::uris(uris, ITEM_KINDS)?;
        let path = items_path(id)?;
        let _edit = self.inner.playlist_edit.lock().await;
        for batch in uris.chunks(EDIT_BATCH) {
            let body = json!({"uris": batch});
            self.edit_items(id, Method::POST, &path, body).await?;
        }
        Ok(())
    }

    /// Removes every copy of each URI. If a batch of 100 fails, earlier ones stay removed.
    pub async fn remove_from_playlist(&self, id: &str, uris: &[String]) -> Result<()> {
        ids::uris(uris, ITEM_KINDS)?;
        let path = items_path(id)?;
        let _edit = self.inner.playlist_edit.lock().await;
        for batch in uris.chunks(EDIT_BATCH) {
            let items: Vec<Value> = batch.iter().map(|uri| json!({"uri": uri})).collect();
            let body = self.with_snapshot(id, json!({"items": items}));
            self.edit_items(id, Method::DELETE, &path, body).await?;
        }
        Ok(())
    }

    /// Removes the song at `position` and keeps its other copies. Returns how many copies Spotify
    /// removed as well and had to be added again. `copies` says how often the playlist has the
    /// song, or `None` if that isn't known.
    pub async fn remove_copy(
        &self,
        id: &str,
        uri: &str,
        position: u32,
        copies: Option<u32>,
    ) -> Result<u32> {
        ids::uri(uri, ITEM_KINDS)?;
        if copies == Some(1) {
            self.remove_from_playlist(id, &[uri.to_owned()]).await?;
            return Ok(0);
        }

        let path = items_path(id)?;
        let _edit = self.inner.playlist_edit.lock().await;
        self.refresh_snapshot(id).await?;
        let mut expected = self.playlist_uris(id).await?;
        let index = usize::try_from(position).unwrap_or(usize::MAX);
        if expected.get(index).is_none_or(|found| found != uri) {
            return Err(invalid("This playlist has changed. Try again."));
        }
        let is_only_copy = count(&expected, uri) == 1;
        let item = if is_only_copy {
            json!({"uri": uri})
        } else {
            json!({"uri": uri, "positions": [position]})
        };
        let body = self.with_snapshot(id, json!({"items": [item]}));
        self.edit_items(id, Method::DELETE, &path, body).await?;
        if is_only_copy {
            return Ok(0);
        }

        // Spotify only documents `positions` for local files, and may remove every copy.
        expected.remove(index);
        let missing = self.missing_copies(id, uri, &expected).await?;
        for (done, position) in missing.iter().enumerate() {
            let body = json!({"uris": [uri], "position": position});
            let added = self.edit_items(id, Method::POST, &path, body).await;
            added.map_err(|error| {
                let left = missing.len() - done;
                AppError::new(
                    error.kind,
                    format!(
                        "Spotify removed every copy of this song, and {left} couldn't be added \
                         back. {}",
                        error.message
                    ),
                )
            })?;
        }
        Ok(u32::try_from(missing.len()).unwrap_or(u32::MAX))
    }

    /// Loads the playlist after a removal and returns the positions where copies are missing.
    async fn missing_copies(&self, id: &str, uri: &str, expected: &[String]) -> Result<Vec<usize>> {
        let wanted = count(expected, uri);
        for check in 1..=REMOVAL_CHECKS {
            let now = self.playlist_uris(id).await.map_err(|error| {
                AppError::new(
                    error.kind,
                    "The song was removed, but its other copies couldn't be checked. Look at the \
                     playlist again.",
                )
            })?;
            let kept = count(&now, uri);
            if kept <= wanted {
                let positions = (0..).zip(expected).filter(|(_, other)| *other == uri);
                let missing = positions.map(|(position, _)| position).skip(kept);
                // Someone else may have made the playlist shorter in the meantime.
                let ends = now.len()..;
                return Ok(missing.zip(ends).map(|(at, end)| at.min(end)).collect());
            }
            if check < REMOVAL_CHECKS {
                tokio::time::sleep(REMOVAL_WAIT).await;
            }
        }
        Err(internal("Spotify didn't remove this song. Try again."))
    }

    /// Loads the URI at each position. Entries that Spotify hides are empty.
    async fn playlist_uris(&self, id: &str) -> Result<Vec<String>> {
        let mut uris = Vec::new();
        let mut offset = 0;
        loop {
            let page = self.playlist_tracks(id, offset).await?;
            for row in page.items {
                let position = usize::try_from(row.position).unwrap_or(usize::MAX);
                uris.resize(position, String::new());
                uris.push(row.track.uri);
            }
            match page.next_offset {
                Some(next) => offset = next,
                None => {
                    let total = usize::try_from(page.total).unwrap_or(uris.len());
                    uris.resize(total.max(uris.len()), String::new());
                    return Ok(uris);
                }
            }
        }
    }

    async fn refresh_snapshot(&self, id: &str) -> Result<()> {
        let path = format!("/playlists/{}", ids::id(id)?);
        let playlist: wire::Playlist = self.get(&path, &[("fields", "snapshot_id")]).await?;
        self.remember_snapshot(id, playlist.snapshot_id);
        Ok(())
    }

    /// Moves the track at `from` in front of `insert_before`.
    pub async fn move_playlist_track(&self, id: &str, from: u32, insert_before: u32) -> Result<()> {
        let change = PlaylistMove {
            first: from,
            count: 1,
            insert_before,
        };
        self.move_playlist_tracks(id, change).await
    }

    /// Moves songs within a playlist. Load it with [`Self::playlist`] first, and again after a
    /// failed edit.
    pub async fn move_playlist_tracks(&self, id: &str, change: PlaylistMove) -> Result<()> {
        let path = items_path(id)?;
        if change.count == 0 {
            return Err(invalid("Choose a song to move."));
        }
        let _edit = self.inner.playlist_edit.lock().await;
        let body = self.with_snapshot(
            id,
            json!({
                "range_start": change.first,
                "insert_before": change.insert_before,
                "range_length": change.count,
            }),
        );
        if body.get("snapshot_id").is_none() {
            return Err(invalid("Reload the playlist before moving songs."));
        }
        self.edit_items(id, Method::PUT, &path, body).await
    }

    async fn edit_items(&self, id: &str, method: Method, path: &str, body: Value) -> Result<()> {
        let result = self.send(method, path, &[], Some(&body)).await;
        // A refused edit can mean the playlist version is too old, so forget it.
        let response = result
            .inspect_err(|_| self.remember_snapshot(id, None))
            .map_err(|error| explain_forbidden(error, "You can't change this playlist."))?;
        // If the answer can't be read, the edit still worked.
        let snapshot: Option<wire::Snapshot> = response.json().await.ok();
        self.remember_snapshot(id, snapshot.and_then(|s| s.snapshot_id));
        Ok(())
    }

    fn remember_snapshot(&self, id: &str, snapshot: Option<String>) {
        let mut cache = lock(&self.inner.cache);
        match snapshot.filter(|snapshot| !snapshot.is_empty()) {
            Some(snapshot) => cache.snapshots.insert(id.to_owned(), snapshot),
            None => cache.snapshots.remove(id),
        };
    }

    fn with_snapshot(&self, id: &str, mut body: Value) -> Value {
        if let Some(snapshot) = lock(&self.inner.cache).snapshots.get(id) {
            body["snapshot_id"] = json!(snapshot);
        }
        body
    }
}

fn count(uris: &[String], uri: &str) -> usize {
    uris.iter().filter(|other| *other == uri).count()
}

fn explain_forbidden(error: AppError, message: &str) -> AppError {
    if error.kind == ErrorKind::Forbidden {
        AppError::new(ErrorKind::Forbidden, message)
    } else {
        error
    }
}

fn edit_body(edit: &PlaylistEdit) -> Result<Value> {
    let mut public = edit.public;
    if edit.collaborative == Some(true) {
        if public == Some(true) {
            return Err(invalid("A collaborative playlist can't be public."));
        }
        public = Some(false);
    }
    let name = edit.name.as_deref().map(playlist_name).transpose()?;
    let details = [
        ("name", name.map(Value::from)),
        ("description", edit.description.as_deref().map(Value::from)),
        ("public", public.map(Value::from)),
        ("collaborative", edit.collaborative.map(Value::from)),
    ];
    let body: serde_json::Map<_, _> = details
        .into_iter()
        .filter_map(|(key, value)| Some((key.to_owned(), value?)))
        .collect();
    if body.is_empty() {
        return Err(invalid("There is nothing to change."));
    }
    Ok(body.into())
}

fn items_path(id: &str) -> Result<String> {
    Ok(format!("/playlists/{}/items", ids::id(id)?))
}

fn playlist_name(name: &str) -> Result<&str> {
    let name = name.trim();
    if name.is_empty() {
        return Err(invalid("Give the playlist a name."));
    }
    Ok(name)
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use serde_json::json;

    use super::super::testing::{Reply, Server, sign_in_with_scopes, signed_in};
    use super::*;

    fn playlist_server_reply(path: &str, owner: &str, items: bool) -> Reply {
        if path == "/me" {
            return Reply::json(r#"{"id":"me"}"#);
        }
        let mut body = json!({"id": "p1", "owner": {"id": owner}, "snapshot_id": "s0"});
        if items {
            body["items"] = json!({"items": [null], "total": 1});
        }
        Reply::json(&body.to_string())
    }

    #[tokio::test]
    async fn hidden_tracks_are_null_and_only_owners_can_edit() {
        let server = Server::api(|r| playlist_server_reply(&r.path, "other", false)).await;
        let hidden = signed_in(&server).playlist("p1").await.unwrap();
        assert!(hidden.tracks.is_none());
        assert!(!hidden.editable);

        let server = Server::api(|r| playlist_server_reply(&r.path, "me", true)).await;
        let own = signed_in(&server).playlist("p1").await.unwrap();
        assert!(own.editable);
        assert_eq!(own.tracks.unwrap().total, 1);
    }

    #[tokio::test]
    async fn edits_go_in_batches_and_chain_the_snapshot() {
        let server = Server::api(|request| {
            if request.method == "GET" {
                return playlist_server_reply(&request.path, "me", true);
            }
            let snapshot = if request.body.contains("s0") {
                "s1"
            } else {
                "s2"
            };
            Reply::json(&json!({"snapshot_id": snapshot}).to_string())
        })
        .await;
        let client = signed_in(&server);
        let uris: Vec<_> = (0..101).map(|i| format!("spotify:track:t{i}")).collect();
        client.playlist("p1").await.unwrap();

        client.remove_from_playlist("p1", &uris).await.unwrap();
        client.move_playlist_track("p1", 4, 0).await.unwrap();

        let edits: Vec<_> = server
            .api_requests()
            .iter()
            .filter(|r| r.method != "GET")
            .map(|r| r.json())
            .collect();
        assert_eq!(edits[0]["items"].as_array().unwrap().len(), 100);
        assert_eq!(edits[0]["snapshot_id"], "s0");
        assert_eq!(edits[1]["items"], json!([{"uri": "spotify:track:t100"}]));
        assert_eq!(edits[1]["snapshot_id"], "s1");
        assert_eq!(edits[2]["range_start"], 4);
        assert_eq!(edits[2]["snapshot_id"], "s2");
    }

    /// What a fake playlist does with the `positions` of a removal.
    #[derive(Clone, Copy, PartialEq)]
    enum Positions {
        Used,
        Ignored,
        /// Ignored, and nothing can be added afterwards.
        IgnoredForGood,
    }

    /// Starts a server with one playlist of the given songs, two to a page.
    async fn editable_playlist(songs: &[&str], positions: Positions) -> (Server, SharedSongs) {
        let list = songs.iter().map(|song| format!("spotify:track:{song}"));
        let list = SharedSongs::new(Mutex::new(list.collect()));
        let shared = SharedSongs::clone(&list);
        let server = Server::api(move |request| {
            let mut list = lock(&shared);
            if request.method == "GET" {
                if request.path == "/playlists/p1" {
                    return Reply::json(r#"{"snapshot_id":"s0"}"#);
                }
                let offset: usize = request.query("offset").parse().unwrap();
                let rows = list.iter().skip(offset).take(2);
                let items: Vec<_> = rows.map(|uri| json!({"item": {"uri": uri}})).collect();
                let next = (offset + 2 < list.len()).then_some("more");
                let page = json!({"items": items, "total": list.len(), "next": next});
                return Reply::json(&page.to_string());
            }
            let body = request.json();
            if request.method == "DELETE" {
                let item = &body["items"][0];
                match item["positions"][0].as_u64() {
                    Some(at) if positions == Positions::Used => {
                        list.remove(usize::try_from(at).unwrap());
                    }
                    _ => list.retain(|uri| *uri != item["uri"]),
                }
            } else {
                if positions == Positions::IgnoredForGood {
                    return Reply::new(500, "");
                }
                let at = usize::try_from(body["position"].as_u64().unwrap()).unwrap();
                list.insert(at, body["uris"][0].as_str().unwrap().to_owned());
            }
            Reply::json(r#"{"snapshot_id":"s1"}"#)
        })
        .await;
        (server, list)
    }

    type SharedSongs = Arc<Mutex<Vec<String>>>;

    fn names(list: &SharedSongs) -> String {
        let list = lock(list);
        let names: Vec<_> = list
            .iter()
            .map(|uri| &uri["spotify:track:".len()..])
            .collect();
        names.join(" ")
    }

    const SONGS: &[&str] = &["a", "b", "a", "c", "a"];

    #[tokio::test]
    async fn removing_one_copy_keeps_the_others() {
        for (positions, restored) in [(Positions::Used, 0), (Positions::Ignored, 2)] {
            let (server, list) = editable_playlist(SONGS, positions).await;

            let result = signed_in(&server)
                .remove_copy("p1", "spotify:track:a", 2, None)
                .await;

            assert_eq!(result.unwrap(), restored);
            assert_eq!(names(&list), "a b c a");
            let requests = server.api_requests();
            let removal = requests.iter().find(|r| r.method == "DELETE").unwrap();
            assert_eq!(
                removal.json(),
                json!({
                    "items": [{"uri": "spotify:track:a", "positions": [2]}],
                    "snapshot_id": "s0"
                })
            );
        }
    }

    #[tokio::test]
    async fn copies_that_cannot_be_added_back_are_reported() {
        let (server, list) = editable_playlist(SONGS, Positions::IgnoredForGood).await;

        let result = signed_in(&server)
            .remove_copy("p1", "spotify:track:a", 0, Some(3))
            .await;

        let message = result.unwrap_err().message;
        assert!(message.contains("2 couldn't be added back"), "{message}");
        assert_eq!(names(&list), "b c");
    }

    #[tokio::test]
    async fn a_song_that_occurs_once_is_removed_by_uri() {
        let (server, list) = editable_playlist(SONGS, Positions::Ignored).await;
        let client = signed_in(&server);
        let removals = || {
            let mut requests = server.api_requests();
            requests.retain(|request| request.method == "DELETE");
            requests
        };

        client
            .remove_copy("p1", "spotify:track:b", 1, Some(1))
            .await
            .unwrap();
        assert_eq!(server.api_requests().len(), 1);
        client
            .remove_copy("p1", "spotify:track:c", 2, None)
            .await
            .unwrap();

        assert_eq!(names(&list), "a a a");
        for removal in removals() {
            assert!(removal.json()["items"][0].get("positions").is_none());
        }
    }

    #[tokio::test]
    async fn nothing_is_removed_if_the_playlist_has_changed() {
        let (server, list) = editable_playlist(SONGS, Positions::Used).await;

        let result = signed_in(&server)
            .remove_copy("p1", "spotify:track:a", 1, None)
            .await;

        assert_eq!(result.unwrap_err().kind, ErrorKind::InvalidInput);
        assert_eq!(names(&list), "a b a c a");
    }

    #[tokio::test]
    async fn moves_need_a_known_version() {
        let server = Server::api(|request| match request.method.as_str() {
            "GET" => playlist_server_reply(&request.path, "me", true),
            _ => Reply::new(403, ""),
        })
        .await;
        let client = signed_in(&server);
        let change = PlaylistMove {
            first: 3,
            count: 2,
            insert_before: 9,
        };

        let unknown = client.move_playlist_tracks("p1", change).await;
        assert_eq!(unknown.unwrap_err().kind, ErrorKind::InvalidInput);
        assert!(server.api_requests().is_empty());

        client.playlist("p1").await.unwrap();
        let refused = client.move_playlist_tracks("p1", change).await.unwrap_err();
        assert_eq!(refused.message, "You can't change this playlist.");
        let body = server.api_requests().last().unwrap().json();
        assert_eq!(
            body,
            json!({
                "range_start": 3, "range_length": 2, "insert_before": 9, "snapshot_id": "s0"
            })
        );

        let after_failure = client.move_playlist_tracks("p1", change).await;
        assert_eq!(after_failure.unwrap_err().kind, ErrorKind::InvalidInput);
    }

    #[tokio::test]
    async fn editing_details_returns_what_spotify_kept() {
        let server = Server::api(|request| match request.method.as_str() {
            "GET" => Reply::json(r#"{"name":"N","public":true,"collaborative":false}"#),
            _ => Reply::new(200, ""),
        })
        .await;
        let client = signed_in(&server);
        let edit = PlaylistEdit {
            public: Some(false),
            ..PlaylistEdit::default()
        };

        let saved = client.edit_playlist("p1", &edit).await.unwrap().unwrap();

        assert!(saved.public);
        assert_eq!(server.api_requests()[0].json(), json!({"public": false}));
    }

    #[test]
    fn collaborative_playlists_are_private() {
        let edit = |public, collaborative| PlaylistEdit {
            public,
            collaborative: Some(collaborative),
            ..PlaylistEdit::default()
        };
        assert_eq!(
            edit_body(&edit(None, true)).unwrap(),
            json!({"public": false, "collaborative": true})
        );
        assert!(edit_body(&edit(Some(true), true)).is_err());
        assert!(edit_body(&edit(Some(true), false)).is_ok());
        assert!(edit_body(&PlaylistEdit::default()).is_err());
    }

    #[tokio::test]
    async fn only_the_owner_can_change_details() {
        let server = Server::api(|_| Reply::new(403, "")).await;
        let edit = PlaylistEdit {
            name: Some("New".into()),
            ..PlaylistEdit::default()
        };

        let error = signed_in(&server).edit_playlist("p1", &edit).await;

        assert_eq!(error.unwrap_err().message, OWNER_ONLY);
    }

    #[tokio::test]
    async fn covers_are_sent_as_text_if_the_sign_in_allows_it() {
        let mut picture = std::io::Cursor::new(Vec::new());
        image::RgbImage::new(20, 10)
            .write_to(&mut picture, image::ImageFormat::Png)
            .unwrap();
        let cover = PlaylistCover::from_picture(picture.into_inner())
            .await
            .unwrap();
        let server = Server::api(|_| Reply::new(202, "")).await;

        let old = signed_in(&server);
        let error = old.upload_playlist_cover("p1", &cover).await.unwrap_err();
        assert_eq!(error.kind, ErrorKind::Forbidden);
        assert!(server.api_requests().is_empty());

        let client = server.client(Some(sign_in_with_scopes("ugc-image-upload")));
        client.upload_playlist_cover("p1", &cover).await.unwrap();
        let request = &server.api_requests()[0];
        assert_eq!(request.path, "/playlists/p1/images");
        assert_eq!(request.header("content-type"), "image/jpeg");
        assert_eq!(request.body, cover.base64());
    }

    #[tokio::test]
    async fn removes_a_playlist_from_the_library() {
        let server = Server::api(|_| Reply::new(200, "")).await;

        signed_in(&server).remove_playlist("p1").await.unwrap();

        let request = &server.api_requests()[0];
        assert_eq!(request.method, "DELETE");
        assert_eq!(request.path, "/me/library");
        assert_eq!(request.query("uris"), "spotify:playlist:p1");
    }

    #[tokio::test]
    async fn looks_for_a_song_until_it_is_found() {
        let server = Server::api(|request| {
            let offset: u32 = request.query("offset").parse().unwrap();
            let item = json!({"item": {"uri": format!("spotify:track:t{offset}")}});
            let next = (offset < 2).then_some("more");
            Reply::json(&json!({"items": [item], "next": next}).to_string())
        })
        .await;
        let client = signed_in(&server);

        assert!(
            client
                .playlist_contains("p1", "spotify:track:t1")
                .await
                .unwrap()
        );
        assert_eq!(server.api_requests().len(), 2);
        assert!(
            !client
                .playlist_contains("p1", "spotify:track:t9")
                .await
                .unwrap()
        );
        assert_eq!(server.api_requests().len(), 5);
    }

    #[tokio::test]
    async fn a_new_playlist_is_editable() {
        let server = Server::api(|_| Reply::json(r#"{"id":"p2","name":"New"}"#)).await;

        let card = signed_in(&server).create_playlist("New", "").await.unwrap();

        assert!(card.editable && card.owned);
    }

    #[tokio::test]
    async fn listed_playlists_say_which_can_be_edited() {
        let server = Server::api(|request| {
            if request.path == "/me" {
                return Reply::json(r#"{"id":"me"}"#);
            }
            let items = json!({"items": [
                {"id": "a", "owner": {"id": "me"}},
                null,
                {"id": "b", "owner": {"id": "them"}}
            ]});
            Reply::json(&items.to_string())
        })
        .await;

        let page = signed_in(&server).playlists(0).await.unwrap();

        let editable: Vec<_> = page.items.iter().map(|card| card.editable).collect();
        assert_eq!(editable, [true, false]);
    }

    #[tokio::test]
    async fn a_failed_add_is_not_repeated() {
        let server = Server::api(|_| Reply::new(500, "")).await;
        let uris = ["spotify:track:t".to_owned()];

        signed_in(&server)
            .add_to_playlist("p1", &uris)
            .await
            .unwrap_err();

        assert_eq!(server.api_requests().len(), 1);
    }
}
