//! Real names and pictures for the website's screenshots, used when `SPOWIFY_SHOWCASE` is set.
//!
//! Pictures come from `site/art`. Lyrics stay made up, and so do most counts.

use std::path::Path;
use std::sync::LazyLock;

use image::RgbImage;
use image::imageops::{self, FilterType};

const ART: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../site/art");
/// The side of each of the four covers in a playlist picture.
const TILE: u32 = 250;
/// The pictures of the first playlists. The others get four album covers.
const PLAYLIST_PICTURES: [Option<&str>; 8] = [
    Some("playlist-sleepy-puppy"),
    Some("playlist-cat-in-a-pot"),
    Some("playlist-skateboard-puppy"),
    None,
    Some("playlist-burger-dog"),
    None,
    Some("playlist-headphones-dog"),
    Some("playlist-plush-monkey"),
];

pub const PHOEBE_BRIDGERS: usize = 1;
pub const PHOEBE_LISTENERS: u64 = 15_700_000;
/// Phoebe Bridgers' popular songs and their play counts.
pub const PHOEBE_POPULAR: [(&str, u64); 5] = [
    ("Scott Street", 689_405_732),
    ("Motion Sickness", 634_094_952),
    ("Waiting Room", 354_093_215),
    ("I Know the End", 351_957_130),
    ("The Governor's Waltz", 47_073_487),
];

/// Returns whether the mock shows real names.
pub fn on() -> bool {
    static ON: LazyLock<bool> = LazyLock::new(|| std::env::var_os("SPOWIFY_SHOWCASE").is_some());
    *ON
}

/// Returns the address of a picture, ending in the number of its stand-in.
pub fn picture_url(name: &str, number: u32) -> String {
    format!("https://covers.invalid/art/{name}/{number}")
}

/// Returns the address of a playlist's picture.
pub fn playlist_picture_url(playlist: u32, number: u32) -> String {
    let own = PLAYLIST_PICTURES.get(playlist as usize).copied().flatten();
    match own {
        Some(name) => picture_url(name, number),
        None => picture_url(&format!("mosaic-{playlist}"), number),
    }
}

/// Returns the number of the song with a title.
pub fn song_number(title: &str) -> Option<usize> {
    SONGS.iter().position(|(name, _)| *name == title)
}

/// Loads the picture behind an address from [`picture_url`], if it can be read.
pub async fn picture(url: &str) -> Option<Vec<u8>> {
    let (_, rest) = url.split_once("/art/")?;
    let (name, _) = rest.split_once('/')?;
    let name = name.to_owned();
    let read = tokio::task::spawn_blocking(move || match name.strip_prefix("mosaic-") {
        Some(playlist) => mosaic(playlist.parse().ok()?),
        None => std::fs::read(file(&name)).ok(),
    });
    read.await.ok().flatten()
}

fn file(name: &str) -> std::path::PathBuf {
    Path::new(ART).join(format!("{name}.jpg"))
}

/// Draws a playlist picture from four album covers.
fn mosaic(playlist: usize) -> Option<Vec<u8>> {
    let mut picture = RgbImage::new(TILE * 2, TILE * 2);
    for place in 0..4 {
        let album = (playlist * 4 + place) % ALBUMS.len();
        let cover = image::open(file(&format!("album-{album}"))).ok()?;
        let tile = cover
            .resize_exact(TILE, TILE, FilterType::Lanczos3)
            .into_rgb8();
        let (x, y) = (place as u32 % 2 * TILE, place as u32 / 2 * TILE);
        imageops::replace(&mut picture, &tile, x.into(), y.into());
    }
    Some(super::encode(&picture))
}

pub const ARTISTS: [&str; 5] = [
    "The Chainsmokers",
    "Phoebe Bridgers",
    "Lorde",
    "Noah Kahan",
    "Sufjan Stevens",
];

pub const MIXES: [&str; 8] = [
    "Late night drives",
    "Sunday mornings",
    "Walking home",
    "Rainy bus rides",
    "Summer evenings",
    "Songs to sing along to",
    "Loud again",
    "Desk hours",
];

/// Album names, years and the number of each album's artist.
pub const ALBUMS: [(&str, u32, usize); 17] = [
    ("Collage", 2016, 0),
    ("Punisher", 2020, 1),
    ("Melodrama", 2017, 2),
    ("Stick Season", 2022, 3),
    ("Call Me by Your Name", 2017, 4),
    ("Memories...Do Not Open", 2017, 0),
    ("Stranger in the Alps", 2017, 1),
    ("Pure Heroine", 2013, 2),
    ("Busyhead", 2019, 3),
    ("Carrie & Lowell", 2015, 4),
    ("Sick Boy", 2018, 0),
    ("Copycat Killer", 2020, 1),
    ("Solar Power", 2021, 2),
    ("I Was / I Am", 2021, 3),
    ("Illinois", 2005, 4),
    ("Lost Weekend", 2026, 1),
    ("Waiting Room", 2014, 1),
];

/// Song titles with their album's number.
pub const SONGS: [(&str, u32); 52] = [
    ("Closer", 0),
    ("Motion Sickness", 6),
    ("Ribs", 7),
    ("Stick Season", 3),
    ("Mystery of Love", 4),
    ("Don't Let Me Down", 0),
    ("Kyoto", 1),
    ("Royals", 7),
    ("Northern Attitude", 3),
    ("Visions of Gideon", 4),
    ("Paris", 5),
    ("Scott Street", 6),
    ("Green Light", 2),
    ("She Calls Me Back", 3),
    ("Futile Devices (Doveman Remix)", 4),
    ("Something Just Like This", 5),
    ("Garden Song", 1),
    ("Solar Power", 12),
    ("All My Love", 3),
    ("Should Have Known Better", 9),
    ("All We Know", 0),
    ("I Know the End", 1),
    ("Supercut", 2),
    ("Orange Juice", 3),
    ("Fourth of July", 9),
    ("Setting Fire", 0),
    ("Moon Song", 1),
    ("Liability", 2),
    ("Dial Drunk", 3),
    ("Death with Dignity", 9),
    ("Bloodstream", 5),
    ("Funeral", 6),
    ("Team", 7),
    ("Homesick", 3),
    ("The Only Thing", 9),
    ("The One", 5),
    ("Savior Complex", 1),
    ("Perfect Places", 2),
    ("False Confidence", 8),
    ("Chicago", 14),
    ("Sick Boy", 10),
    ("Chinese Satellite", 1),
    ("Tennis Court", 7),
    ("Mess", 8),
    ("Casimir Pulaski Day", 14),
    ("This Feeling", 10),
    ("Smoke Signals", 6),
    ("Mood Ring", 12),
    ("Godlight", 13),
    ("John Wayne Gacy, Jr.", 14),
    ("The Governor's Waltz", 15),
    ("Waiting Room", 16),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_album_and_artist_has_a_picture() {
        let albums = (0..ALBUMS.len()).map(|n| format!("album-{n}"));
        let artists = (0..ARTISTS.len()).map(|n| format!("artist-{n}"));
        for name in albums.chain(artists) {
            assert!(image::open(file(&name)).is_ok(), "{name}");
        }
    }

    #[test]
    fn every_song_and_album_points_to_one_that_exists() {
        for (title, album) in SONGS {
            assert!((album as usize) < ALBUMS.len(), "{title}");
        }
        for (name, _, artist) in ALBUMS {
            assert!(artist < ARTISTS.len(), "{name}");
        }
    }

    #[test]
    fn popular_songs_are_phoebes_and_go_from_most_played() {
        for (title, _) in PHOEBE_POPULAR {
            let number = song_number(title).expect(title);
            let album = SONGS[number].1 as usize;
            assert_eq!(ALBUMS[album].2, PHOEBE_BRIDGERS, "{title}");
        }
        assert!(PHOEBE_POPULAR.is_sorted_by(|a, b| a.1 >= b.1));
    }

    #[test]
    fn every_playlist_picture_can_be_read() {
        for name in PLAYLIST_PICTURES.into_iter().flatten().chain(["avatar"]) {
            assert!(image::open(file(name)).is_ok(), "{name}");
        }
    }
}
