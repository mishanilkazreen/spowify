//! The types sent to the interface, and how they are built from Web API responses. They match
//! `src/lib/contract.ts`.

use serde::{Deserialize, Serialize};

use crate::model::{ImageSize, NamedRef, Track};

use super::wire;

/// The preferred cover width in pixels.
const COVER_WIDTH: u32 = 300;

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TrackRow {
    #[serde(flatten)]
    pub track: Track,
    pub added_at: Option<String>,
    /// The position in Spotify's list, including entries that are skipped here.
    pub position: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum CardKind {
    Album,
    Artist,
    Playlist,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum AlbumKind {
    Album,
    /// Spotify also calls EPs singles.
    Single,
    Compilation,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Card {
    pub kind: CardKind,
    pub id: String,
    pub uri: String,
    pub name: String,
    pub subtitle: String,
    pub image_url: Option<String>,
    /// Every size of the picture, if known. Only the native interface uses this.
    #[serde(skip)]
    pub image_sizes: Vec<ImageSize>,
    /// True for playlists the user can add tracks to.
    pub editable: bool,
    /// True for playlists the user created, not ones shared with them.
    pub owned: bool,
    /// Only known for playlists, and not for all of them.
    pub song_count: Option<u32>,
    /// Only known for albums.
    pub album_kind: Option<AlbumKind>,
    /// Only known for albums.
    pub release_year: Option<String>,
    /// The album's artists. Only the native interface uses this.
    #[serde(skip)]
    pub artists: Vec<NamedRef>,
    /// Only known for playlists. Only the native interface uses this.
    #[serde(skip)]
    pub playlist: Option<PlaylistAbout>,
}

/// What Spotify's playlist lists say about a playlist, besides its card.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PlaylistAbout {
    pub owner: String,
    /// Spotify escapes this like HTML.
    pub description: String,
    pub public: bool,
    /// Changes whenever the playlist does. Empty if unknown.
    pub snapshot_id: String,
}

/// A song from the listening history.
#[derive(Debug, Clone, PartialEq)]
pub struct HeardTrack {
    pub track: Track,
    /// The time in RFC 3339 format.
    pub played_at: Option<String>,
    /// The URI of the album, playlist or artist it was played from.
    pub context_uri: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Page<T> {
    pub items: Vec<T>,
    pub total: u32,
    pub next_offset: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Profile {
    pub id: String,
    pub name: String,
    pub image_url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AlbumDetail {
    pub card: Card,
    pub artists: Vec<NamedRef>,
    pub release_date: Option<String>,
    pub tracks: Page<Track>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ArtistDetail {
    pub card: Card,
    pub albums: Page<Card>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaylistDetail {
    pub card: Card,
    pub description: String,
    pub owner_name: String,
    pub editable: bool,
    pub public: bool,
    pub snapshot_id: String,
    /// `None` when Spotify doesn't let this app read the tracks.
    pub tracks: Option<Page<TrackRow>>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchResults {
    pub tracks: Vec<Track>,
    pub albums: Vec<Card>,
    pub artists: Vec<Card>,
    pub playlists: Vec<Card>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HomeFeed {
    pub recent_tracks: Vec<Track>,
    pub top_tracks: Vec<Track>,
    pub top_artists: Vec<Card>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Device {
    pub id: Option<String>,
    pub name: String,
    pub kind: String,
    pub active: bool,
    pub restricted: bool,
    pub is_this_app: bool,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum PlayRequest {
    Context {
        uri: String,
        offset_uri: Option<String>,
    },
    Tracks {
        uris: Vec<String>,
        start_index: usize,
    },
}

/// Builds a page and skips null or unusable items.
pub(super) fn page<W, T>(
    paging: wire::Paging<W>,
    offset: u32,
    mut convert: impl FnMut(W) -> Option<T>,
) -> Page<T> {
    positioned_page(paging, offset, |_, item| convert(item))
}

/// Builds a page like [`page`], and also passes each item's position in Spotify's list to
/// `convert`.
pub(super) fn positioned_page<W, T>(
    paging: wire::Paging<W>,
    offset: u32,
    mut convert: impl FnMut(u32, W) -> Option<T>,
) -> Page<T> {
    let raw = paging.items.unwrap_or_default();
    // Spotify's offsets include the skipped items.
    let count = u32::try_from(raw.len()).unwrap_or(u32::MAX);
    let end = offset.saturating_add(count);
    Page {
        total: paging.total.unwrap_or(end),
        next_offset: (paging.next.is_some() && count > 0).then_some(end),
        items: raw
            .into_iter()
            .zip(0_u32..)
            .filter_map(|(item, index)| convert(offset.saturating_add(index), item?))
            .collect(),
    }
}

pub(super) fn present<W, T>(
    items: Option<Vec<Option<W>>>,
    convert: impl FnMut(W) -> Option<T>,
) -> Vec<T> {
    items
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(convert)
        .collect()
}

pub(super) fn image_url(images: Option<Vec<wire::Image>>) -> Option<String> {
    images
        .into_iter()
        .flatten()
        .filter(|image| image.url.is_some())
        .min_by_key(|image| {
            image
                .width
                .map_or(u32::MAX, |width| width.abs_diff(COVER_WIDTH))
        })
        .and_then(|image| image.url)
}

fn image_sizes(images: Option<&[wire::Image]>) -> Vec<ImageSize> {
    images
        .unwrap_or_default()
        .iter()
        .filter_map(|image| {
            Some(ImageSize {
                url: image.url.clone()?,
                side: image.width?.min(image.height?),
            })
        })
        .collect()
}

fn artist_refs(artists: Option<Vec<Option<wire::Artist>>>) -> Vec<NamedRef> {
    present(artists, |artist| {
        Some(NamedRef {
            id: artist.id,
            uri: artist.uri,
            name: artist.name?,
        })
    })
}

pub(super) fn track(track: wire::Track) -> Option<Track> {
    let uri = track.uri?;
    let local = track.is_local.unwrap_or(false) || uri.starts_with("spotify:local:");
    let (album, album_images) = match track.album.map(|album| *album) {
        Some(album) => {
            let named = album.name.map(|name| NamedRef {
                id: album.id,
                uri: album.uri,
                name,
            });
            (named, album.images)
        }
        None => (None, None),
    };
    let images = album_images.or(track.images);
    Some(Track {
        id: track.id,
        name: track.name.unwrap_or_default(),
        duration_ms: track.duration_ms.unwrap_or(0),
        explicit: track.explicit.unwrap_or(false),
        playable: !local && track.is_playable.unwrap_or(true),
        artists: artist_refs(track.artists),
        album,
        image_sizes: image_sizes(images.as_deref()),
        image_url: image_url(images),
        uri,
    })
}

fn card(
    kind: CardKind,
    id: Option<String>,
    uri: Option<String>,
    name: Option<String>,
    subtitle: String,
    images: Option<Vec<wire::Image>>,
) -> Option<Card> {
    let id = id?;
    let uri = uri.unwrap_or_else(|| {
        let segment = match kind {
            CardKind::Album => "album",
            CardKind::Artist => "artist",
            CardKind::Playlist => "playlist",
        };
        format!("spotify:{segment}:{id}")
    });
    Some(Card {
        kind,
        id,
        uri,
        name: name.unwrap_or_default(),
        subtitle,
        image_sizes: image_sizes(images.as_deref()),
        image_url: image_url(images),
        editable: false,
        owned: false,
        song_count: None,
        album_kind: None,
        release_year: None,
        artists: Vec::new(),
        playlist: None,
    })
}

pub(super) fn album_card(mut album: wire::Album) -> Option<Card> {
    let artists = artist_refs(album.artists.take());
    card_by(album, artists)
}

fn card_by(album: wire::Album, artists: Vec<NamedRef>) -> Option<Card> {
    let names: Vec<_> = artists.iter().map(|artist| artist.name.as_str()).collect();
    let album_kind = match album.album_type.as_deref() {
        Some("single") => AlbumKind::Single,
        Some("compilation") => AlbumKind::Compilation,
        _ => AlbumKind::Album,
    };
    let release_year = album.release_date.as_deref().and_then(year);
    let card = card(
        CardKind::Album,
        album.id,
        album.uri,
        album.name,
        names.join(", "),
        album.images,
    )?;
    Some(Card {
        album_kind: Some(album_kind),
        release_year,
        artists,
        ..card
    })
}

/// Returns the year of a release date, which can be a year, a month or a day.
fn year(release_date: &str) -> Option<String> {
    let year = release_date.split('-').next()?;
    // Spotify sends "0000" for unknown dates.
    let known = year.len() == 4 && year != "0000";
    known.then(|| year.to_owned())
}

/// Builds an album with its first page of tracks.
pub(super) fn album_detail(mut album: wire::Album) -> Option<AlbumDetail> {
    let paging = album.tracks.take().unwrap_or_default();
    let artists = artist_refs(album.artists.take());
    let release_date = album.release_date.clone();
    let card = card_by(album, artists.clone())?;
    Some(AlbumDetail {
        tracks: page(paging, 0, |track| album_track(&card, track)),
        card,
        artists,
        release_date,
    })
}

/// Builds a track from an album listing and adds the album, which Spotify leaves out.
pub(super) fn album_track(album: &Card, wire: wire::Track) -> Option<Track> {
    let mut track = track(wire)?;
    track.album = Some(NamedRef {
        id: Some(album.id.clone()),
        uri: Some(album.uri.clone()),
        name: album.name.clone(),
    });
    track.image_url.clone_from(&album.image_url);
    track.image_sizes.clone_from(&album.image_sizes);
    Some(track)
}

pub(super) fn artist_card(artist: wire::Artist) -> Option<Card> {
    card(
        CardKind::Artist,
        artist.id,
        artist.uri,
        artist.name,
        "Artist".into(),
        artist.images,
    )
}

/// Builds a playlist card. `me` is the user's id, used to check which playlists they can edit.
pub(super) fn playlist_card(playlist: wire::Playlist, me: Option<&str>) -> Option<Card> {
    let owner_id = playlist
        .owner
        .as_ref()
        .and_then(|owner| owner.id.as_deref());
    let owned = owner_id.is_some() && owner_id == me;
    let editable = playlist.collaborative.unwrap_or(false) || owned;
    let song_count = playlist.items.as_ref().and_then(|items| items.total);
    let owner = playlist.owner.and_then(|owner| owner.display_name);
    let about = PlaylistAbout {
        owner: owner.clone().unwrap_or_default(),
        description: playlist.description.unwrap_or_default(),
        public: playlist.public.unwrap_or(false),
        snapshot_id: playlist.snapshot_id.unwrap_or_default(),
    };
    let card = card(
        CardKind::Playlist,
        playlist.id,
        playlist.uri,
        playlist.name,
        owner.unwrap_or_else(|| "Playlist".into()),
        playlist.images,
    )?;
    Some(Card {
        editable,
        owned,
        song_count,
        playlist: Some(about),
        ..card
    })
}

pub(super) fn heard_track(play: wire::PlayHistory) -> Option<HeardTrack> {
    Some(HeardTrack {
        track: track(play.track?)?,
        played_at: play.played_at,
        context_uri: play.context.and_then(|context| context.uri),
    })
}

pub(super) fn saved_row(position: u32, saved: wire::SavedTrack) -> Option<TrackRow> {
    Some(TrackRow {
        track: track(saved.track?)?,
        added_at: saved.added_at,
        position,
    })
}

pub(super) fn playlist_row(position: u32, entry: wire::PlaylistEntry) -> Option<TrackRow> {
    let mut row = track(entry.item.or(entry.track)?)?;
    row.playable &= !entry.is_local.unwrap_or(false);
    Some(TrackRow {
        track: row,
        added_at: entry.added_at,
        position,
    })
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::super::testing::from_json;
    use super::*;

    const CONTRACT: &str = include_str!("../../../../src/lib/contract.ts");

    /// Returns the field names of an interface in contract.ts, including inherited ones.
    fn fields(interface: &str) -> Vec<String> {
        let declaration = CONTRACT
            .split("export interface ")
            .skip(1)
            .find(|block| {
                block
                    .split([' ', '<', '{'])
                    .next()
                    .is_some_and(|name| name == interface)
            })
            .unwrap_or_else(|| panic!("no interface {interface}"));
        let (header, body) = declaration.split_once('{').unwrap();
        let mut names = header
            .split_once("extends ")
            .map_or_else(Vec::new, |(_, parent)| fields(parent.trim()));
        for line in body.lines().take_while(|line| !line.starts_with('}')) {
            let line = line.trim();
            if let Some((name, _)) = line.split_once(':')
                && !line.starts_with("//")
            {
                names.push(name.trim_end_matches('?').to_owned());
            }
        }
        names.sort();
        names
    }

    fn assert_shape(interface: &str, value: impl Serialize) {
        let value: Value = serde_json::to_value(value).unwrap();
        let mut keys: Vec<_> = value.as_object().unwrap().keys().cloned().collect();
        keys.sort();
        assert_eq!(keys, fields(interface), "{interface}");
    }

    #[test]
    fn views_match_the_contract() {
        let entry = json!({"item": {"uri": "spotify:track:t1", "name": "One"}});
        let row = playlist_row(0, from_json(entry)).unwrap();
        let card = artist_card(from_json(json!({"id": "a1"}))).unwrap();
        let empty = || Page::<Card> {
            items: Vec::new(),
            total: 0,
            next_offset: None,
        };
        assert_shape("TrackRow", &row);
        assert_shape("Track", &row.track);
        assert_shape("Card", &card);
        assert_shape("Page", empty());
        assert_shape(
            "Profile",
            Profile {
                id: "u".into(),
                name: "n".into(),
                image_url: None,
            },
        );
        assert_shape(
            "AlbumDetail",
            AlbumDetail {
                card: card.clone(),
                artists: Vec::new(),
                release_date: None,
                tracks: Page {
                    items: Vec::new(),
                    total: 0,
                    next_offset: None,
                },
            },
        );
        assert_shape(
            "ArtistDetail",
            ArtistDetail {
                card: card.clone(),
                albums: empty(),
            },
        );
        assert_shape(
            "PlaylistDetail",
            PlaylistDetail {
                card: card.clone(),
                description: String::new(),
                owner_name: String::new(),
                editable: false,
                public: false,
                snapshot_id: String::new(),
                tracks: None,
            },
        );
        assert_shape("SearchResults", SearchResults::default());
        assert_shape("HomeFeed", HomeFeed::default());
        assert_shape(
            "Device",
            Device {
                id: None,
                name: String::new(),
                kind: String::new(),
                active: false,
                restricted: false,
                is_this_app: false,
            },
        );
        assert_eq!(serde_json::to_value(&card).unwrap()["kind"], "artist");
    }

    #[test]
    fn play_requests_read_as_the_contract_sends_them() {
        let context: PlayRequest = from_json(json!({
            "type": "context", "uri": "u", "offsetUri": "o"
        }));
        let tracks: PlayRequest = from_json(json!({
            "type": "tracks", "uris": ["a"], "startIndex": 0
        }));
        assert_eq!(
            context,
            PlayRequest::Context {
                uri: "u".into(),
                offset_uri: Some("o".into())
            }
        );
        assert_eq!(
            tracks,
            PlayRequest::Tracks {
                uris: vec!["a".into()],
                start_index: 0
            }
        );
    }

    #[test]
    fn offsets_advance_past_skipped_items() {
        let paging = from_json(json!({
            "total": 9,
            "next": "more",
            "items": [null, {"item": null}, {"item": {"uri": "spotify:track:t"}}]
        }));

        let page = positioned_page(paging, 3, playlist_row);

        assert_eq!(page.items.len(), 1);
        assert_eq!(page.items[0].position, 5);
        assert_eq!(page.total, 9);
        assert_eq!(page.next_offset, Some(6));
    }

    #[test]
    fn positions_count_the_entries_that_are_skipped() {
        let track = |id: &str| json!({"track": {"uri": format!("spotify:track:{id}")}});
        let paging = from_json(json!({"items": [track("a"), null, {"track": null}, track("b")]}));

        let page = positioned_page(paging, 100, saved_row);

        let positions: Vec<_> = page.items.iter().map(|row| row.position).collect();
        assert_eq!(positions, [100, 103]);
    }

    #[test]
    fn only_owned_and_collaborative_playlists_are_editable() {
        let card = |playlist: Value, me| playlist_card(from_json(playlist), me).expect("card");
        let editable = |playlist: Value, me| card(playlist, me).editable;
        let owned = json!({"id": "p", "owner": {"id": "me"}});
        let other = json!({"id": "p", "owner": {"id": "them"}});
        let shared = json!({"id": "p", "owner": {"id": "them"}, "collaborative": true});

        assert!(editable(owned.clone(), Some("me")));
        assert!(!editable(owned, None));
        assert!(!editable(other, Some("me")));
        assert!(editable(shared.clone(), Some("me")));
        assert!(card(json!({"id": "p", "owner": {"id": "me"}}), Some("me")).owned);
        assert!(!card(shared, Some("me")).owned);
        assert!(!editable(json!({"id": "p"}), None));
        assert!(
            !artist_card(from_json(json!({"id": "a"})))
                .expect("card")
                .editable
        );
    }

    #[test]
    fn album_cards_say_their_kind_and_year() {
        let card = |album: Value| album_card(from_json(album)).expect("card");

        let single = card(json!({"id": "a", "album_type": "single", "release_date": "2023-05-01"}));
        assert_eq!(single.album_kind, Some(AlbumKind::Single));
        assert_eq!(single.release_year.as_deref(), Some("2023"));
        let bare = card(json!({"id": "a", "release_date": "0000"}));
        assert_eq!(bare.album_kind, Some(AlbumKind::Album));
        assert_eq!(bare.release_year, None);
    }

    #[test]
    fn local_files_are_not_playable() {
        let entry = json!({
            "is_local": true,
            "track": {
                "id": null,
                "uri": "spotify:local:a:b:c:1",
                "artists": [{"name": "A", "id": null}],
                "album": {"name": "B", "images": null}
            }
        });
        let row = playlist_row(0, from_json(entry)).unwrap();

        assert!(!row.track.playable);
        assert_eq!(row.track.id, None);
        assert_eq!(row.track.image_url, None);
    }

    #[test]
    fn picks_the_cover_closest_to_300() {
        let images = from_json(json!([
            {"url": "large", "width": 640},
            {"url": "medium", "width": 300},
            {"url": "small", "width": 64}
        ]));
        assert_eq!(image_url(Some(images)).as_deref(), Some("medium"));
        let unsized_only = from_json(json!([{"url": "only", "width": null}]));
        assert_eq!(image_url(Some(unsized_only)).as_deref(), Some("only"));
    }
}
