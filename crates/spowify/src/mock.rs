//! Provides made-up songs and a fake player for `--mock` and tests.

use std::collections::{HashMap, HashSet};
use std::io::Cursor;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

use chrono::{SecondsFormat, TimeDelta, Utc};

use image::{ImageFormat, Rgb, RgbImage};
use spowify_core::error::{AppError, ErrorKind, Result};
use spowify_core::lyrics::{Line, Lyrics, Song};
use spowify_core::model::{
    NamedRef, PlaybackStatus, PlayerState, Queue, QueueEntry, QueueSource, SoloistStatus, Track,
};
use spowify_core::spotify::{
    AlbumDetail, AlbumKind, ArtistDetail, ArtistFacts, Card, CardKind, Device, HeardTrack, Page,
    PlayRequest, PlaylistAbout, PlaylistDetail, Profile, Release, SearchResults, TrackRow,
};
use spowify_core::{Preferences, SetupStatus};
use tokio::sync::watch;

use crate::backend::{Backend, Command};
use crate::covers::Fetch;
use crate::format::now_ms;

const SONGS: u32 = 230;
const PLAYLISTS: u32 = 24;
const ALBUMS_MADE: u32 = 29;
const ALBUM_SONGS: u32 = 8;
const FOUND: usize = 10;
const HEARD: u32 = 50;
const PAGE: u32 = 50;
const DEVICE_NAME: &str = "Spowify (mock)";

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
    TrackRow {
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
    }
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
    album as usize % ARTISTS.len()
}

pub fn playlist(n: u32) -> Card {
    Card {
        kind: CardKind::Playlist,
        id: format!("p{n}"),
        uri: format!("spotify:playlist:p{n}"),
        name: match n as usize / MIXES.len() {
            0 => MIXES[n as usize].into(),
            again => format!("{} {}", MIXES[n as usize % MIXES.len()], again + 1),
        },
        subtitle: owner(n).into(),
        image_url: Some(format!("https://covers.invalid/{}", 40 + n)),
        image_sizes: Vec::new(),
        editable: n % 3 != 2,
        owned: n % 3 != 2,
        song_count: Some(song_count(n)),
        album_kind: None,
        release_year: None,
        artists: Vec::new(),
        playlist: Some(PlaylistAbout {
            owner: owner(n).into(),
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
    Card {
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
    }
}

pub fn artist(n: usize) -> Card {
    Card {
        kind: CardKind::Artist,
        id: format!("r{n}"),
        uri: format!("spotify:artist:r{n}"),
        name: ARTISTS[n].into(),
        subtitle: "Artist".into(),
        image_url: Some(format!("https://covers.invalid/{}", 110 + n)),
        image_sizes: Vec::new(),
        editable: false,
        owned: false,
        song_count: None,
        album_kind: None,
        release_year: None,
        artists: Vec::new(),
        playlist: None,
    }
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

pub fn artist_facts(n: usize) -> ArtistFacts {
    let theirs: Vec<Card> = (0..ALBUMS_MADE)
        .filter(|album| artist_of(*album) == n)
        .map(album)
        .collect();
    let singles = theirs
        .iter()
        .filter(|card| card.album_kind == Some(AlbumKind::Single))
        .count();
    let count = |count: usize| u32::try_from(count).unwrap_or(u32::MAX);
    let newest = theirs.iter().max_by_key(|card| card.release_year.clone());
    ArtistFacts {
        albums: count(theirs.len() - singles),
        singles_and_eps: count(singles),
        latest: newest.map(|album| Release {
            album: album.clone(),
            date: album.release_year.clone(),
        }),
        first_year: theirs.iter().filter_map(|c| c.release_year.clone()).min(),
    }
}

fn albums_by(artist: usize, offset: u32) -> Page<Card> {
    let theirs: Vec<u32> = (0..ALBUMS_MADE)
        .filter(|n| artist_of(*n) == artist)
        .collect();
    let total = u32::try_from(theirs.len()).unwrap_or(u32::MAX);
    page(offset, total, |at| album(theirs[at as usize]))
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

impl Fetch for Covers {
    async fn fetch(&self, url: &str) -> std::result::Result<Vec<u8>, String> {
        let number = url.rsplit('/').next().and_then(|n| n.parse().ok());
        let n: u32 = number.ok_or("no such cover")?;
        let shade = |step: u32| u8::try_from(50 + (n * step) % 170).unwrap_or(u8::MAX);
        let ground = Rgb([shade(53), shade(97), shade(151)]);
        let disc = Rgb([shade(29), shade(71), shade(113)]);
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
    fail_songs: AtomicBool,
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
            fail_songs: AtomicBool::new(scenario == Scenario::Error),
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

    async fn preferences(&self) -> Preferences {
        Preferences::default()
    }

    async fn profile(&self) -> Result<Profile> {
        Ok(Profile {
            id: "robin".into(),
            name: PEOPLE[0].into(),
            image_url: Some("https://covers.invalid/151".into()),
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
        let text = text.trim().to_lowercase();
        let matches = |name: &str| name.to_lowercase().contains(&text);
        let playlists = lock(&self.playlists).clone();
        let cards = |cards: &mut dyn Iterator<Item = Card>| {
            cards
                .filter(|card| matches(&card.name))
                .take(FOUND)
                .collect()
        };
        Ok(SearchResults {
            tracks: (0..SONGS)
                .map(|n| track_row(n).track)
                .filter(|song| matches(&song.name))
                .take(FOUND)
                .collect(),
            albums: cards(&mut (0..ALBUMS_MADE).map(album)),
            artists: cards(&mut (0..ARTISTS.len()).map(artist)),
            playlists: cards(&mut playlists.into_iter()),
        })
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

    async fn lyrics(&self, song: &Song) -> Result<Lyrics> {
        let number: Option<u32> = song.title.rsplit(' ').next().and_then(|n| n.parse().ok());
        // Titles count from 1.
        Ok(lyrics(number.unwrap_or(1) - 1))
    }

    async fn artist(&self, id: &str) -> Result<ArtistDetail> {
        let n = made_up(id, 'r')?;
        Ok(artist_detail(n as usize))
    }

    async fn artist_albums(&self, id: &str, offset: u32) -> Result<Page<Card>> {
        let n = made_up(id, 'r')?;
        Ok(albums_by(n as usize, offset))
    }

    async fn artist_facts(&self, id: &str) -> Result<ArtistFacts> {
        let n = made_up(id, 'r')?;
        Ok(artist_facts(n as usize))
    }

    async fn top_artists(&self) -> Result<Vec<Card>> {
        Ok((0..ARTISTS.len()).rev().map(artist).collect())
    }

    async fn check_saved(&self, uris: &[String]) -> Result<Vec<bool>> {
        let saved = lock(&self.saved);
        Ok(uris.iter().map(|uri| saved.contains(uri)).collect())
    }

    async fn devices(&self) -> Result<Vec<Device>> {
        let device = |id: &str, name: &str, active| Device {
            id: Some(id.into()),
            name: name.into(),
            kind: "Computer".into(),
            active,
            restricted: false,
            is_this_app: name == DEVICE_NAME,
        };
        Ok(vec![
            device("here", DEVICE_NAME, true),
            device("kitchen", "Kitchen speaker", false),
        ])
    }

    async fn run(&self, command: Command) -> Result<()> {
        match command {
            Command::SaveClientId(_) => self.set_up(|status| status.has_client_id = true),
            Command::SignIn => self.set_up(|status| status.signed_in = true),
            Command::SignOut => self.set_up(|status| status.signed_in = false),
            Command::InstallSoloist => {
                self.set_up(|status| status.soloist = SoloistStatus::NeedsKey);
            }
            Command::SaveSoloistKey(_) | Command::RestartSoloist => self.set_up(|status| {
                status.soloist = SoloistStatus::Ready {
                    device_name: DEVICE_NAME.into(),
                };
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
            Command::Transfer(_) | Command::OpenInSpotify(_) | Command::SavePreferences(_) => {}
        }
        Ok(())
    }
}
