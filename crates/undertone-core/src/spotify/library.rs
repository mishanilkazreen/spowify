//! Loads the user's profile and library.

use reqwest::Method;

use crate::error::Result;

use super::views::{self, Card, Page, Profile, TrackRow};
use super::{SpotifyClient, ids, internal, invalid, wire};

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
    /// # Errors
    ///
    /// Fails if signed out or the request fails.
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

    /// # Errors
    ///
    /// Fails if signed out or the request fails.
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

    /// # Errors
    ///
    /// Fails if signed out or the request fails.
    pub async fn saved_tracks(&self, offset: u32) -> Result<Page<TrackRow>> {
        let paging: wire::Paging<wire::SavedTrack> = self.get_page("/me/tracks", offset).await?;
        Ok(views::positioned_page(paging, offset, views::saved_row))
    }

    /// # Errors
    ///
    /// Fails if signed out or the request fails.
    pub async fn saved_albums(&self, offset: u32) -> Result<Page<Card>> {
        let paging: wire::Paging<wire::SavedAlbum> = self.get_page("/me/albums", offset).await?;
        Ok(views::page(paging, offset, |saved| {
            views::album_card(saved.album?)
        }))
    }

    /// Loads up to 1000 followed artists.
    ///
    /// # Errors
    ///
    /// Fails if signed out or a request fails.
    pub async fn followed_artists(&self) -> Result<Vec<Card>> {
        let mut artists = Vec::new();
        let mut after: Option<String> = None;
        for _ in 0..MAX_ARTIST_PAGES {
            let mut query = vec![("type", "artist"), ("limit", PAGE_SIZE)];
            if let Some(after) = &after {
                query.push(("after", after));
            }
            let response: wire::FollowedArtists = self.get("/me/following", &query).await?;
            let page = response.artists;
            artists.extend(views::present(page.items, views::artist_card));
            after = page.cursors.and_then(|cursors| cursors.after);
            if page.next.is_none() || after.is_none() {
                break;
            }
        }
        Ok(artists)
    }

    /// Checks whether each URI is saved or followed. The answers are in the same order.
    ///
    /// # Errors
    ///
    /// Fails for a URI the library can't hold, or if a request fails.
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

    /// Saves or follows the URIs, or removes them.
    ///
    /// # Errors
    ///
    /// Fails for a URI the library can't hold, or if a request fails. Earlier
    /// batches of 40 stay applied.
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
