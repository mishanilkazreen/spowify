//! Provides made-up songs and a fake player for `--mock` and tests.

use std::collections::{HashMap, HashSet};
use std::io::Cursor;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use chrono::{SecondsFormat, TimeDelta, Utc};

use image::{ImageFormat, Rgb, RgbImage};
use spowify_core::error::{AppError, ErrorKind, Result};
use spowify_core::lyrics::{Line, Lyrics, Song};
use spowify_core::model::{
    NamedRef, PlaybackStatus, PlayerState, Queue, QueueEntry, QueueSource, SoloistStatus, Track,
};
use spowify_core::player::AudioOutput;
use spowify_core::spotify::{
    AccountProblem, AlbumDetail, AlbumKind, ArtistDetail, Card, CardKind, ConnectDevice,
    HeardTrack, Page, PlayRequest, Playback, PlaylistAbout, PlaylistCover, PlaylistDetail,
    PlaylistEdit, PlaylistSettings, Profile, Release, ReleaseGroup, RemoteCommand, SearchKind,
    SearchResults, TimeRange, TrackRow,
};
use spowify_core::{ExtrasChoice, PlaylistLayout, Preferences, SetupStatus, Themes};
use spowify_extras::{Artist, PopularSong};
use tokio::sync::watch;

use crate::backend::{Backend, Command, FoundLyrics, Plays, SongEdit, SystemOptions};
use crate::covers::Fetch;
use crate::format::now_ms;
use crate::updates::UpdateState;

mod showcase;

const SONGS: u32 = 230;
const PLAYLISTS: u32 = 24;
const ALBUMS_MADE: u32 = 29;
const ALBUM_SONGS: u32 = 8;
const FOUND: usize = 10;
const HEARD: u32 = 50;
const PAGE: u32 = 50;
const DEVICE_NAME: &str = "Spowify (mock)";
const MOCK_STEP: Duration = Duration::from_millis(300);

const TITLES: [&str; 12] = [
    "Harbour Lights",
    "Paper Orchard \u{1F33F}",
    "夜の散歩",
    "Тихий берег",
    "أغاني المساء",
    "बारिश के गीत",
    "밤하늘 \u{2728}",
    "שיר הדרך",
    "Été à Zürich",
    "Late Shift \u{1F525}",
    "A Very Long Song Name That Has No Hope Of Fitting In The Room It Is Given",
    "Kettle and Tide",
];
const ARTISTS: [&str; 5] = [
    "Mara Voss",
    "The Quiet Kettles",
    "Иван Соколов",
    "山田ハル",
    "Oru & Pine",
];
const ALBUMS: [&str; 4] = ["Low Water", "Field Notes", "Second Window", "Small Hours"];
const MIXES: [&str; 8] = [
    "Kitchen Sunday",
    "Slow mornings",
    "Far away things",
    "Rain on the tram",
    "夜の散歩",
    "Long drives and longer conversations",
    "Loud again",
    "Desk hours",
];
const PEOPLE: [&str; 3] = ["Robin", "Sana", "Theo"];

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Scenario {
    /// Signed in and playing a song.
    #[default]
    Ready,
    /// Signed out, without Soloist installed.
    Setup,
    /// Signed in, but the first request for playlists fails.
    Error,
    /// Signed in, but no playlist has a picture.
    NoPictures,
}

pub fn track_row(position: u32) -> TrackRow {
    let n = position as usize;
    let album = album(position / ALBUM_SONGS);
    let main = artist_of(position / ALBUM_SONGS);
    let mut artists = vec![named(&artist(main))];
    if n % 4 == 1 {
        artists.push(named(&artist((main + 1 + n / 4 % 4) % ARTISTS.len())));
    }
    let mut row = TrackRow {
        track: Track {
            id: Some(format!("m{n}")),
            uri: format!("spotify:track:m{n}"),
            name: format!("{} {}", TITLES[n % TITLES.len()], n + 1),
            duration_ms: 120_000 + (position as u64 * 7_919) % 180_000,
            explicit: n % 5 == 2,
            playable: n % 17 != 13,
            artists,
            album: Some(named(&album)),
            image_url: Some(format!("https://covers.invalid/{}", 1_000 + n)),
            image_sizes: Vec::new(),
        },
        added_at: None,
        position,
    };
    if showcase::on() {
        show_real_song(&mut row.track, n);
    }
    row
}

fn show_real_song(track: &mut Track, n: usize) {
    let (title, on) = showcase::SONGS[n % showcase::SONGS.len()];
    track.name = title.into();
    track.artists = vec![named(&artist(artist_of(on)))];
    track.album = Some(named(&album(on)));
    track.explicit = false;
    track.playable = true;
    track.image_url = album(on).image_url;
}

fn named(card: &Card) -> NamedRef {
    NamedRef {
        id: Some(card.id.clone()),
        uri: Some(card.uri.clone()),
        name: card.name.clone(),
    }
}

/// Returns the number of the artist who made an album.
fn artist_of(album: u32) -> usize {
    if showcase::on() {
        return showcase::ALBUMS[album as usize % showcase::ALBUMS.len()].2;
    }
    album as usize % ARTISTS.len()
}

pub fn playlist(n: u32) -> Card {
    let number = 40 + n;
    let mixes = if showcase::on() {
        &showcase::MIXES
    } else {
        &MIXES
    };
    Card {
        kind: CardKind::Playlist,
        id: format!("p{n}"),
        uri: format!("spotify:playlist:p{n}"),
        name: match n as usize / MIXES.len() {
            0 => mixes[n as usize].into(),
            again => format!("{} {}", mixes[n as usize % mixes.len()], again + 1),
        },
        subtitle: owner(n).into(),
        image_url: Some(if showcase::on() {
            showcase::playlist_picture_url(n, number)
        } else {
            format!("https://covers.invalid/{number}")
        }),
        image_sizes: Vec::new(),
        editable: n % 3 != 2,
        owned: n % 3 != 2,
        song_count: Some(song_count(n)),
        album_kind: None,
        release_year: None,
        artists: Vec::new(),
        playlist: Some(PlaylistAbout {
            owner: owner(n).into(),
            owner_id: owner(n).to_lowercase(),
            collaborative: false,
            description: "Windows open, something on the stove.".into(),
            public: n % 3 == 1,
            snapshot_id: "v1".into(),
        }),
    }
}

fn owner(n: u32) -> &'static str {
    match n % 3 {
        2 => PEOPLE[1 + (n as usize / 3) % 2],
        _ => PEOPLE[0],
    }
}

fn song_count(playlist: u32) -> u32 {
    12 + playlist * 3
}

/// Returns the songs a playlist starts with.
fn songs_of(playlist: u32) -> Vec<u32> {
    (0..song_count(playlist))
        .map(|n| (playlist * 7 + n) % SONGS)
        .collect()
}

pub fn album(n: u32) -> Card {
    let mut card = Card {
        kind: CardKind::Album,
        id: format!("a{n}"),
        uri: format!("spotify:album:a{n}"),
        name: format!("{} {}", ALBUMS[n as usize % ALBUMS.len()], n + 1),
        subtitle: ARTISTS[artist_of(n)].into(),
        image_url: Some(format!("https://covers.invalid/{}", 70 + n)),
        image_sizes: Vec::new(),
        editable: false,
        owned: false,
        song_count: None,
        album_kind: Some(match n % 3 {
            2 => AlbumKind::Single,
            _ => AlbumKind::Album,
        }),
        release_year: Some((2025 - n % 9).to_string()),
        artists: vec![named(&artist(artist_of(n)))],
        playlist: None,
    };
    if showcase::on() {
        let (name, year, _) = showcase::ALBUMS[n as usize % showcase::ALBUMS.len()];
        card.name = name.into();
        card.subtitle = artist(artist_of(n)).name;
        card.album_kind = Some(AlbumKind::Album);
        card.release_year = Some(year.to_string());
        let art = format!("album-{}", n as usize % showcase::ALBUMS.len());
        card.image_url = Some(showcase::picture_url(&art, 70 + n));
    }
    card
}

pub fn artist(n: usize) -> Card {
    let names = if showcase::on() {
        &showcase::ARTISTS
    } else {
        &ARTISTS
    };
    let mut card = Card {
        kind: CardKind::Artist,
        id: format!("r{n}"),
        uri: format!("spotify:artist:r{n}"),
        name: names.get(n).copied().unwrap_or("New Here").into(),
        subtitle: "Artist".into(),
        image_url: (n < ARTISTS.len()).then(|| format!("https://covers.invalid/{}", 110 + n)),
        image_sizes: Vec::new(),
        editable: false,
        owned: false,
        song_count: None,
        album_kind: None,
        release_year: None,
        artists: Vec::new(),
        playlist: None,
    };
    if showcase::on() && n < ARTISTS.len() {
        let number = 110 + n as u32;
        card.image_url = Some(showcase::picture_url(&format!("artist-{n}"), number));
    }
    card
}

pub fn album_detail(n: u32) -> AlbumDetail {
    AlbumDetail {
        card: album(n),
        artists: vec![named(&artist(artist_of(n)))],
        release_date: Some(format!("{}-04-12", 2025 - n % 9)),
        tracks: page(0, ALBUM_SONGS, |at| track_row(n * ALBUM_SONGS + at).track),
    }
}

pub fn artist_detail(n: usize) -> ArtistDetail {
    ArtistDetail {
        card: artist(n),
        albums: albums_by(n, 0),
    }
}

/// Returns how often each song of an album was played.
pub fn album_plays(n: u32) -> Plays {
    (0..ALBUM_SONGS)
        // One count is missing, as happens with new songs.
        .filter(|at| *at != 2)
        .map(|at| {
            let song = track_row(n * ALBUM_SONGS + at).track;
            (song.uri, 98_765_432 / u64::from(at + 1))
        })
        .collect()
}

/// Returns what the extra features know about an artist.
pub fn artist_extras(n: usize) -> Artist {
    let id = artist(n).id;
    let theirs = (0..SONGS)
        .map(|song| track_row(song).track)
        .filter(|song| song.artists.iter().any(|a| a.id.as_ref() == Some(&id)));
    let popular = theirs.rev().take(FOUND).zip(0u64..);
    let others = (0..ARTISTS.len()).filter(|other| *other != n);
    let mut extras = Artist {
        name: artist(n).name,
        monthly_listeners: Some(if showcase::on() {
            1_000_000
        } else {
            12_345_678 / (n as u64 + 1)
        }),
        followers: None,
        world_rank: None,
        biography: None,
        header_url: None,
        top_cities: Vec::new(),
        popular: popular
            .map(|(track, place)| PopularSong {
                // One count is missing, as happens with new songs.
                plays: if showcase::on() {
                    Some(100_000 * 10u64.saturating_sub(place))
                } else {
                    (place != 2).then(|| 98_765_432 / (place + 1))
                },
                track,
            })
            .collect(),
        related: others
            .map(|other| Card {
                subtitle: String::new(),
                ..artist(other)
            })
            .collect(),
    };
    if showcase::on() && n == showcase::PHOEBE_BRIDGERS {
        show_real_counts(&mut extras);
    }
    extras
}

fn show_real_counts(artist: &mut Artist) {
    artist.monthly_listeners = Some(showcase::PHOEBE_LISTENERS);
    artist.popular = showcase::PHOEBE_POPULAR
        .iter()
        .filter_map(|(title, plays)| {
            let number = u32::try_from(showcase::song_number(title)?).ok()?;
            Some(PopularSong {
                track: track_row(number).track,
                plays: Some(*plays),
            })
        })
        .collect();
}

/// Returns another user's profile.
fn user_profile(id: &str) -> Option<Profile> {
    let name = PEOPLE.iter().find(|name| name.to_lowercase() == id)?;
    Some(Profile {
        id: id.into(),
        name: (*name).into(),
        image_url: (*name != "Theo").then(|| "https://covers.invalid/152".into()),
    })
}

/// Returns how many albums have their own name.
fn distinct_albums() -> u32 {
    if showcase::on() {
        showcase::ALBUMS.len() as u32
    } else {
        ALBUMS_MADE
    }
}

fn albums_by(artist: usize, offset: u32) -> Page<Card> {
    let theirs: Vec<u32> = (0..distinct_albums())
        .filter(|n| artist_of(*n) == artist)
        .collect();
    let total = u32::try_from(theirs.len()).unwrap_or(u32::MAX);
    page(offset, total, |at| album(theirs[at as usize]))
}

/// How many singles and guest songs the first artist has.
const MANY: u32 = 64;

/// Returns every release of an artist. The first artist has many, and those without a name in
/// [`ARTISTS`] have one single.
fn all_releases(artist: usize, group: ReleaseGroup) -> Vec<Card> {
    let single = |n| Card {
        album_kind: Some(AlbumKind::Single),
        ..album(n)
    };
    let is_known = artist < ARTISTS.len();
    match group {
        ReleaseGroup::Singles if !is_known => vec![single(210)],
        _ if !is_known => Vec::new(),
        ReleaseGroup::Singles if artist == 0 => (100..100 + MANY).map(single).collect(),
        ReleaseGroup::AppearsOn if artist == 0 => (300..300 + MANY).map(album).collect(),
        ReleaseGroup::AppearsOn => (artist_of(1)..7).map(|n| album(n as u32)).collect(),
        ReleaseGroup::Compilations if artist == 0 => (200..202)
            .map(|n| Card {
                album_kind: Some(AlbumKind::Compilation),
                ..album(n)
            })
            .collect(),
        ReleaseGroup::Compilations => Vec::new(),
        ReleaseGroup::Albums | ReleaseGroup::Singles => {
            let wants_single = group == ReleaseGroup::Singles;
            (0..distinct_albums())
                .filter(|n| artist_of(*n) == artist)
                .map(album)
                .filter(|card| (card.album_kind == Some(AlbumKind::Single)) == wants_single)
                .collect()
        }
    }
}

pub fn releases_by(artist: usize, group: ReleaseGroup, offset: u32) -> Page<Release> {
    let all = all_releases(artist, group);
    let total = u32::try_from(all.len()).unwrap_or(u32::MAX);
    let end = offset + 10;
    let some = all.into_iter().skip(offset as usize).take(10);
    Page {
        items: some
            .map(|album| Release {
                date: album.release_year.clone(),
                album,
            })
            .collect(),
        total,
        next_offset: (end < total).then_some(end),
    }
}

/// Reads the number from a made-up id such as `a12`.
fn made_up(id: &str, kind: char) -> Result<u32> {
    id.strip_prefix(kind)
        .and_then(|number| number.parse().ok())
        .ok_or_else(|| AppError::new(ErrorKind::NotFound, "Spotify couldn't find that."))
}

/// Makes up lyrics of every kind.
pub fn lyrics(n: u32) -> Lyrics {
    const WORDS: [&str; 6] = [
        "The kettle hums before the street",
        "Your coat is hanging by the door",
        "",
        "And every window learns the rain by heart, one slow and patient letter at a time",
        "We leave the lamp on",
        "Leave the lamp on",
    ];
    let words = (0..30).map(|i| WORDS[i % WORDS.len()].to_owned());
    match n % 8 {
        5 => Lyrics::Plain(words.collect()),
        6 => Lyrics::Instrumental,
        7 => Lyrics::Missing,
        _ => Lyrics::Timed(
            (2_u64..)
                .zip(words)
                .map(|(i, text)| Line {
                    at_ms: i * 5_000,
                    text,
                })
                .collect(),
        ),
    }
}

/// Reads the song number from a made-up URI.
fn number(uri: &str) -> Option<u32> {
    uri.strip_prefix("spotify:track:m")?.parse().ok()
}

/// Creates an image with a single colour.
#[cfg(test)]
pub fn png(width: u32, height: u32, rgb: [u8; 3]) -> Vec<u8> {
    encode(&RgbImage::from_pixel(width, height, Rgb(rgb)))
}

fn encode(picture: &RgbImage) -> Vec<u8> {
    let mut bytes = Cursor::new(Vec::new());
    // Writing a PNG to memory can't fail.
    let _ = picture.write_to(&mut bytes, ImageFormat::Png);
    bytes.into_inner()
}

/// Draws a made-up cover, sometimes wide or tall.
pub struct Covers;

/// Reads two colours from a name such as `ffffff-102030`.
fn two_colours(name: &str) -> Option<[Rgb<u8>; 2]> {
    let (ground, disc) = name.split_once('-')?;
    let colour = |hex| {
        let [_, r, g, b] = u32::from_str_radix(hex, 16).ok()?.to_be_bytes();
        Some(Rgb([r, g, b]))
    };
    Some([colour(ground)?, colour(disc)?])
}

impl Fetch for Covers {
    async fn fetch(&self, url: &str) -> std::result::Result<Vec<u8>, String> {
        if let Some(picture) = showcase::picture(url).await {
            return Ok(picture);
        }
        let name = url.rsplit('/').next().unwrap_or_default();
        let chosen = two_colours(name);
        let number = chosen.map(|_| 0).or_else(|| name.parse().ok());
        let n: u32 = number.ok_or("no such cover")?;
        let shade = |step: u32| u8::try_from(50 + (n * step) % 170).unwrap_or(u8::MAX);
        let made_up = [
            Rgb([shade(53), shade(97), shade(151)]),
            Rgb([shade(29), shade(71), shade(113)]),
        ];
        let [ground, disc] = chosen.unwrap_or(made_up);
        let (width, height) = match n % 7 {
            3 => (300, 200),
            4 => (200, 300),
            _ => (300, 300),
        };
        let (across, down) = (90 + n * 37 % 130, 90 + n * 59 % 60);
        let picture = RgbImage::from_fn(width, height, |x, y| {
            let away = x.abs_diff(across).pow(2) + y.abs_diff(down).pow(2);
            if away < 80 * 80 { disc } else { ground }
        });
        Ok(encode(&picture))
    }
}

/// The list of songs being played and the current place in it.
#[derive(Default)]
struct Playing {
    context: Option<String>,
    songs: Vec<u32>,
    at: usize,
}

pub struct Mock {
    player: watch::Sender<PlayerState>,
    queue: watch::Sender<Queue>,
    setup: watch::Sender<Option<SetupStatus>>,
    saved: Mutex<HashSet<String>>,
    playlists: Mutex<Vec<Card>>,
    /// Song numbers by playlist id.
    contents: Mutex<HashMap<String, Vec<u32>>>,
    playing: Mutex<Playing>,
    /// What plays on another device.
    elsewhere: Mutex<Option<Playback>>,
    fail_songs: AtomicBool,
    /// True if the mock starts signed out, like a new user.
    first_run: bool,
    /// Makes the next change to a playlist fail.
    refuses: AtomicBool,
    /// True if the signed-in account has no Premium.
    free: AtomicBool,
    extras: Mutex<ExtrasChoice>,
    extras_account: Mutex<Option<String>>,
    /// How often the extra features were turned on.
    extras_accepted: AtomicU32,
    /// What the settings changed about the player and the computer.
    options: Mutex<Options>,
    update: watch::Sender<UpdateState>,
}

#[derive(Default)]
struct Options {
    device_name: Option<String>,
    audio_device: Option<String>,
    themes: Themes,
    autostart: bool,
}

fn device(id: &str, name: &str, kind: &str) -> ConnectDevice {
    ConnectDevice {
        id: Some(id.into()),
        name: name.into(),
        kind: kind.into(),
        active: false,
        restricted: false,
        private_session: false,
        volume: Some(40),
        supports_volume: true,
        is_this_app: false,
    }
}

/// Lists the made-up devices, with this app first.
pub fn devices() -> Vec<ConnectDevice> {
    vec![
        ConnectDevice {
            is_this_app: true,
            ..device("here", DEVICE_NAME, "Computer")
        },
        device("kitchen", "Kitchen speaker", "Speaker"),
        ConnectDevice {
            supports_volume: false,
            volume: None,
            ..device("phone", "Robin's phone", "Smartphone")
        },
        ConnectDevice {
            restricted: true,
            ..device("tv", "Living room TV", "TV")
        },
    ]
}

impl Mock {
    pub fn new(scenario: Scenario) -> Self {
        let signed_in = scenario != Scenario::Setup;
        let soloist = if signed_in {
            SoloistStatus::Ready {
                device_name: DEVICE_NAME.into(),
            }
        } else {
            SoloistStatus::NotInstalled
        };
        let playlists = (0..PLAYLISTS).map(playlist).map(|mut card| {
            if scenario == Scenario::NoPictures {
                card.image_url = None;
            }
            card
        });
        let mock = Self {
            player: watch::Sender::default(),
            queue: watch::Sender::default(),
            setup: watch::Sender::new(Some(SetupStatus {
                has_client_id: signed_in,
                signed_in,
                soloist,
            })),
            saved: Mutex::new(
                (0..SONGS)
                    .filter(|n| n % 3 != 0)
                    .map(|n| track_row(n).track.uri)
                    .collect(),
            ),
            playlists: Mutex::new(playlists.collect()),
            contents: Mutex::new(
                (0..PLAYLISTS)
                    .map(|n| (playlist(n).id, songs_of(n)))
                    .collect(),
            ),
            playing: Mutex::default(),
            elsewhere: Mutex::default(),
            fail_songs: AtomicBool::new(scenario == Scenario::Error),
            refuses: AtomicBool::new(false),
            free: AtomicBool::new(false),
            extras: Mutex::new(if signed_in {
                ExtrasChoice::Accepted
            } else {
                ExtrasChoice::NotAsked
            }),
            extras_account: Mutex::default(),
            extras_accepted: AtomicU32::new(0),
            options: Mutex::default(),
            update: watch::Sender::default(),
            first_run: scenario == Scenario::Setup,
        };
        if signed_in {
            mock.play_context(&playlist(0).uri, None);
            mock.skip(1);
            mock.player.send_modify(|state| {
                state.position_ms = 42_000;
                state.volume = 65;
                state.active = true;
            });
        }
        mock
    }

    #[cfg(test)]
    #[cfg(test)]
    pub fn refuse_next_edit(&self) {
        self.refuses.store(true, Ordering::SeqCst);
    }

    fn has_extras(&self) -> bool {
        *lock(&self.extras) == ExtrasChoice::Accepted
    }

    #[cfg(test)]
    pub fn turn_extras_off(&self) {
        *lock(&self.extras) = ExtrasChoice::Declined;
    }

    #[cfg(test)]
    pub fn make_free(&self) {
        self.free.store(true, Ordering::SeqCst);
    }

    #[cfg(test)]
    pub fn extras_account(&self) -> Option<String> {
        lock(&self.extras_account).clone()
    }

    #[cfg(test)]
    pub fn extras_accepted(&self) -> u32 {
        self.extras_accepted.load(Ordering::SeqCst)
    }

    /// Returns everything whose name contains the text.
    fn found(&self, text: &str) -> SearchResults {
        let text = text.trim().to_lowercase();
        let matches = |name: &str| name.to_lowercase().contains(&text);
        let cards = |cards: &mut dyn Iterator<Item = Card>| {
            cards.filter(|card| matches(&card.name)).collect()
        };
        SearchResults {
            tracks: (0..SONGS)
                .map(|n| track_row(n).track)
                .filter(|song| matches(&song.name))
                .collect(),
            albums: cards(&mut (0..ALBUMS_MADE).map(album)),
            artists: cards(&mut (0..ARTISTS.len()).map(artist)),
            playlists: cards(&mut lock(&self.playlists).clone().into_iter()),
        }
    }

    fn check_refusal(&self) -> Result<()> {
        if self.refuses.swap(false, Ordering::SeqCst) {
            return Err(AppError::new(
                ErrorKind::Network,
                "Spotify didn't accept the change.",
            ));
        }
        Ok(())
    }

    fn move_playback(&self, to: ConnectDevice) {
        let state = self.player.borrow().clone();
        self.change_player(|state| {
            state.active = to.is_this_app;
            if !to.is_this_app {
                state.status = PlaybackStatus::Paused;
            }
        });
        *lock(&self.elsewhere) = (!to.is_this_app).then(|| Playback {
            state: PlayerState {
                volume: to.volume.unwrap_or(state.volume),
                active: false,
                ..state
            },
            device: ConnectDevice { active: true, ..to },
        });
    }

    fn change_elsewhere(&self, change: impl FnOnce(&mut Playback)) {
        if let Some(playback) = &mut *lock(&self.elsewhere) {
            let now = now_ms();
            playback.state.position_ms = crate::format::position_ms(&playback.state, now);
            playback.state.position_at = now;
            change(playback);
        }
    }

    fn play_context(&self, uri: &str, offset_uri: Option<&str>) {
        let playlist = uri.strip_prefix("spotify:playlist:");
        let album = uri
            .strip_prefix("spotify:album:")
            .and_then(|id| made_up(id, 'a').ok());
        let songs = playlist
            .and_then(|id| lock(&self.contents).get(id).cloned())
            .or_else(|| album.map(|n| (n * ALBUM_SONGS..(n + 1) * ALBUM_SONGS).collect()))
            .unwrap_or_else(|| (0..12).collect());
        let first = offset_uri.and_then(number);
        *lock(&self.playing) = Playing {
            context: Some(uri.to_owned()),
            at: songs.iter().position(|n| Some(*n) == first).unwrap_or(0),
            songs,
        };
        self.start_song();
    }

    fn skip(&self, by: usize) {
        {
            let mut playing = lock(&self.playing);
            playing.at = (playing.at + by) % playing.songs.len().max(1);
        }
        self.start_song();
    }

    fn start_song(&self) {
        let playing = lock(&self.playing);
        let songs = playing.songs.get(playing.at..).unwrap_or_default();
        let Some((now, next)) = songs.split_first() else {
            return;
        };
        self.player.send_modify(|state| {
            state.status = PlaybackStatus::Playing;
            state.track = Some(track_row(*now).track);
            state.context_uri = playing.context.clone();
            state.position_ms = 0;
            state.position_at = now_ms();
        });
        let upcoming = next.iter().map(|n| QueueEntry {
            source: QueueSource::Context,
            track: track_row(*n).track,
        });
        self.queue.send_replace(Queue {
            previous: Vec::new(),
            upcoming: upcoming.collect(),
        });
    }

    /// Saves the current position, then changes the player.
    fn change_player(&self, change: impl FnOnce(&mut PlayerState)) {
        self.player.send_modify(|state| {
            let now = now_ms();
            state.position_ms = crate::format::position_ms(state, now);
            state.position_at = now;
            change(state);
        });
    }

    /// Waits a moment in the mock setup, so that its waiting states can be seen.
    async fn pause_like_a_person(&self) {
        if self.first_run {
            tokio::time::sleep(MOCK_STEP).await;
        }
    }

    /// Waits to be paired, and then gets paired by itself.
    fn pair_later(&self) {
        self.set_up(|status| {
            status.soloist = SoloistStatus::NeedsPairing {
                device_name: DEVICE_NAME.into(),
            };
        });
        let setup = self.setup.clone();
        tokio::spawn(async move {
            tokio::time::sleep(MOCK_STEP * 20).await;
            setup.send_modify(|status| {
                if let Some(status) = status {
                    status.soloist = ready();
                }
            });
        });
    }

    fn set_up(&self, change: impl FnOnce(&mut SetupStatus)) {
        self.setup.send_modify(|status| {
            if let Some(status) = status {
                change(status);
            }
        });
    }

    fn find_playlist(&self, id: &str) -> Result<Card> {
        let playlists = lock(&self.playlists);
        let card = playlists.iter().find(|card| card.id == id).cloned();
        card.ok_or_else(|| AppError::new(ErrorKind::NotFound, "That playlist is gone."))
    }

    fn change_playlist(&self, id: &str, change: impl FnOnce(&mut Card, &mut Vec<u32>)) {
        let mut playlists = lock(&self.playlists);
        let mut contents = lock(&self.contents);
        let card = playlists.iter_mut().find(|card| card.id == id);
        if let (Some(card), Some(songs)) = (card, contents.get_mut(id)) {
            change(card, songs);
            card.song_count = u32::try_from(songs.len()).ok();
            if let Some(about) = &mut card.playlist {
                about.snapshot_id.push('+');
            }
        }
    }
}

fn ready() -> SoloistStatus {
    SoloistStatus::Ready {
        device_name: DEVICE_NAME.into(),
    }
}

fn lock<T>(shared: &Mutex<T>) -> MutexGuard<'_, T> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

fn page<T>(offset: u32, total: u32, item: impl Fn(u32) -> T) -> Page<T> {
    let end = (offset + PAGE).min(total);
    Page {
        items: (offset..end).map(item).collect(),
        total,
        next_offset: (end < total).then_some(end),
    }
}

impl Backend for Mock {
    fn player_state(&self) -> watch::Receiver<PlayerState> {
        self.player.subscribe()
    }

    fn queue_updates(&self) -> watch::Receiver<Queue> {
        self.queue.subscribe()
    }

    fn setup_updates(&self) -> watch::Receiver<Option<SetupStatus>> {
        self.setup.subscribe()
    }

    async fn setup_status(&self) -> Result<SetupStatus> {
        self.setup
            .borrow()
            .clone()
            .ok_or_else(|| AppError::new(ErrorKind::Internal, "No setup status."))
    }

    async fn account_problem(&self) -> Option<AccountProblem> {
        let free = self.free.load(Ordering::SeqCst);
        free.then_some(AccountProblem::NoPremium)
    }

    async fn preferences(&self) -> Preferences {
        Preferences::default()
    }

    async fn playlist_layout(&self) -> PlaylistLayout {
        PlaylistLayout::default()
    }

    async fn themes(&self) -> Themes {
        lock(&self.options).themes.clone()
    }

    async fn client_id(&self) -> Option<String> {
        None
    }

    fn update_state(&self) -> watch::Receiver<UpdateState> {
        self.update.subscribe()
    }

    async fn system_options(&self) -> SystemOptions {
        let options = lock(&self.options);
        let output = |id: &str, name: &str| AudioOutput {
            id: id.into(),
            name: name.into(),
        };
        SystemOptions {
            device_name: options
                .device_name
                .clone()
                .unwrap_or_else(|| DEVICE_NAME.into()),
            outputs: vec![
                output("speakers", "Speakers (Realtek Audio)"),
                output("headphones", "Headphones (USB DAC)"),
            ],
            audio_device: options.audio_device.clone(),
            autostart: Some(options.autostart),
        }
    }

    async fn profile(&self) -> Result<Profile> {
        Ok(Profile {
            id: "robin".into(),
            name: PEOPLE[0].into(),
            image_url: Some(if showcase::on() {
                showcase::picture_url("avatar", 151)
            } else {
                "https://covers.invalid/151".into()
            }),
        })
    }

    async fn history(&self) -> Result<Vec<HeardTrack>> {
        let now = Utc::now();
        let heard = |n: u32| HeardTrack {
            track: track_row(n * 5 % SONGS).track,
            played_at: Some(
                (now - TimeDelta::minutes(4 + i64::from(n * n) * 3))
                    .to_rfc3339_opts(SecondsFormat::Millis, true),
            ),
            context_uri: (n % 4 != 3).then(|| playlist(1 + n / 4 % 5).uri),
        };
        Ok((0..HEARD).map(heard).collect())
    }

    async fn playlists(&self, offset: u32) -> Result<Page<Card>> {
        if self.fail_songs.swap(false, Ordering::SeqCst) {
            return Err(AppError::new(
                ErrorKind::Network,
                "Couldn't reach Spotify. Check your connection and try again.",
            ));
        }
        let playlists = lock(&self.playlists);
        let total = u32::try_from(playlists.len()).unwrap_or(u32::MAX);
        Ok(page(offset, total, |n| playlists[n as usize].clone()))
    }

    async fn saved_albums(&self, offset: u32) -> Result<Page<Card>> {
        Ok(page(offset, ALBUMS_MADE, album))
    }

    async fn followed_artists(&self) -> Result<Vec<Card>> {
        Ok((0..ARTISTS.len()).map(artist).collect())
    }

    async fn saved_tracks(&self, offset: u32) -> Result<Page<TrackRow>> {
        Ok(page(offset, SONGS, track_row))
    }

    async fn saved_tracks_in_background(&self, offset: u32) -> Result<Page<TrackRow>> {
        self.saved_tracks(offset).await
    }

    async fn playlist(&self, id: &str) -> Result<PlaylistDetail> {
        let card = self.find_playlist(id)?;
        let about = card.playlist.clone().unwrap_or_default();
        Ok(PlaylistDetail {
            description: about.description,
            owner_name: about.owner,
            editable: card.editable,
            public: about.public,
            snapshot_id: about.snapshot_id,
            tracks: Some(self.playlist_tracks(id, 0).await?),
            card,
        })
    }

    async fn playlist_tracks(&self, id: &str, offset: u32) -> Result<Page<TrackRow>> {
        self.find_playlist(id)?;
        let contents = lock(&self.contents);
        let songs = contents.get(id).map_or(&[][..], Vec::as_slice);
        let total = u32::try_from(songs.len()).unwrap_or(u32::MAX);
        Ok(page(offset, total, |position| TrackRow {
            position,
            ..track_row(songs[position as usize])
        }))
    }

    async fn playlist_contains(&self, id: &str, uri: &str) -> Result<bool> {
        let contents = lock(&self.contents);
        let songs = contents.get(id);
        Ok(songs.is_some_and(|songs| songs.iter().any(|n| Some(*n) == number(uri))))
    }

    async fn edit_songs(&self, playlist: &str, edit: &SongEdit) -> Result<u32> {
        self.check_refusal()?;
        self.change_playlist(playlist, |_, songs| match edit {
            SongEdit::Move(change) => {
                let (from, to) = (change.first as usize, change.insert_before as usize);
                let song = songs.remove(from);
                songs.insert(if from < to { to - 1 } else { to }, song);
            }
            SongEdit::Remove { position, .. } => {
                songs.remove(*position as usize);
            }
        });
        Ok(0)
    }

    async fn edit_playlist(
        &self,
        id: &str,
        edit: &PlaylistEdit,
    ) -> Result<Option<PlaylistSettings>> {
        self.check_refusal()?;
        self.change_playlist(id, |card, _| {
            if let Some(name) = &edit.name {
                card.name.clone_from(name);
            }
            let Some(about) = &mut card.playlist else {
                return;
            };
            if let Some(description) = &edit.description {
                about.description.clone_from(description);
            }
            about.public = edit.public.unwrap_or(about.public);
            about.collaborative = edit.collaborative.unwrap_or(about.collaborative);
            about.public &= !about.collaborative;
        });
        let card = self.find_playlist(id)?;
        Ok(card.playlist.map(|about| PlaylistSettings {
            name: card.name,
            description: about.description,
            public: about.public,
            collaborative: about.collaborative,
        }))
    }

    async fn can_upload_covers(&self) -> Result<bool> {
        Ok(true)
    }

    async fn upload_cover(&self, _playlist: &str, _cover: &PlaylistCover) -> Result<()> {
        self.check_refusal()
    }

    async fn create_playlist(&self, name: &str, _description: &str) -> Result<Card> {
        let mut playlists = lock(&self.playlists);
        let n = u32::try_from(playlists.len()).unwrap_or(u32::MAX);
        let card = Card {
            name: name.into(),
            subtitle: PEOPLE[0].into(),
            image_url: None,
            editable: true,
            owned: true,
            song_count: Some(0),
            ..playlist(n)
        };
        playlists.insert(0, card.clone());
        lock(&self.contents).insert(card.id.clone(), Vec::new());
        Ok(card)
    }

    async fn search(&self, text: &str) -> Result<SearchResults> {
        let mut found = self.found(text);
        found.tracks.truncate(FOUND);
        found.albums.truncate(FOUND);
        found.artists.truncate(FOUND);
        found.playlists.truncate(FOUND);
        Ok(found)
    }

    async fn search_more(
        &self,
        text: &str,
        kind: SearchKind,
        offset: u32,
    ) -> Result<(SearchResults, Option<u32>)> {
        let all = self.found(text);
        let start = offset as usize;
        fn part<T>(items: Vec<T>, start: usize) -> (Vec<T>, bool) {
            let more = items.len() > start + FOUND;
            (items.into_iter().skip(start).take(FOUND).collect(), more)
        }
        let mut results = SearchResults::default();
        let more = match kind {
            SearchKind::Songs => {
                let (tracks, more) = part(all.tracks, start);
                results.tracks = tracks;
                more
            }
            SearchKind::Artists => {
                let (artists, more) = part(all.artists, start);
                results.artists = artists;
                more
            }
            SearchKind::Albums => {
                let (albums, more) = part(all.albums, start);
                results.albums = albums;
                more
            }
            SearchKind::Playlists => {
                let (playlists, more) = part(all.playlists, start);
                results.playlists = playlists;
                more
            }
        };
        Ok((results, more.then_some(offset + 10)))
    }

    async fn album(&self, id: &str) -> Result<AlbumDetail> {
        let n = made_up(id, 'a')?;
        Ok(album_detail(n))
    }

    async fn album_tracks(&self, id: &str, offset: u32) -> Result<Page<Track>> {
        let n = made_up(id, 'a')?;
        Ok(page(offset, ALBUM_SONGS, |at| {
            track_row(n * ALBUM_SONGS + at).track
        }))
    }

    async fn lyrics(&self, _uri: &str, song: &Song) -> Result<FoundLyrics> {
        let number: Option<u32> = song.title.rsplit(' ').next().and_then(|n| n.parse().ok());
        // Titles count from 1.
        let lyrics = lyrics(number.unwrap_or(1) - 1);
        Ok(FoundLyrics::from_lrclib(lyrics))
    }

    async fn artist(&self, id: &str) -> Result<ArtistDetail> {
        let n = made_up(id, 'r')?;
        Ok(artist_detail(n as usize))
    }

    async fn artist_card(&self, id: &str) -> Result<Card> {
        Ok(artist(made_up(id, 'r')? as usize))
    }

    async fn artist_releases(
        &self,
        id: &str,
        group: ReleaseGroup,
        offset: u32,
    ) -> Result<Page<Release>> {
        let n = made_up(id, 'r')?;
        Ok(releases_by(n as usize, group, offset))
    }

    async fn artist_songs(&self, id: &str, name: &str) -> Result<Vec<Track>> {
        let theirs = (0..SONGS)
            .map(|n| track_row(n).track)
            .filter(|song| song.artists.iter().any(|a| a.id.as_deref() == Some(id)));
        Ok(theirs
            .filter(|song| song.artists.iter().any(|a| a.name == name))
            .take(FOUND)
            .collect())
    }

    async fn top_artists(&self) -> Result<Vec<Card>> {
        Ok((0..ARTISTS.len()).rev().map(artist).collect())
    }

    async fn top_tracks(&self, range: TimeRange) -> Result<Vec<Track>> {
        let first = match range {
            TimeRange::Month => 3,
            TimeRange::HalfYear => 40,
            TimeRange::Year => 90,
        };
        Ok((first..first + 20).map(|n| track_row(n).track).collect())
    }

    async fn recent_releases(&self) -> Result<Vec<Release>> {
        let release = |n| Release {
            album: album(n),
            date: if showcase::on() {
                album(n).release_year
            } else {
                Some(format!("2026-12-{:02}", 20 - n))
            },
        };
        Ok((2..14).map(release).collect())
    }

    async fn new_albums(&self) -> Result<Vec<Card>> {
        Ok((14..ALBUMS_MADE).map(album).collect())
    }

    async fn more_by(&self, artist_id: &str) -> Result<Vec<Card>> {
        let n = made_up(artist_id, 'r')?;
        Ok(albums_by(n as usize, 0).items)
    }

    async fn artist_playlists(&self, name: &str) -> Result<Vec<Card>> {
        let first = u32::try_from(name.len()).unwrap_or(0) % 10;
        let named = |n| Card {
            name: format!("{name} mix {}", n - first + 1),
            ..playlist(n)
        };
        Ok((first..first + 7).map(named).collect())
    }

    async fn check_saved(&self, uris: &[String]) -> Result<Vec<bool>> {
        let saved = lock(&self.saved);
        Ok(uris.iter().map(|uri| saved.contains(uri)).collect())
    }

    async fn devices(&self) -> Result<Vec<ConnectDevice>> {
        let elsewhere = lock(&self.elsewhere);
        let active = elsewhere.as_ref().map(|playback| &playback.device);
        let mut devices = devices();
        for device in &mut devices {
            device.active = match active {
                Some(active) => active.id == device.id,
                None => device.is_this_app && self.player.borrow().active,
            };
        }
        Ok(devices)
    }

    async fn playback(&self) -> Result<Option<Playback>> {
        Ok(lock(&self.elsewhere).clone())
    }

    async fn run(&self, command: Command) -> Result<()> {
        match command {
            Command::SaveClientId(_) => self.set_up(|status| status.has_client_id = true),
            Command::SignIn | Command::SignInAsking => {
                self.pause_like_a_person().await;
                self.set_up(|status| status.signed_in = true);
            }
            Command::SignOut => self.set_up(|status| status.signed_in = false),
            Command::InstallSoloist => {
                for tenth in 0..10 {
                    self.set_up(|status| {
                        status.soloist = SoloistStatus::Installing {
                            received_bytes: (tenth * 3) << 20,
                            total_bytes: Some(30 << 20),
                        };
                    });
                    self.pause_like_a_person().await;
                }
                self.set_up(|status| status.soloist = SoloistStatus::NeedsKey);
            }
            Command::SaveSoloistKey(_) if self.first_run => self.pair_later(),
            Command::SaveSoloistKey(_) | Command::RestartSoloist => self.set_up(|status| {
                status.soloist = ready();
            }),
            Command::Play(PlayRequest::Tracks { uris, start_index }) => {
                *lock(&self.playing) = Playing {
                    context: None,
                    songs: uris.iter().filter_map(|uri| number(uri)).collect(),
                    at: start_index,
                };
                self.start_song();
            }
            Command::Play(PlayRequest::Context { uri, offset_uri }) => {
                self.play_context(&uri, offset_uri.as_deref());
            }
            Command::Resume => self.change_player(|state| state.status = PlaybackStatus::Playing),
            Command::Pause => self.change_player(|state| state.status = PlaybackStatus::Paused),
            Command::Next => self.skip(1),
            Command::Previous => {
                let songs = lock(&self.playing).songs.len();
                self.skip(songs.saturating_sub(1));
            }
            Command::Seek(position_ms) => {
                self.change_player(|state| state.position_ms = position_ms);
            }
            Command::Volume(volume) => self.change_player(|state| state.volume = volume),
            Command::Shuffle(enabled) => self.change_player(|state| state.shuffle = enabled),
            Command::Repeat(mode) => self.change_player(|state| state.repeat = mode),
            Command::SetSaved { uri, saved } => {
                if saved {
                    lock(&self.saved).insert(uri);
                } else {
                    lock(&self.saved).remove(&uri);
                }
            }
            Command::AddToPlaylist { playlist, uris } => {
                let added = uris.iter().filter_map(|uri| number(uri));
                self.change_playlist(&playlist, |_, songs| songs.extend(added));
            }
            Command::RemoveFromPlaylist { playlist, uri } => {
                self.change_playlist(&playlist, |_, songs| {
                    songs.retain(|n| Some(*n) != number(&uri));
                });
            }
            Command::UpdatePlaylist {
                playlist,
                name,
                description,
            } => self.change_playlist(&playlist, |card, _| {
                card.name = name;
                if let Some(about) = &mut card.playlist {
                    about.description = description;
                }
            }),
            Command::RemovePlaylist(id) => {
                self.check_refusal()?;
                lock(&self.playlists).retain(|card| card.id != id);
            }
            Command::Transfer(device) => self.move_playback(device),
            Command::Remote { command, .. } => self.change_elsewhere(|playback| {
                let state = &mut playback.state;
                match command {
                    RemoteCommand::Resume => state.status = PlaybackStatus::Playing,
                    RemoteCommand::Pause => state.status = PlaybackStatus::Paused,
                    RemoteCommand::Next | RemoteCommand::Previous => {
                        state.track = Some(track_row(31).track);
                        state.position_ms = 0;
                    }
                    RemoteCommand::Seek(position_ms) => state.position_ms = position_ms,
                    RemoteCommand::Shuffle(enabled) => state.shuffle = enabled,
                    RemoteCommand::Repeat(mode) => state.repeat = mode,
                }
            }),
            Command::RemoteVolume { volume, .. } => self.change_elsewhere(|playback| {
                playback.device.volume = Some(volume);
                playback.state.volume = volume;
            }),
            Command::PlayOn { request, .. } => {
                let uri = match &request {
                    PlayRequest::Tracks { uris, start_index } => uris.get(*start_index),
                    PlayRequest::Context { offset_uri, .. } => offset_uri.as_ref(),
                };
                let song = uri.and_then(|uri| number(uri)).unwrap_or(0);
                self.change_elsewhere(|playback| {
                    playback.state.track = Some(track_row(song).track);
                    playback.state.status = PlaybackStatus::Playing;
                    playback.state.position_ms = 0;
                });
            }
            Command::OpenInSpotify(_)
            | Command::OpenHelp(_)
            | Command::SavePreferences(_)
            | Command::SavePlaylistLayout(_) => {}
            Command::RenameDevice(name) => {
                lock(&self.options).device_name = Some(name.clone());
                self.set_up(|status| {
                    status.soloist = SoloistStatus::Ready { device_name: name };
                });
            }
            Command::SetAudioDevice(id) => lock(&self.options).audio_device = id,
            Command::SaveThemes(themes) => lock(&self.options).themes = themes,
            Command::CheckForUpdate => {
                self.update
                    .send_replace(UpdateState::Available("9.9.9".into()));
            }
            Command::InstallUpdate => {
                self.update.send_replace(UpdateState::Downloading(0.5));
            }
            Command::SetAutostart(enabled) => lock(&self.options).autostart = enabled,
        }
        Ok(())
    }

    async fn extras_artist(&self, id: &str) -> Option<Arc<Artist>> {
        let n = made_up(id, 'r').ok()?;
        self.has_extras()
            .then(|| Arc::new(artist_extras(n as usize)))
    }

    async fn extras_profile(&self, user: &str) -> Option<Arc<Profile>> {
        let found = user_profile(user)?;
        self.has_extras().then(|| Arc::new(found))
    }

    async fn extras_album_plays(&self, id: &str) -> Option<Arc<Plays>> {
        let n = made_up(id, 'a').ok()?;
        self.has_extras().then(|| Arc::new(album_plays(n)))
    }

    async fn extras_choice(&self) -> Option<ExtrasChoice> {
        Some(*lock(&self.extras))
    }

    fn set_extras_account(&self, account: Option<&str>) {
        *lock(&self.extras_account) = account.map(str::to_owned);
    }

    async fn accept_extras(&self) -> Result<()> {
        self.pause_like_a_person().await;
        *lock(&self.extras) = ExtrasChoice::Accepted;
        self.extras_accepted.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }

    async fn decline_extras(&self) -> Result<()> {
        *lock(&self.extras) = ExtrasChoice::Declined;
        Ok(())
    }

    async fn forget_extras(&self) -> Result<()> {
        *lock(&self.extras) = ExtrasChoice::NotAsked;
        *lock(&self.extras_account) = None;
        Ok(())
    }
}
