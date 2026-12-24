//! Home's personal shelves and new releases.

use serde_json::{Value, json};
use spowify_core::error::Result as CoreResult;
use spowify_core::spotify::{AlbumKind, Card, CardKind, PlaylistAbout, Release};

use super::json::{card, data, list, named, pictures, text};
use crate::error::{Error, Result};
use crate::extras::Connected;
use crate::link::{Call, Link};
use crate::pathfinder::query;

const SECTION_HASH: &str = "eb3fba2d388cf4fc4d696b1757a58584e9538a3b515ea742e9cc9465807340be";
const MADE_FOR_YOU: &str = "spotify:section:0JQ5DAUnp4wcj0bCb3wh3S";
const TOP_MIXES: &str = "spotify:section:0JQ5DAnM3wGh0gz1MXnu89";
const RELEASES_HASH: &str = "d889c8c936ab192af8ced595427f5ba2acdf63478fdc0a181c8d477f8322630e";
/// Spotify's DJ looks like a playlist but can't be played as one.
const DJ: &str = "spotify:playlist:37i9dQZF1EYkqdzj48dyYq";

#[derive(Debug, Clone, PartialEq)]
pub struct Home {
    pub made_for_you: Vec<Card>,
    /// Empty if Spotify has none or they couldn't be loaded.
    pub top_mixes: Vec<Card>,
}

pub async fn home(
    live: &Connected<impl Link>,
    web_token: impl Future<Output = CoreResult<String>>,
) -> Result<Home> {
    let token = web_token.await.map_err(Error::Web)?;
    let country = live.link.country();
    let zone = iana_time_zone::get_timezone().unwrap_or_else(|_| "UTC".to_owned());
    let section = async |uri: &str| {
        let variables = json!({
            "uri": uri,
            "country": country,
            "timeZone": zone,
            "sp_t": token,
            "sectionItemsLimit": 20,
            "sectionItemsOffset": 0,
        });
        let query = query("homeSection", SECTION_HASH, variables);
        parse_section(&live.call(Call::Query(query)).await?)
    };
    let made_for_you = section(MADE_FOR_YOU).await?;
    let top_mixes = section(TOP_MIXES).await.unwrap_or_default();
    Ok(Home {
        made_for_you,
        top_mixes,
    })
}

fn parse_section(bytes: &[u8]) -> Result<Vec<Card>> {
    let sections = data(bytes, "/data/homeSections/sections")?;
    let sections = sections.as_array().filter(|sections| !sections.is_empty());
    let cards = sections
        .ok_or(Error::BadAnswer)?
        .iter()
        .flat_map(|section| list(section, "/sectionItems/items"))
        .filter_map(|item| playlist_card(item.pointer("/content/data")?))
        .collect();
    Ok(cards)
}

fn playlist_card(playlist: &Value) -> Option<Card> {
    let uri = text(playlist, "/uri").filter(|uri| uri.starts_with("spotify:playlist:"))?;
    if uri == DJ {
        return None;
    }
    let covers = list(playlist, "/images/items")
        .iter()
        .flat_map(|image| pictures(image, "/sources"))
        .collect();
    let owner = text(playlist, "/ownerV2/data/name").unwrap_or_default();
    let owner_uri = text(playlist, "/ownerV2/data/uri").unwrap_or_default();
    let mut card = card(CardKind::Playlist, uri, text(playlist, "/name")?, covers);
    card.subtitle.clone_from(&owner);
    card.playlist = Some(PlaylistAbout {
        owner,
        owner_id: owner_uri.rsplit(':').next().unwrap_or_default().to_owned(),
        description: text(playlist, "/description").unwrap_or_default(),
        ..PlaylistAbout::default()
    });
    Some(card)
}

pub async fn new_releases(live: &Connected<impl Link>) -> Result<Vec<Release>> {
    let variables = json!({
        "offset": 0,
        "limit": 50,
        "onlyUnPlayedItems": false,
        "includedContentTypes": ["ALBUM"],
        "includeEpisodeContentRatingsV2": false,
    });
    let query = query("queryWhatsNewFeed", RELEASES_HASH, variables);
    parse_releases(&live.call(Call::Query(query)).await?)
}

fn parse_releases(bytes: &[u8]) -> Result<Vec<Release>> {
    let feed = data(bytes, "/data/whatsNewFeedItems/items")?;
    let items = feed.as_array().ok_or(Error::BadAnswer)?;
    let mut releases: Vec<Release> = items
        .iter()
        .filter_map(|item| release(item.pointer("/content/data")?))
        .collect();
    // Dates such as "2026-05" and "2026-05-01" sort as text. Those without one go last.
    releases.sort_by(|a, b| b.date.cmp(&a.date));
    Ok(releases)
}

fn release(album: &Value) -> Option<Release> {
    let uri = text(album, "/uri").filter(|uri| uri.starts_with("spotify:album:"))?;
    let covers = pictures(album, "/coverArt/sources");
    let mut card = card(CardKind::Album, uri, text(album, "/name")?, covers);
    card.artists = list(album, "/artists/items")
        .iter()
        .filter_map(|artist| Some(named(text(artist, "/uri"), text(artist, "/profile/name")?)))
        .collect();
    let names: Vec<&str> = card.artists.iter().map(|a| a.name.as_str()).collect();
    card.subtitle = names.join(", ");
    card.album_kind = text(album, "/albumType").map(|kind| match kind.as_str() {
        "SINGLE" | "EP" => AlbumKind::Single,
        "COMPILATION" => AlbumKind::Compilation,
        _ => AlbumKind::Album,
    });
    let date = text(album, "/date/isoString").and_then(|iso| {
        let length = match text(album, "/date/precision").as_deref() {
            Some("YEAR") => 4,
            Some("MONTH") => 7,
            _ => 10,
        };
        iso.get(..length).map(str::to_owned)
    });
    card.release_year = date.as_deref().and_then(|d| d.get(..4)).map(str::to_owned);
    Some(Release { album: card, date })
}
