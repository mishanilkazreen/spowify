//! Loads Home, search results, albums and artists.

use std::collections::HashSet;

use crate::error::Result;
use crate::model::Track;

use super::views::{
    self, AlbumDetail, ArtistDetail, Card, HeardTrack, HomeFeed, Page, SearchResults,
};
use super::{SpotifyClient, ids, internal, wire};

const SHELF_SIZE: usize = 20;
const SEARCH_LIMIT: &str = "10";
const MAX_QUERY_CHARS: usize = 250;
const ALBUM_TRACKS_LIMIT: &str = "50";
const ARTIST_ALBUMS_LIMIT: &str = "10";

impl SpotifyClient {
    /// Loads recently played and top items. A list that fails to load is left empty.
    ///
    /// # Errors
    ///
    /// Fails only if every shelf does.
    pub async fn home(&self) -> Result<HomeFeed> {
        let (recent, tracks, artists) = tokio::join!(
            self.recent_tracks(),
            self.top::<wire::Track>("/me/top/tracks"),
            self.top::<wire::Artist>("/me/top/artists"),
        );
        if let (Err(error), Err(_), Err(_)) = (&recent, &tracks, &artists) {
            return Err(error.clone());
        }
        Ok(HomeFeed {
            recent_tracks: recent.unwrap_or_default(),
            top_tracks: tracks.map_or_else(
                |_| Vec::new(),
                |page| views::present(page.items, views::track),
            ),
            top_artists: artists.map_or_else(
                |_| Vec::new(),
                |page| views::present(page.items, views::artist_card),
            ),
        })
    }

    /// Loads the last 50 songs played, newest first. Spotify leaves out podcasts.
    ///
    /// # Errors
    ///
    /// Fails if signed out or the request fails.
    pub async fn history(&self) -> Result<Vec<HeardTrack>> {
        let history: wire::RecentlyPlayed = self
            .get("/me/player/recently-played", &[("limit", "50")])
            .await?;
        Ok(views::present(history.items, views::heard_track))
    }

    async fn recent_tracks(&self) -> Result<Vec<Track>> {
        let mut seen = HashSet::new();
        Ok(self
            .history()
            .await?
            .into_iter()
            .map(|heard| heard.track)
            .filter(|track| seen.insert(track.uri.clone()))
            .take(SHELF_SIZE)
            .collect())
    }

    async fn top<T: serde::de::DeserializeOwned>(&self, path: &str) -> Result<wire::Paging<T>> {
        self.get(path, &[("limit", &SHELF_SIZE.to_string())]).await
    }

    /// # Errors
    ///
    /// Fails if signed out or the request fails.
    pub async fn search(&self, query: &str) -> Result<SearchResults> {
        let query: String = query.trim().chars().take(MAX_QUERY_CHARS).collect();
        if query.is_empty() {
            return Ok(SearchResults::default());
        }
        let params = [
            ("q", query.as_str()),
            ("type", "track,album,artist,playlist"),
            ("limit", SEARCH_LIMIT),
        ];
        let (found, me) =
            tokio::join!(self.get::<wire::Search>("/search", &params), self.profile());
        let found = found?;
        // Without the profile, results still work but no playlist is marked as editable.
        let me = me.ok().map(|profile| profile.id);
        Ok(SearchResults {
            tracks: views::present(found.tracks.and_then(|page| page.items), views::track),
            albums: views::present(found.albums.and_then(|page| page.items), views::album_card),
            artists: views::present(
                found.artists.and_then(|page| page.items),
                views::artist_card,
            ),
            playlists: views::present(found.playlists.and_then(|page| page.items), |playlist| {
                views::playlist_card(playlist, me.as_deref())
            }),
        })
    }

    /// Loads an album and its first page of tracks.
    ///
    /// # Errors
    ///
    /// Fails for a bad or unknown id, or if the request fails.
    pub async fn album(&self, id: &str) -> Result<AlbumDetail> {
        let path = format!("/albums/{}", ids::id(id)?);
        self.cached(|cache| &mut cache.albums, id, async {
            views::album_detail(self.get(&path, &[]).await?)
                .ok_or_else(|| internal("Spotify sent an unexpected response."))
        })
        .await
    }

    /// # Errors
    ///
    /// Fails for a bad or unknown id, or if a request fails.
    pub async fn album_tracks(&self, id: &str, offset: u32) -> Result<Page<Track>> {
        // Spotify leaves the album out of these tracks, so load it separately.
        let album = self.album(id).await?;
        let paging: wire::Paging<wire::Track> = self
            .get(
                &format!("/albums/{}/tracks", ids::id(id)?),
                &[
                    ("limit", ALBUM_TRACKS_LIMIT),
                    ("offset", &offset.to_string()),
                ],
            )
            .await?;
        Ok(views::page(paging, offset, |track| {
            views::album_track(&album.card, track)
        }))
    }

    /// Loads an artist and their first page of albums.
    ///
    /// # Errors
    ///
    /// Fails for a bad or unknown id, or if a request fails.
    pub async fn artist(&self, id: &str) -> Result<ArtistDetail> {
        let path = format!("/artists/{}", ids::id(id)?);
        self.cached(|cache| &mut cache.artists, id, async {
            let (artist, albums) = tokio::try_join!(
                self.get::<wire::Artist>(&path, &[]),
                self.artist_albums(id, 0)
            )?;
            let card = views::artist_card(artist)
                .ok_or_else(|| internal("Spotify sent an unexpected response."))?;
            Ok(ArtistDetail { card, albums })
        })
        .await
    }

    /// # Errors
    ///
    /// Fails for a bad or unknown id, or if the request fails.
    pub async fn artist_albums(&self, id: &str, offset: u32) -> Result<Page<Card>> {
        let paging: wire::Paging<wire::Album> = self
            .get(
                &format!("/artists/{}/albums", ids::id(id)?),
                &[
                    ("include_groups", "album,single,compilation"),
                    ("limit", ARTIST_ALBUMS_LIMIT),
                    ("offset", &offset.to_string()),
                ],
            )
            .await?;
        Ok(views::page(paging, offset, views::album_card))
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::error::ErrorKind;

    use super::super::testing::{Reply, Server, signed_in};

    #[tokio::test]
    async fn home_keeps_the_shelves_that_load() {
        let server = Server::api(|request| match request.path.as_str() {
            "/me/player/recently-played" => Reply::json(
                &json!({"items": [
                    {"track": {"uri": "spotify:track:a"}},
                    {"track": {"uri": "spotify:track:a"}},
                    {"track": {"uri": "spotify:track:b"}}
                ]})
                .to_string(),
            ),
            "/me/top/tracks" => Reply::new(403, ""),
            _ => Reply::json(r#"{"items":[{"id":"x","name":"X"}]}"#),
        })
        .await;

        let home = signed_in(&server).home().await.unwrap();

        assert_eq!(home.recent_tracks.len(), 2);
        assert!(home.top_tracks.is_empty());
        assert_eq!(home.top_artists.len(), 1);
    }

    #[tokio::test]
    async fn history_keeps_repeats_and_says_when_and_where_from() {
        let server = Server::api(|_| {
            let play = json!({
                "track": {"uri": "spotify:track:a"},
                "played_at": "2026-01-02T03:04:05.678Z",
                "context": {"uri": "spotify:playlist:p"}
            });
            let bare = json!({"track": {"uri": "spotify:track:a"}, "context": null});
            Reply::json(&json!({"items": [play, bare]}).to_string())
        })
        .await;

        let heard = signed_in(&server).history().await.unwrap();

        assert_eq!(heard.len(), 2);
        assert_eq!(heard[0].context_uri.as_deref(), Some("spotify:playlist:p"));
        assert_eq!(
            heard[0].played_at.as_deref(),
            Some("2026-01-02T03:04:05.678Z")
        );
        assert_eq!(heard[1].context_uri, None);
    }

    #[tokio::test]
    async fn home_fails_when_every_shelf_does() {
        let server = Server::api(|_| Reply::new(403, "")).await;

        let error = signed_in(&server).home().await.unwrap_err();

        assert_eq!(error.kind, ErrorKind::Forbidden);
    }

    #[tokio::test]
    async fn albums_are_cached_and_name_their_tracks() {
        let server = Server::api(|request| {
            let tracks = json!({"items": [{"uri": "spotify:track:t"}], "total": 2, "next": "x"});
            let body = if request.path == "/albums/al1" {
                json!({"id": "al1", "name": "Album", "artists": [{"name": "A"}], "tracks": tracks})
            } else {
                tracks
            };
            Reply::json(&body.to_string())
        })
        .await;
        let client = signed_in(&server);

        let album = client.album("al1").await.unwrap();
        let more = client.album_tracks("al1", 1).await.unwrap();

        assert_eq!(album.tracks.next_offset, Some(1));
        assert_eq!(album.artists[0].name, "A");
        assert_eq!(more.items[0].album.as_ref().unwrap().name, "Album");
        assert_eq!(server.api_requests().len(), 2);
        client.sign_out().await.unwrap();
        assert!(client.album("al1").await.is_err());
    }
}
