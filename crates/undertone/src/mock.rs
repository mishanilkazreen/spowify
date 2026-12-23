//! Invented songs and a player that only pretends, for `--mock` and for tests.

use std::collections::HashSet;
use std::io::Cursor;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

use image::{ImageFormat, Rgb, RgbImage};
use tokio::sync::watch;
use undertone_core::SetupStatus;
use undertone_core::error::{AppError, ErrorKind, Result};
use undertone_core::model::{
    NamedRef, PlaybackStatus, PlayerState, Queue, QueueEntry, QueueSource, SoloistStatus, Track,
};
use undertone_core::spotify::{Card, CardKind, Device, Page, PlayRequest, TrackRow};

use crate::backend::{Backend, Command};
use crate::covers::Fetch;
use crate::format::now_ms;

const SONGS: u32 = 230;
const PLAYLISTS: u32 = 24;
const PAGE: u32 = 50;
const DEVICE_NAME: &str = "Undertone (mock)";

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

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Scenario {
    /// Signed in, with a song playing.
    #[default]
    Ready,
    /// Signed out, with no Soloist yet.
    Setup,
    /// Loading songs fails the first time.
    Error,
}

pub fn track_row(position: u32) -> TrackRow {
    let n = position as usize;
    TrackRow {
        track: Track {
            id: Some(format!("m{n}")),
            uri: format!("spotify:track:m{n}"),
            name: format!("{} {}", TITLES[n % TITLES.len()], n + 1),
            duration_ms: 120_000 + (position as u64 * 7_919) % 180_000,
            explicit: false,
            playable: n % 17 != 13,
            artists: vec![NamedRef {
                id: None,
                uri: None,
                name: ARTISTS[n % ARTISTS.len()].into(),
            }],
            album: Some(NamedRef {
                id: None,
                uri: None,
                name: ALBUMS[n % ALBUMS.len()].into(),
            }),
            image_url: Some(format!("https://covers.invalid/{}", n % 40)),
        },
        added_at: None,
        position,
    }
}

fn playlist(n: u32) -> Card {
    Card {
        kind: CardKind::Playlist,
        id: format!("p{n}"),
        uri: format!("spotify:playlist:p{n}"),
        name: format!("{} mix", TITLES[n as usize % TITLES.len()]),
        subtitle: format!("{} songs", 12 + n * 3),
        image_url: Some(format!("https://covers.invalid/{}", 40 + n)),
        editable: true,
    }
}

/// A plain picture of one colour.
pub fn png(width: u32, height: u32, rgb: [u8; 3]) -> Vec<u8> {
    let mut bytes = Cursor::new(Vec::new());
    let picture = RgbImage::from_pixel(width, height, Rgb(rgb));
    // Writing to memory only fails if the format is unsupported, and PNG is built in.
    let _ = picture.write_to(&mut bytes, ImageFormat::Png);
    bytes.into_inner()
}

/// Makes up a cover for any address. Every seventh is wide, to show it isn't cropped.
pub struct Covers;

impl Fetch for Covers {
    async fn fetch(&self, url: &str) -> Option<Vec<u8>> {
        let n: u32 = url.rsplit('/').next()?.parse().ok()?;
        let shade = |step: u32| u8::try_from(70 + (n * step) % 140).unwrap_or(u8::MAX);
        let height = if n % 7 == 3 { 200 } else { 300 };
        Some(png(300, height, [shade(53), shade(97), shade(151)]))
    }
}

pub struct Mock {
    player: watch::Sender<PlayerState>,
    queue: watch::Sender<Queue>,
    setup: watch::Sender<Option<SetupStatus>>,
    saved: Mutex<HashSet<String>>,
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
        let mock = Self {
            player: watch::Sender::default(),
            queue: watch::Sender::default(),
            setup: watch::Sender::new(Some(SetupStatus {
                has_client_id: signed_in,
                signed_in,
                soloist,
            })),
            saved: Mutex::new((0..SONGS).map(|n| format!("spotify:track:m{n}")).collect()),
            fail_songs: AtomicBool::new(scenario == Scenario::Error),
        };
        if signed_in {
            mock.start_song(1);
            mock.player.send_modify(|state| {
                state.position_ms = 42_000;
                state.volume = 65;
                state.active = true;
            });
        }
        mock
    }

    fn start_song(&self, n: u32) {
        let n = n % SONGS;
        self.player.send_modify(|state| {
            state.status = PlaybackStatus::Playing;
            state.track = Some(track_row(n).track);
            state.position_ms = 0;
            state.position_at = now_ms();
        });
        let upcoming = (n + 1..n + 13)
            .map(|next| QueueEntry {
                source: QueueSource::Context,
                track: track_row(next % SONGS).track,
            })
            .collect();
        self.queue.send_replace(Queue {
            previous: Vec::new(),
            upcoming,
        });
    }

    fn current(&self) -> u32 {
        let state = self.player.borrow();
        let id = state.track.as_ref().and_then(|track| track.id.as_deref());
        id.and_then(|id| id.strip_prefix('m'))
            .and_then(|n| n.parse().ok())
            .unwrap_or(0)
    }

    /// Changes the player, noting the position reached first.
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

    fn saved(&self) -> MutexGuard<'_, HashSet<String>> {
        self.saved.lock().unwrap_or_else(PoisonError::into_inner)
    }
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

    async fn playlists(&self, offset: u32) -> Result<Page<Card>> {
        Ok(page(offset, PLAYLISTS, playlist))
    }

    async fn saved_tracks(&self, offset: u32) -> Result<Page<TrackRow>> {
        if self.fail_songs.swap(false, Ordering::SeqCst) {
            return Err(AppError::new(
                ErrorKind::Network,
                "Couldn't reach Spotify. Check your connection and try again.",
            ));
        }
        Ok(page(offset, SONGS, track_row))
    }

    async fn is_saved(&self, uri: &str) -> Result<bool> {
        Ok(self.saved().contains(uri))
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
                let chosen = uris
                    .get(start_index)
                    .and_then(|uri| uri.strip_prefix("spotify:track:m"))
                    .and_then(|n| n.parse().ok());
                self.start_song(chosen.unwrap_or(0));
            }
            Command::Play(PlayRequest::Context { .. }) => self.start_song(0),
            Command::Resume => self.change_player(|state| state.status = PlaybackStatus::Playing),
            Command::Pause => self.change_player(|state| state.status = PlaybackStatus::Paused),
            Command::Next => self.start_song(self.current() + 1),
            Command::Previous => self.start_song(self.current() + SONGS - 1),
            Command::Seek(position_ms) => {
                self.change_player(|state| state.position_ms = position_ms);
            }
            Command::Volume(volume) => self.change_player(|state| state.volume = volume),
            Command::Shuffle(enabled) => self.change_player(|state| state.shuffle = enabled),
            Command::Repeat(mode) => self.change_player(|state| state.repeat = mode),
            Command::SetSaved { uri, saved } => {
                if saved {
                    self.saved().insert(uri);
                } else {
                    self.saved().remove(&uri);
                }
            }
            Command::Transfer(_) => {}
        }
        Ok(())
    }
}
