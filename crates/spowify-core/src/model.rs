//! Types shared by the player, the Web API client and the interface.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NamedRef {
    pub id: Option<String>,
    pub uri: Option<String>,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Track {
    pub id: Option<String>,
    pub uri: String,
    pub name: String,
    pub duration_ms: u64,
    pub explicit: bool,
    pub playable: bool,
    pub artists: Vec<NamedRef>,
    pub album: Option<NamedRef>,
    pub image_url: Option<String>,
    /// Every size of the cover, if known.
    #[serde(skip)]
    pub image_sizes: Vec<ImageSize>,
}

/// One of the sizes Spotify offers a picture in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageSize {
    pub url: String,
    /// The shorter side in pixels.
    pub side: u32,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RepeatMode {
    #[default]
    Off,
    Context,
    Track,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum PlaybackStatus {
    #[default]
    Idle,
    Playing,
    Paused,
    Buffering,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlayerState {
    pub status: PlaybackStatus,
    pub track: Option<Track>,
    pub context_uri: Option<String>,
    pub position_ms: u64,
    /// Unix time in ms when `position_ms` was measured.
    pub position_at: u64,
    pub volume: u8,
    pub shuffle: bool,
    pub repeat: RepeatMode,
    pub active: bool,
    /// The quality of the current song, if the player says.
    pub quality: Option<AudioQuality>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum AudioQuality {
    Low,
    Normal,
    High,
    VeryHigh,
    Lossless,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum QueueSource {
    Context,
    Queue,
    Autoplay,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QueueEntry {
    pub source: QueueSource,
    pub track: Track,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Queue {
    pub previous: Vec<QueueEntry>,
    pub upcoming: Vec<QueueEntry>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(
    tag = "state",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum SoloistStatus {
    NotInstalled,
    Installing {
        received_bytes: u64,
        total_bytes: Option<u64>,
    },
    NeedsKey,
    Starting,
    NeedsPairing {
        device_name: String,
    },
    Ready {
        device_name: String,
    },
    Expired,
    Failed {
        message: String,
    },
}
