//! Loads extra lists for Home and extra details for artist pages.

use std::collections::HashSet;

use chrono::{TimeDelta, Utc};

use crate::error::{ErrorKind, Result};
use crate::model::Track;

use super::cache::LONG_LIFETIME;
use super::views::{self, Card, Page};
use super::{SpotifyClient, ids, invalid, wire};

const TOP_LIMIT: &str = "50";
const SEARCH_LIMIT: &str = "10";
const MAX_NAME_CHARS: usize = 100;
const RELEASES_PER_PAGE: u32 = 10;
/// How many artists to check for recent releases. Each one takes two requests.
const RELEASE_ARTISTS: usize = 4;
const RECENT_DAYS: i64 = 120;

/// The time that top lists are based on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TimeRange {
    /// About 4 weeks.
    Month,
    /// About 6 months.
    HalfYear,
    /// About a year.
    Year,
}

impl TimeRange {
    fn as_str(self) -> &'static str {
        match self {
            Self::Month => "short_term",
            Self::HalfYear => "medium_term",
            Self::Year => "long_term",
        }
    }
}

/// The kinds of releases that Spotify lists separately for an artist.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ReleaseGroup {
    Albums,
    /// Spotify counts EPs as singles.
    Singles,
    Compilations,
    /// Releases by others with a song by the artist.
    AppearsOn,
}

impl ReleaseGroup {
    fn as_str(self) -> &'static str {
        match self {
            Self::Albums => "album",
            Self::Singles => "single",
            Self::Compilations => "compilation",
            Self::AppearsOn => "appears_on",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Release {
    pub album: Card,
    /// A year, month or day, such as "2026", "2026-05" or "2026-05-01".
    pub date: Option<String>,
}

impl SpotifyClient {
    /// Loads up to 50 artists the user plays most.
    pub async fn top_artists(&self, range: TimeRange) -> Result<Vec<Card>> {
        let range = range.as_str();
        let load = async {
            let query = [("time_range", range), ("limit", TOP_LIMIT)];
            let page: wire::Paging<wire::Artist> = self.get("/me/top/artists", &query).await?;
            Ok(views::present(page.items, views::artist_card))
        };
        self.cached_for(LONG_LIFETIME, |cache| &mut cache.top_artists, range, load)
            .await
    }

    /// Loads up to 50 songs the user plays most.
    pub async fn top_tracks(&self, range: TimeRange) -> Result<Vec<Track>> {
        let range = range.as_str();
        let load = async {
            let query = [("time_range", range), ("limit", TOP_LIMIT)];
            let page: wire::Paging<wire::Track> = self.get("/me/top/tracks", &query).await?;
            Ok(views::present(page.items, views::track))
        };
        self.cached_for(LONG_LIFETIME, |cache| &mut cache.top_tracks, range, load)
            .await
    }

    /// Loads recent releases by artists the user plays most or follows, newest first. Fails only if
    /// it finds nothing and a request failed.
    pub async fn recent_releases(&self) -> Result<Vec<Release>> {
        let background = self.in_background();
        let since = (Utc::now() - TimeDelta::days(RECENT_DAYS))
            .format("%Y-%m-%d")
            .to_string();
        let mut found: Vec<Release> = Vec::new();
        let mut seen = HashSet::new();
        let mut failure = None;
        'artists: for artist in background.favourite_artists().await? {
            for group in ["album", "single"] {
                match background.releases(&artist.id, group, 0).await {
                    Ok(page) => found.extend(page.items.into_iter().filter(|release| {
                        release.date.as_ref().is_some_and(|date| *date >= since)
                            && seen.insert(release.album.id.clone())
                    })),
                    Err(error) => {
                        let stop = matches!(
                            error.kind,
                            ErrorKind::RateLimited
                                | ErrorKind::QuotaExceeded
                                | ErrorKind::NotSignedIn
                        );
                        failure = Some(error);
                        if stop {
                            break 'artists;
                        }
                    }
                }
            }
        }
        if let Some(error) = failure
            && found.is_empty()
        {
            return Err(error);
        }
        found.sort_by(|a, b| b.date.cmp(&a.date));
        Ok(found)
    }

    /// Returns the artists the user plays most, then followed ones if there are too few.
    async fn favourite_artists(&self) -> Result<Vec<Card>> {
        let top = self.top_artists(TimeRange::HalfYear).await;
        let top_failed = top.is_err();
        let mut artists = top.unwrap_or_default();
        if artists.len() < RELEASE_ARTISTS {
            match self.followed_page(None).await {
                Ok(page) => {
                    let known: HashSet<_> = artists.iter().map(|card| card.id.clone()).collect();
                    let followed = views::present(page.items, views::artist_card);
                    artists.extend(
                        followed
                            .into_iter()
                            .filter(|card| !known.contains(&card.id)),
                    );
                }
                Err(error) if top_failed => return Err(error),
                Err(_) => {}
            }
        }
        artists.truncate(RELEASE_ARTISTS);
        Ok(artists)
    }

    /// Loads ten albums from the last two weeks, by any artist.
    pub async fn new_albums(&self, offset: u32) -> Result<Page<Card>> {
        let key = offset.to_string();
        let load = async {
            let query = [
                ("q", "tag:new"),
                ("type", "album"),
                ("limit", SEARCH_LIMIT),
                ("offset", &key),
            ];
            let found: wire::Search = self.get("/search", &query).await?;
            let paging = found.albums.unwrap_or_default();
            Ok(views::page(paging, offset, views::album_card))
        };
        self.cached_for(LONG_LIFETIME, |cache| &mut cache.new_albums, &key, load)
            .await
    }

    /// Finds up to ten playlists by an artist's name. Leaves out Spotify's own, which this app
    /// can't open.
    pub async fn artist_playlists(&self, artist_name: &str) -> Result<Vec<Card>> {
        let name: String = artist_name.trim().chars().take(MAX_NAME_CHARS).collect();
        if name.is_empty() {
            return Err(invalid("Choose an artist."));
        }
        let load = async {
            let query = [
                ("q", name.as_str()),
                ("type", "playlist"),
                ("limit", SEARCH_LIMIT),
            ];
            let (found, me) =
                tokio::join!(self.get::<wire::Search>("/search", &query), self.profile());
            let me = me.ok().map(|profile| profile.id);
            let playlists = found?.playlists.and_then(|page| page.items);
            Ok(views::present(playlists, |playlist| {
                let owner = playlist.owner.as_ref()?.id.as_deref()?;
                if owner.eq_ignore_ascii_case("spotify") {
                    return None;
                }
                views::playlist_card(playlist, me.as_deref())
            }))
        };
        self.cached_for(
            LONG_LIFETIME,
            |cache| &mut cache.artist_playlists,
            &name,
            load,
        )
        .await
    }

    /// Finds up to ten songs by an artist. The order is Spotify's and says nothing about plays.
    pub async fn artist_songs(&self, id: &str, name: &str) -> Result<Vec<Track>> {
        let id = ids::id(id)?;
        // A quote would end the name early.
        let name: String = name.chars().filter(|c| *c != '"').collect();
        let name: String = name.trim().chars().take(MAX_NAME_CHARS).collect();
        if name.is_empty() {
            return Ok(Vec::new());
        }
        let load = async {
            let query = [
                ("q", &*format!("artist:\"{name}\"")),
                ("type", "track"),
                ("limit", SEARCH_LIMIT),
            ];
            let found: wire::Search = self.get("/search", &query).await?;
            let songs = found.tracks.and_then(|page| page.items);
            let mut songs = views::present(songs, views::track);
            // Other artists can have the same name.
            songs.retain(|song| song.artists.iter().any(|a| a.id.as_deref() == Some(id)));
            Ok(songs)
        };
        self.cached_for(LONG_LIFETIME, |cache| &mut cache.artist_songs, id, load)
            .await
    }

    /// Loads up to ten releases of one kind.
    pub async fn artist_releases(
        &self,
        id: &str,
        group: ReleaseGroup,
        offset: u32,
    ) -> Result<Page<Release>> {
        self.releases(id, group.as_str(), offset).await
    }

    async fn releases(&self, id: &str, group: &str, offset: u32) -> Result<Page<Release>> {
        let path = format!("/artists/{}/albums", ids::id(id)?);
        let key = format!("{id}/{group}/{offset}");
        let load = async {
            let query = [
                ("include_groups", group),
                ("limit", &RELEASES_PER_PAGE.to_string()),
                ("offset", &offset.to_string()),
            ];
            let paging = self.get(&path, &query).await?;
            Ok(views::page(paging, offset, release))
        };
        self.cached_for(LONG_LIFETIME, |cache| &mut cache.releases, &key, load)
            .await
    }
}

fn release(album: wire::Album) -> Option<Release> {
    let date = album.release_date.clone();
    // Spotify sends "0000" for unknown dates.
    let date = date.filter(|date| date.len() >= 4 && !date.starts_with("0000"));
    Some(Release {
        album: views::album_card(album)?,
        date,
    })
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::super::testing::{Reply, Request, Server, signed_in};
    use super::*;

    /// Answers with an artist's releases that have the given dates.
    fn listing(request: &Request, dates: &[&str]) -> Reply {
        let offset: usize = request.query("offset").parse().unwrap();
        let limit: usize = request.query("limit").parse().unwrap();
        let group = request.query("include_groups");
        let artist = request.path.split('/').nth(2).unwrap();
        let items: Vec<Value> = dates
            .iter()
            .enumerate()
            .skip(offset)
            .take(limit)
            .map(|(index, date)| {
                json!({"id": format!("{artist}{group}{index}"), "release_date": date})
            })
            .collect();
        let next = (offset + items.len() < dates.len()).then_some("more");
        Reply::json(&json!({"items": items, "total": dates.len(), "next": next}).to_string())
    }

    fn days_ago(days: i64) -> String {
        let date = Utc::now() - TimeDelta::days(days);
        date.format("%Y-%m-%d").to_string()
    }

    #[tokio::test]
    async fn recent_releases_are_sorted_and_cached() {
        let server = Server::api(|request| match request.path.as_str() {
            "/me/top/artists" => Reply::json(r#"{"items":[{"id":"a"}]}"#),
            "/me/following" => Reply::json(r#"{"artists":{"items":[{"id":"a"},{"id":"b"}]}}"#),
            "/artists/a/albums" if request.query("include_groups") == "album" => {
                Reply::new(403, "")
            }
            "/artists/a/albums" => listing(request, &[&days_ago(30), &days_ago(400)]),
            _ => listing(request, &[&days_ago(3)]),
        })
        .await;
        let client = signed_in(&server);

        let releases = client.recent_releases().await.unwrap();

        let ids: Vec<_> = releases.iter().map(|r| r.album.id.as_str()).collect();
        assert_eq!(ids, ["balbum0", "bsingle0", "asingle0"]);
        let before = server.api_requests().len();
        client.releases("b", "album", 0).await.unwrap();
        assert_eq!(server.api_requests().len(), before);
    }

    #[tokio::test]
    async fn recent_releases_stop_at_a_limit() {
        let server = Server::api(|request| match request.path.as_str() {
            "/me/top/artists" => Reply::json(r#"{"items":[{"id":"a"},{"id":"b"}]}"#),
            "/me/following" => Reply::new(403, ""),
            _ => Reply::new(429, "").retry_after(1),
        })
        .await;

        let error = signed_in(&server).recent_releases().await.unwrap_err();

        assert_eq!(error.kind, ErrorKind::RateLimited);
        assert_eq!(server.api_requests().len(), 3);
    }

    #[tokio::test]
    async fn artist_songs_leave_out_others_with_the_same_name() {
        let server = Server::api(|_| {
            let song = |uri: &str, artist: &str| {
                json!({"uri": format!("spotify:track:{uri}"), "artists": [{"id": artist, "name": "Muse"}]})
            };
            let items = [song("a", "one"), song("b", "two"), song("c", "one")];
            Reply::json(&json!({"tracks": {"items": items}}).to_string())
        })
        .await;
        let client = signed_in(&server);

        let songs = client.artist_songs("one", "Mu\"se").await.unwrap();
        client.artist_songs("one", "Muse").await.unwrap();

        let uris: Vec<_> = songs.iter().map(|song| song.uri.as_str()).collect();
        assert_eq!(uris, ["spotify:track:a", "spotify:track:c"]);
        let requests = server.api_requests();
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].query("q"), "artist:\"Muse\"");
        assert_eq!(requests[0].query("limit"), "10");
    }

    #[tokio::test]
    async fn releases_load_by_group() {
        let server = Server::api(|request| listing(request, &["2020"; 12])).await;
        let client = signed_in(&server);

        let load = |offset| client.artist_releases("a", ReleaseGroup::AppearsOn, offset);
        let first = load(0).await.unwrap();
        let second = load(10).await.unwrap();

        assert_eq!((first.total, first.next_offset), (12, Some(10)));
        assert_eq!(second.next_offset, None);
        assert_eq!(second.items[1].album.id, "aappears_on11");
    }

    #[tokio::test]
    async fn artist_playlists_leave_out_spotifys_own() {
        let server = Server::api(|request| {
            if request.path == "/me" {
                return Reply::new(403, "");
            }
            let items = json!([
                null,
                {"id": "own", "owner": {"id": "spotify"}},
                {"id": "unknown"},
                {"id": "fan", "owner": {"id": "someone"}}
            ]);
            Reply::json(&json!({"playlists": {"items": items}}).to_string())
        })
        .await;

        let found = signed_in(&server).artist_playlists(" Muse ").await.unwrap();

        let ids: Vec<_> = found.iter().map(|card| card.id.as_str()).collect();
        assert_eq!(ids, ["fan"]);
        let requests = server.api_requests();
        let search = requests.iter().find(|r| r.path == "/search").unwrap();
        assert_eq!(search.query("q"), "Muse");
    }

    #[tokio::test]
    async fn top_lists_are_kept_for_each_time_range() {
        let server = Server::api(|request| {
            let id = request.query("time_range").replace('_', "");
            Reply::json(&json!({"items": [{"id": id, "name": "A"}]}).to_string())
        })
        .await;
        let client = signed_in(&server);

        for _ in 0..2 {
            let month = client.top_artists(TimeRange::Month).await.unwrap();
            let year = client.top_artists(TimeRange::Year).await.unwrap();
            assert_eq!(month[0].id, "shortterm");
            assert_eq!(year[0].id, "longterm");
        }

        assert_eq!(server.api_requests().len(), 2);
    }
}
