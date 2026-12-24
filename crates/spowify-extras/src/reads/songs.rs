//! Playlists, radios and the details of their songs.

use std::collections::{HashMap, HashSet};

use librespot_protocol::context::Context;
use librespot_protocol::extended_metadata::BatchedExtensionResponse;
use librespot_protocol::extension_kind::ExtensionKind;
use librespot_protocol::metadata;
use librespot_protocol::playlist4_external::SelectedListContent;
use protobuf::Message;
use spowify_core::model::{ImageSize, NamedRef, Track};
use spowify_core::spotify::{Card, CardKind, Page, PlaylistAbout};

use super::json::{self, best, card};
use crate::error::{Error, Result};
use crate::extras::Connected;
use crate::link::{Call, Link};

const IMAGES: &str = "https://i.scdn.co/image/";
const PAGE: usize = 50;
/// How many songs of a radio to load.
const RADIO_LIMIT: usize = 100;

pub struct Playlist {
    pub card: Card,
    /// The URIs of all entries, including those that aren't songs.
    entries: Vec<String>,
}

pub async fn playlist(live: &Connected<impl Link>, id: &str) -> Result<Playlist> {
    let bytes = live.call(Call::Playlist(id.to_owned())).await?;
    parse_playlist(id, &bytes)
}

fn parse_playlist(id: &str, bytes: &[u8]) -> Result<Playlist> {
    let list = SelectedListContent::parse_from_bytes(bytes).map_err(|_| Error::BadAnswer)?;
    let about = list.attributes.as_ref().ok_or(Error::BadAnswer)?;
    let mut pictures: Vec<ImageSize> = about
        .picture_size
        .iter()
        .filter(|picture| picture.url().starts_with("https://"))
        .map(|picture| ImageSize {
            url: picture.url().to_owned(),
            side: match picture.target_name() {
                "small" => 60,
                "large" => 640,
                _ => 300,
            },
        })
        .collect();
    if pictures.is_empty() && !about.picture().is_empty() {
        pictures.push(ImageSize {
            url: format!("{IMAGES}{}", hex(about.picture())),
            side: 0,
        });
    }
    // Spotify's own playlists name their picture here.
    if pictures.is_empty() {
        let named = about.format_attributes.iter();
        pictures.extend(
            named
                .filter(|attribute| attribute.key() == "image_url")
                .filter(|attribute| attribute.value().starts_with("https://"))
                .map(|attribute| ImageSize {
                    url: attribute.value().to_owned(),
                    side: 0,
                }),
        );
    }
    let uri = format!("spotify:playlist:{id}");
    let mut card = card(CardKind::Playlist, uri, about.name().to_owned(), pictures);
    card.subtitle = list.owner_username().to_owned();
    card.song_count = u32::try_from(list.length()).ok();
    card.playlist = Some(PlaylistAbout {
        owner: list.owner_username().to_owned(),
        owner_id: list.owner_username().to_owned(),
        description: about.description().to_owned(),
        collaborative: about.collaborative(),
        ..PlaylistAbout::default()
    });
    let contents = list.contents.as_ref();
    let entries = contents.map_or(&[][..], |contents| &contents.items);
    Ok(Playlist {
        card,
        entries: entries.iter().map(|item| item.uri().to_owned()).collect(),
    })
}

/// Loads the songs of the entries from `offset`.
pub async fn page(
    live: &Connected<impl Link>,
    playlist: &Playlist,
    offset: u32,
) -> Result<Page<Track>> {
    let start = (offset as usize).min(playlist.entries.len());
    let end = (start + PAGE).min(playlist.entries.len());
    let uris = playlist.entries[start..end]
        .iter()
        .filter(|uri| uri.starts_with("spotify:track:"));
    let items = details(live, uris.cloned().collect()).await?;
    // Spotify may send only the first part of a very long playlist.
    let more = end < playlist.entries.len();
    Ok(Page {
        items,
        total: playlist.card.song_count.unwrap_or(0),
        next_offset: more.then(|| u32::try_from(end).ok()).flatten(),
    })
}

/// Loads the songs with these URIs in their order, leaving out any that Spotify has no details for.
async fn details(live: &Connected<impl Link>, uris: Vec<String>) -> Result<Vec<Track>> {
    let mut found = HashMap::new();
    for batch in uris.chunks(PAGE) {
        let bytes = live.call(Call::Songs(batch.to_vec())).await?;
        let response =
            BatchedExtensionResponse::parse_from_bytes(&bytes).map_err(|_| Error::BadAnswer)?;
        let songs = response
            .extended_metadata
            .iter()
            .filter(|group| group.extension_kind.enum_value() == Ok(ExtensionKind::TRACK_V4))
            .flat_map(|group| &group.extension_data);
        for song in songs {
            let Some(data) = song.extension_data.as_ref() else {
                continue;
            };
            let details = metadata::Track::parse_from_bytes(&data.value);
            if let Ok(details) = details
                && !details.name().is_empty()
            {
                found.insert(song.entity_uri.clone(), track(&song.entity_uri, &details));
            }
        }
    }
    if found.is_empty() && !uris.is_empty() {
        return Err(Error::BadAnswer);
    }
    Ok(uris
        .iter()
        .filter_map(|uri| found.get(uri).cloned())
        .collect())
}

fn track(uri: &str, details: &metadata::Track) -> Track {
    let named = |kind: &str, gid: &[u8], name: &str| -> NamedRef {
        let uri = base62(gid).map(|id| format!("spotify:{kind}:{id}"));
        json::named(uri, name.to_owned())
    };
    let album = details.album.as_ref();
    let covers: Vec<ImageSize> = album
        .and_then(|album| album.cover_group.as_ref())
        .into_iter()
        .flat_map(|group| &group.image)
        .filter(|image| !image.file_id().is_empty())
        .map(|image| ImageSize {
            url: format!("{IMAGES}{}", hex(image.file_id())),
            side: u32::try_from(image.width()).unwrap_or(0),
        })
        .collect();
    Track {
        id: uri.rsplit(':').next().map(str::to_owned),
        uri: uri.to_owned(),
        name: details.name().to_owned(),
        duration_ms: u64::try_from(details.duration()).unwrap_or(0),
        explicit: details.explicit(),
        playable: true,
        artists: details
            .artist
            .iter()
            .map(|artist| named("artist", artist.gid(), artist.name()))
            .collect(),
        album: album.map(|album| named("album", album.gid(), album.name())),
        image_url: best(&covers),
        image_sizes: covers,
    }
}

/// Splits a URI into the kind and ID that a radio can start from.
pub fn seed(uri: &str) -> Result<(&str, &str)> {
    let mut parts = uri.split(':');
    match (parts.next(), parts.next(), parts.next(), parts.next()) {
        (
            Some("spotify"),
            Some(kind @ ("track" | "artist" | "album" | "playlist")),
            Some(id),
            None,
        ) => Ok((kind, json::id(id)?)),
        _ => Err(Error::InvalidId),
    }
}

pub async fn radio(live: &Connected<impl Link>, (kind, id): (&str, &str)) -> Result<Vec<Track>> {
    let station = format!("spotify:station:{kind}:{id}");
    let bytes = live.call(Call::Station(station)).await?;
    let context = Context::parse_from_bytes(&bytes).map_err(|_| Error::BadAnswer)?;
    // A song's radio starts with the song, which Spotify leaves out.
    let first = (kind == "track").then(|| format!("spotify:track:{id}"));
    let songs = context
        .pages
        .iter()
        .flat_map(|page| &page.tracks)
        .filter_map(|track| match track.uri() {
            "" => base62(track.gid()).map(|id| format!("spotify:track:{id}")),
            uri => Some(uri.to_owned()),
        })
        .filter(|uri| uri.starts_with("spotify:track:"));
    let mut seen = HashSet::new();
    let uris: Vec<String> = first
        .into_iter()
        .chain(songs)
        .filter(|uri| seen.insert(uri.clone()))
        .take(RADIO_LIMIT)
        .collect();
    if uris.is_empty() {
        return Err(Error::NotFound);
    }
    details(live, uris).await
}

fn base62(gid: &[u8]) -> Option<String> {
    librespot_core::SpotifyId::from_raw(gid)
        .ok()?
        .to_base62()
        .ok()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}
