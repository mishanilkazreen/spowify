//! Reading and editing playlists.

use reqwest::Method;
use serde_json::{Value, json};

use crate::error::Result;

use super::views::{self, Card, Page, PlaylistDetail, TrackRow};
use super::{SpotifyClient, http, ids, internal, invalid, lock, wire};

const TRACKS_LIMIT: &str = "100";
const EDIT_BATCH: usize = 100;
const ITEM_KINDS: &[&str] = &["track", "episode"];
const ITEM_TYPES: &str = "track,episode";

impl SpotifyClient {
    /// The playlist with its first page of tracks.
    ///
    /// # Errors
    ///
    /// Fails for a bad or unknown id, or if a request fails.
    pub async fn playlist(&self, id: &str) -> Result<PlaylistDetail> {
        let path = format!("/playlists/{}", ids::id(id)?);
        let query = [("additional_types", ITEM_TYPES)];
        let (mut playlist, me) =
            tokio::try_join!(self.get::<wire::Playlist>(&path, &query), self.profile())?;

        let owner_name = playlist
            .owner
            .as_ref()
            .and_then(|o| o.display_name.clone())
            .unwrap_or_default();
        let description = playlist.description.take().unwrap_or_default();
        let public = playlist.public.unwrap_or(false);
        let snapshot_id = playlist.snapshot_id.take().unwrap_or_default();
        self.remember_snapshot(id, Some(snapshot_id.clone()));
        let tracks = playlist
            .items
            .take()
            .filter(|paging| paging.items.is_some())
            .map(|paging| views::positioned_page(paging, 0, views::playlist_row));
        let card = views::playlist_card(playlist, Some(&me.id))
            .ok_or_else(|| internal("Spotify sent an unexpected response."))?;

        Ok(PlaylistDetail {
            editable: card.editable,
            card,
            description,
            owner_name,
            public,
            snapshot_id,
            tracks,
        })
    }

    /// # Errors
    ///
    /// Fails for a bad id, if Spotify hides the tracks, or if the request fails.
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

    /// Creates a private playlist.
    ///
    /// # Errors
    ///
    /// Fails for an empty name, or if the request fails.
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
            ..card
        })
    }

    /// # Errors
    ///
    /// Fails for a bad id or empty name, if the user doesn't own the playlist, or
    /// if the request fails.
    pub async fn update_playlist(&self, id: &str, name: &str, description: &str) -> Result<()> {
        let path = format!("/playlists/{}", ids::id(id)?);
        let body = json!({"name": playlist_name(name)?, "description": description});
        self.send(Method::PUT, &path, &[], Some(&body)).await?;
        Ok(())
    }

    /// # Errors
    ///
    /// Fails for a bad id or URI, or if a request fails. Earlier batches of 100
    /// stay added.
    pub async fn add_to_playlist(&self, id: &str, uris: &[String]) -> Result<()> {
        ids::uris(uris, ITEM_KINDS)?;
        let path = items_path(id)?;
        for batch in uris.chunks(EDIT_BATCH) {
            let body = json!({"uris": batch});
            self.edit_items(id, Method::POST, &path, body).await?;
        }
        Ok(())
    }

    /// Removes every copy of each URI.
    ///
    /// # Errors
    ///
    /// Fails for a bad id or URI, or if a request fails. Earlier batches of 100
    /// stay removed.
    pub async fn remove_from_playlist(&self, id: &str, uris: &[String]) -> Result<()> {
        ids::uris(uris, ITEM_KINDS)?;
        let path = items_path(id)?;
        for batch in uris.chunks(EDIT_BATCH) {
            let items: Vec<Value> = batch.iter().map(|uri| json!({"uri": uri})).collect();
            let body = self.with_snapshot(id, json!({"items": items}));
            self.edit_items(id, Method::DELETE, &path, body).await?;
        }
        Ok(())
    }

    /// Moves the track at `from` to sit before `insert_before`. Both are
    /// [`TrackRow`] positions from before the move.
    ///
    /// # Errors
    ///
    /// Fails for a bad id, or if the request fails.
    pub async fn move_playlist_track(&self, id: &str, from: u32, insert_before: u32) -> Result<()> {
        let body = json!({
            "range_start": from,
            "insert_before": insert_before,
            "range_length": 1,
        });
        let body = self.with_snapshot(id, body);
        self.edit_items(id, Method::PUT, &items_path(id)?, body)
            .await
    }

    async fn edit_items(&self, id: &str, method: Method, path: &str, body: Value) -> Result<()> {
        let result = self.send(method, path, &[], Some(&body)).await;
        // A refused edit may mean the snapshot is too old to use again.
        let response = result.inspect_err(|_| self.remember_snapshot(id, None))?;
        // The edit has happened, so an unreadable answer only loses the snapshot.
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
    use serde_json::json;

    use super::super::testing::{Reply, Server, signed_in};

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

    #[tokio::test]
    async fn a_new_playlist_is_editable() {
        let server = Server::api(|_| Reply::json(r#"{"id":"p2","name":"New"}"#)).await;

        let card = signed_in(&server).create_playlist("New", "").await.unwrap();

        assert!(card.editable);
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
