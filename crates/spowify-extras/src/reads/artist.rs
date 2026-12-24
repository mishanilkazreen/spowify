//! Artist pages and play counts.

use std::collections::HashMap;

use serde_json::{Value, json};
use spowify_core::model::Track;
use spowify_core::spotify::{Card, CardKind};

use super::json::{best, card, data, list, named, number, pictures, text};
use crate::error::{Error, Result};
use crate::extras::Connected;
use crate::link::{Call, Link};
use crate::pathfinder::query;

const OVERVIEW_HASH: &str = "4bc52527bb77a5f8bbb9afe491e9aa725698d29ab73bff58d49169ee29800167";
const ALBUM_HASH: &str = "b9bfabef66ed756e5e13f68a942deb60bd4125ec1f1be8cc42769dc0259b4b10";
const ALBUM_PAGE: usize = 50;
/// Stops an album whose pages never end.
const ALBUM_LIMIT: usize = 1000;

#[derive(Debug, Clone, PartialEq)]
pub struct Artist {
    pub name: String,
    pub monthly_listeners: Option<u64>,
    pub followers: Option<u64>,
    /// The place among all artists, if Spotify ranks them.
    pub world_rank: Option<u32>,
    /// May contain HTML.
    pub biography: Option<String>,
    pub header_url: Option<String>,
    pub top_cities: Vec<City>,
    pub popular: Vec<PopularSong>,
    pub related: Vec<Card>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct City {
    pub name: String,
    /// A two-letter country code.
    pub country: Option<String>,
    pub listeners: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PopularSong {
    pub track: Track,
    pub plays: Option<u64>,
}

pub async fn artist(live: &Connected<impl Link>, id: &str) -> Result<Artist> {
    let variables = json!({
        "uri": format!("spotify:artist:{id}"),
        "locale": "",
        "includePrerelease": true,
    });
    let query = query("queryArtistOverview", OVERVIEW_HASH, variables);
    parse_artist(&live.call(Call::Query(query)).await?)
}

fn parse_artist(bytes: &[u8]) -> Result<Artist> {
    let artist = data(bytes, "/data/artistUnion")?;
    let header = ["/visuals/headerImage/sources", "/headerImage/data/sources"]
        .iter()
        .find_map(|pointer| {
            let sizes = pictures(&artist, pointer);
            sizes.into_iter().max_by_key(|size| size.side)
        });
    let rank = number(&artist, "/stats/worldRank").filter(|rank| *rank > 0);
    Ok(Artist {
        name: text(&artist, "/profile/name").ok_or(Error::BadAnswer)?,
        monthly_listeners: number(&artist, "/stats/monthlyListeners"),
        followers: number(&artist, "/stats/followers"),
        world_rank: rank.and_then(|rank| rank.try_into().ok()),
        biography: text(&artist, "/profile/biography/text"),
        header_url: header.map(|size| size.url),
        top_cities: list(&artist, "/stats/topCities/items")
            .iter()
            .filter_map(city)
            .collect(),
        popular: list(&artist, "/discography/topTracks/items")
            .iter()
            .filter_map(|item| popular(item.get("track")?))
            .collect(),
        related: list(&artist, "/relatedContent/relatedArtists/items")
            .iter()
            .filter_map(related)
            .collect(),
    })
}

fn city(item: &Value) -> Option<City> {
    Some(City {
        name: text(item, "/city")?,
        country: text(item, "/country"),
        listeners: number(item, "/numberOfListeners")?,
    })
}

fn popular(track: &Value) -> Option<PopularSong> {
    let uri = text(track, "/uri")?;
    let covers = pictures(track, "/albumOfTrack/coverArt/sources");
    let artists = list(track, "/artists/items")
        .iter()
        .filter_map(|artist| Some(named(text(artist, "/uri"), text(artist, "/profile/name")?)));
    let album =
        text(track, "/albumOfTrack/name").map(|name| named(text(track, "/albumOfTrack/uri"), name));
    Some(PopularSong {
        plays: number(track, "/playcount"),
        track: Track {
            id: uri.rsplit(':').next().map(str::to_owned),
            name: text(track, "/name")?,
            duration_ms: number(track, "/duration/totalMilliseconds").unwrap_or(0),
            explicit: text(track, "/contentRating/label").as_deref() == Some("EXPLICIT"),
            playable: track["playability"]["playable"].as_bool() != Some(false),
            artists: artists.collect(),
            album,
            image_url: best(&covers),
            image_sizes: covers,
            uri,
        },
    })
}

fn related(artist: &Value) -> Option<Card> {
    let portraits = pictures(artist, "/visuals/avatarImage/sources");
    let name = text(artist, "/profile/name")?;
    Some(card(
        CardKind::Artist,
        text(artist, "/uri")?,
        name,
        portraits,
    ))
}

pub async fn album_plays(live: &Connected<impl Link>, id: &str) -> Result<HashMap<String, u64>> {
    let mut plays = HashMap::new();
    let mut offset = 0;
    loop {
        let variables = json!({
            "uri": format!("spotify:album:{id}"),
            "locale": "",
            "offset": offset,
            "limit": ALBUM_PAGE,
        });
        let query = query("getAlbum", ALBUM_HASH, variables);
        let bytes = live.call(Call::Query(query)).await?;
        let songs = data(&bytes, "/data/albumUnion/tracksV2")?;
        let rows = list(&songs, "/items");
        plays.extend(
            rows.iter().filter_map(|row| {
                Some((text(row, "/track/uri")?, number(row, "/track/playcount")?))
            }),
        );
        offset += rows.len();
        let total = number(&songs, "/totalCount").unwrap_or(0);
        if rows.is_empty() || offset as u64 >= total || offset >= ALBUM_LIMIT {
            return Ok(plays);
        }
    }
}
