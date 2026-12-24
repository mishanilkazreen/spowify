//! Loads the user's profile and library.

use reqwest::Method;

use crate::error::Result;

use super::views::{self, Card, Page, Profile, TrackRow};
use super::{SpotifyClient, ids, internal, invalid, wire};

/// The IDs of a saved song and its artists.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedSong {
    /// Local files have no ID.
    pub id: Option<String>,
    pub artist_ids: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedSongsPage {
    pub songs: Vec<SavedSong>,
    /// The length of the whole list. If it changes, some songs can be missed or repeated.
    pub total: u32,
}

/// Walks through all saved songs in the background, newest first.
#[derive(Debug)]
pub struct SavedSongs {
    client: SpotifyClient,
    next_offset: Option<u32>,
}

impl SavedSongs {
    /// Loads the next 50 songs, or returns `None` at the end. After an error, call it again to
    /// continue.
    pub async fn next_page(&mut self) -> Result<Option<SavedSongsPage>> {
        let Some(offset) = self.next_offset else {
            return Ok(None);
        };
        let page = self.client.saved_tracks(offset).await?;
        self.next_offset = page.next_offset;
        let songs = page.items.into_iter().map(|row| {
            let artists = row.track.artists.into_iter();
            SavedSong {
                id: row.track.id,
                artist_ids: artists.filter_map(|artist| artist.id).collect(),
            }
        });
        Ok(Some(SavedSongsPage {
            songs: songs.collect(),
            total: page.total,
        }))
    }
}

const PAGE_SIZE: &str = "50";
const LIBRARY_BATCH: usize = 40;
const MAX_ARTIST_PAGES: usize = 20;
const MAX_PLAYLIST_OFFSET: u32 = 100_000;
const LIBRARY_KINDS: &[&str] = &[
    "track",
    "album",
    "artist",
    "playlist",
    "episode",
    "show",
    "audiobook",
];

impl SpotifyClient {
    pub async fn profile(&self) -> Result<Profile> {
        self.cached(|cache| &mut cache.profile, "me", async {
            let user: wire::User = self.get("/me", &[]).await?;
            Ok(Profile {
                name: user.display_name.unwrap_or_else(|| user.id.clone()),
                image_url: views::image_url(user.images),
                id: user.id,
            })
        })
        .await
    }

    pub async fn playlists(&self, offset: u32) -> Result<Page<Card>> {
        if offset > MAX_PLAYLIST_OFFSET {
            return Err(invalid("Spotify doesn't list playlists that far."));
        }
        let (paging, me) = tokio::try_join!(
            self.get_page::<wire::Playlist>("/me/playlists", offset),
            self.profile()
        )?;
        Ok(views::page(paging, offset, |playlist| {
            views::playlist_card(playlist, Some(&me.id))
        }))
    }

    pub async fn saved_tracks(&self, offset: u32) -> Result<Page<TrackRow>> {
        let paging: wire::Paging<wire::SavedTrack> = self.get_page("/me/tracks", offset).await?;
        Ok(views::positioned_page(paging, offset, views::saved_row))
    }

    /// Starts a walk through all saved songs.
    #[must_use]
    pub fn all_saved_songs(&self) -> SavedSongs {
        SavedSongs {
            client: self.in_background(),
            next_offset: Some(0),
        }
    }

    pub async fn saved_albums(&self, offset: u32) -> Result<Page<Card>> {
        let paging: wire::Paging<wire::SavedAlbum> = self.get_page("/me/albums", offset).await?;
        Ok(views::page(paging, offset, |saved| {
            views::album_card(saved.album?)
        }))
    }

    /// Loads up to 1000 followed artists.
    pub async fn followed_artists(&self) -> Result<Vec<Card>> {
        let mut artists = Vec::new();
        let mut after: Option<String> = None;
        for _ in 0..MAX_ARTIST_PAGES {
            let page = self.followed_page(after.as_deref()).await?;
            artists.extend(views::present(page.items, views::artist_card));
            after = page.cursors.and_then(|cursors| cursors.after);
            if page.next.is_none() || after.is_none() {
                break;
            }
        }
        Ok(artists)
    }

    /// Loads up to 50 followed artists that come after the artist ID in `after`.
    pub(super) async fn followed_page(&self, after: Option<&str>) -> Result<wire::CursorPage> {
        let mut query = vec![("type", "artist"), ("limit", PAGE_SIZE)];
        if let Some(after) = after {
            query.push(("after", after));
        }
        let response: wire::FollowedArtists = self.get("/me/following", &query).await?;
        Ok(response.artists)
    }

    /// Checks whether each URI is saved or followed.
    pub async fn check_saved(&self, uris: &[String]) -> Result<Vec<bool>> {
        ids::uris(uris, LIBRARY_KINDS)?;
        let mut saved = Vec::with_capacity(uris.len());
        for batch in uris.chunks(LIBRARY_BATCH) {
            let answer: Vec<bool> = self
                .get("/me/library/contains", &[("uris", &batch.join(","))])
                .await?;
            if answer.len() != batch.len() {
                return Err(internal("Spotify sent an unexpected response."));
            }
            saved.extend(answer);
        }
        Ok(saved)
    }

    /// Saves or follows the URIs, or removes them. If a batch of 40 fails, earlier ones stay
    /// applied.
    pub async fn set_saved(&self, uris: &[String], saved: bool) -> Result<()> {
        ids::uris(uris, LIBRARY_KINDS)?;
        let method = if saved { Method::PUT } else { Method::DELETE };
        for batch in uris.chunks(LIBRARY_BATCH) {
            self.send(
                method.clone(),
                "/me/library",
                &[("uris", &batch.join(","))],
                None,
            )
            .await?;
        }
        Ok(())
    }

    async fn get_page<T: serde::de::DeserializeOwned>(
        &self,
        path: &str,
        offset: u32,
    ) -> Result<wire::Paging<T>> {
        self.get(
            path,
            &[("limit", PAGE_SIZE), ("offset", &offset.to_string())],
        )
        .await
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::super::testing::{Reply, Server, signed_in};

    fn uris(count: usize) -> Vec<String> {
        (0..count).map(|i| format!("spotify:track:t{i}")).collect()
    }

    #[tokio::test]
    async fn library_calls_go_in_batches_of_40() {
        let server = Server::api(|request| {
            let count = request.query("uris").split(',').count();
            if request.method == "GET" {
                Reply::json(&json!(vec![true; count]).to_string())
            } else {
                Reply::new(200, "")
            }
        })
        .await;
        let client = signed_in(&server);

        let saved = client.check_saved(&uris(81)).await.unwrap();
        client.set_saved(&uris(41), false).await.unwrap();

        assert_eq!(saved.len(), 81);
        let sizes: Vec<_> = server
            .api_requests()
            .iter()
            .map(|r| (r.method.clone(), r.query("uris").split(',').count()))
            .collect();
        assert_eq!(
            sizes,
            [
                ("GET", 40),
                ("GET", 40),
                ("GET", 1),
                ("DELETE", 40),
                ("DELETE", 1)
            ]
            .map(|(method, size)| (method.to_owned(), size))
        );
    }

    #[tokio::test]
    async fn walks_saved_songs_and_continues_after_an_error() {
        let requests = std::sync::atomic::AtomicU32::new(0);
        let server = Server::api(move |request| {
            if requests.fetch_add(1, std::sync::atomic::Ordering::Relaxed) == 1 {
                return Reply::new(403, "");
            }
            let offset = request.query("offset");
            let track = json!({"track": {
                "id": format!("t{offset}"),
                "uri": "spotify:track:t",
                "artists": [{"id": "a", "name": "A"}, {"id": null, "name": "B"}]
            }});
            let next = (offset == "0").then_some("more");
            Reply::json(&json!({"items": [track, null], "total": 4, "next": next}).to_string())
        })
        .await;
        let mut walk = signed_in(&server).all_saved_songs();

        let first = walk.next_page().await.unwrap().unwrap();
        walk.next_page().await.unwrap_err();
        let second = walk.next_page().await.unwrap().unwrap();

        assert_eq!(first.total, 4);
        assert_eq!(first.songs[0].id.as_deref(), Some("t0"));
        assert_eq!(first.songs[0].artist_ids, ["a"]);
        assert_eq!(second.songs[0].id.as_deref(), Some("t2"));
        assert_eq!(walk.next_page().await.unwrap(), None);
    }

    #[tokio::test]
    async fn followed_artists_follow_the_cursor() {
        let server = Server::api(|request| {
            let body = if request.query("after").is_empty() {
                json!({"artists": {"items": [{"id": "a1"}], "next": "x", "cursors": {"after": "a1"}}})
            } else {
                json!({"artists": {"items": [{"id": "a2"}, null], "next": null, "cursors": {}}})
            };
            Reply::json(&body.to_string())
        })
        .await;

        let artists = signed_in(&server).followed_artists().await.unwrap();

        let ids: Vec<_> = artists.iter().map(|card| card.id.as_str()).collect();
        assert_eq!(ids, ["a1", "a2"]);
        assert_eq!(server.api_requests()[1].query("after"), "a1");
    }
}
