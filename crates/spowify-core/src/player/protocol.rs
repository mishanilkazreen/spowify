//! Defines Soloist's WebSocket messages and converts them to model types.

use serde::{Deserialize, Serialize};

use crate::model::{
    self, NamedRef, PlaybackStatus, PlayerState, Queue, QueueEntry, QueueSource, RepeatMode, Track,
};

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "command", rename_all = "snake_case")]
pub(super) enum Command {
    GetState,
    GetQueue,
    Play {
        #[serde(skip_serializing_if = "Option::is_none")]
        uri: Option<String>,
    },
    Pause,
    SkipNext,
    SkipPrev,
    Seek {
        position_ms: u64,
    },
    SetVolume {
        volume: u8,
    },
    SetShuffle {
        enabled: bool,
    },
    SetRepeatContext {
        enabled: bool,
    },
    SetRepeatTrack {
        enabled: bool,
    },
    AddToQueue {
        uri: String,
    },
    Activate,
}

impl Command {
    /// Returns the command name that Soloist repeats in `command_result`.
    pub(super) fn name(&self) -> &'static str {
        match self {
            Self::GetState => "get_state",
            Self::GetQueue => "get_queue",
            Self::Play { .. } => "play",
            Self::Pause => "pause",
            Self::SkipNext => "skip_next",
            Self::SkipPrev => "skip_prev",
            Self::Seek { .. } => "seek",
            Self::SetVolume { .. } => "set_volume",
            Self::SetShuffle { .. } => "set_shuffle",
            Self::SetRepeatContext { .. } => "set_repeat_context",
            Self::SetRepeatTrack { .. } => "set_repeat_track",
            Self::AddToQueue { .. } => "add_to_queue",
            Self::Activate => "activate",
        }
    }

    pub(super) fn to_json(&self) -> serde_json::Result<String> {
        #[derive(Serialize)]
        struct Envelope<'a> {
            r#type: &'static str,
            #[serde(flatten)]
            command: &'a Command,
        }
        serde_json::to_string(&Envelope {
            r#type: "command",
            command: self,
        })
    }

    /// Returns the commands for a repeat mode, in an order that avoids a wrong mode in between.
    pub(super) fn repeat(mode: RepeatMode) -> Vec<Self> {
        let context = |enabled| Self::SetRepeatContext { enabled };
        let track = |enabled| Self::SetRepeatTrack { enabled };
        match mode {
            RepeatMode::Off => vec![track(false), context(false)],
            RepeatMode::Context => vec![track(false), context(true)],
            RepeatMode::Track => vec![context(false), track(true)],
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(super) enum Event {
    AuthState {
        #[serde(default)]
        logged_in: bool,
        #[serde(default)]
        is_active: bool,
        device_name: Option<String>,
    },
    PlaybackState(Box<Snapshot>),
    PositionSync {
        position: Position,
    },
    TrackChanged {
        item: Option<Box<Entity>>,
    },
    PlaybackChanged {
        status: Status,
    },
    VolumeChanged {
        volume: u8,
    },
    DeviceChanged {
        #[serde(default)]
        is_active: bool,
    },
    ContextChanged {
        context: Option<Box<Entity>>,
    },
    OptionsChanged {
        options: Options,
    },
    QueueChanged {
        #[serde(default)]
        previous: Vec<Entry>,
        #[serde(default)]
        upcoming: Vec<Entry>,
    },
    CommandResult {
        command: String,
    },
    Error {
        #[serde(default)]
        message: String,
    },
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(super) struct Snapshot {
    status: Status,
    item: Option<Entity>,
    context: Option<Entity>,
    position: Option<Position>,
    volume: Option<u8>,
    is_active: Option<bool>,
    options: Option<Options>,
    audio_quality: Option<AudioQuality>,
}

#[derive(Debug, Default, Clone, Copy, Deserialize)]
#[serde(default)]
struct AudioQuality {
    tier: Option<Tier>,
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Tier {
    Low,
    Normal,
    High,
    VeryHigh,
    Lossless,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Default, Clone, Copy, Deserialize)]
#[serde(default)]
pub(super) struct Position {
    position_ms: u64,
    timestamp_ms: u64,
}

#[derive(Debug, Default, Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Status {
    #[default]
    Idle,
    Playing,
    Paused,
    Buffering,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Default, Clone, Copy, Deserialize)]
#[serde(default)]
pub(super) struct Options {
    shuffle: bool,
    repeat: Repeat,
}

#[derive(Debug, Default, Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Repeat {
    #[default]
    Off,
    Context,
    Track,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(super) struct Entry {
    source: Source,
    item: Entity,
}

#[derive(Debug, Default, Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Source {
    #[default]
    Context,
    Queue,
    Autoplay,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(super) struct Entity {
    uri: String,
    decorations: Decorations,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Decorations {
    identity: Identity,
    visual_identity: VisualIdentity,
    parent: Option<Box<Related>>,
    creators: Vec<Related>,
    playback: Playback,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Identity {
    name: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct VisualIdentity {
    cover: Vec<Cover>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Cover {
    url: String,
    size: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Related {
    entity: Entity,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Playback {
    duration_ms: u64,
    // Spotify doesn't document what a rating looks like.
    content_ratings: Vec<serde_json::Value>,
}

impl Snapshot {
    pub(super) fn apply(self, state: &mut PlayerState) {
        state.status = self.status.into();
        state.track = self.item.and_then(Entity::into_track);
        state.context_uri = self.context.and_then(Entity::into_context_uri);
        if let Some(position) = self.position {
            position.apply(state);
        }
        if let Some(options) = self.options {
            options.apply(state);
        }
        state.volume = self.volume.unwrap_or(state.volume);
        state.active = self.is_active.unwrap_or(state.active);
        state.quality = self.audio_quality.and_then(AudioQuality::named);
    }

    pub(super) fn volume(&self) -> Option<u8> {
        self.volume
    }
}

impl AudioQuality {
    fn named(self) -> Option<model::AudioQuality> {
        Some(match self.tier? {
            Tier::Low => model::AudioQuality::Low,
            Tier::Normal => model::AudioQuality::Normal,
            Tier::High => model::AudioQuality::High,
            Tier::VeryHigh => model::AudioQuality::VeryHigh,
            Tier::Lossless => model::AudioQuality::Lossless,
            Tier::Unknown => return None,
        })
    }
}

impl Position {
    pub(super) fn apply(self, state: &mut PlayerState) {
        state.position_ms = self.position_ms;
        state.position_at = self.timestamp_ms;
    }
}

impl Options {
    pub(super) fn apply(self, state: &mut PlayerState) {
        state.shuffle = self.shuffle;
        state.repeat = match self.repeat {
            Repeat::Off | Repeat::Unknown => RepeatMode::Off,
            Repeat::Context => RepeatMode::Context,
            Repeat::Track => RepeatMode::Track,
        };
    }
}

impl From<Status> for PlaybackStatus {
    fn from(status: Status) -> Self {
        match status {
            Status::Idle | Status::Unknown => Self::Idle,
            Status::Playing => Self::Playing,
            Status::Paused => Self::Paused,
            Status::Buffering => Self::Buffering,
        }
    }
}

impl Entity {
    pub(super) fn into_context_uri(self) -> Option<String> {
        // Soloist uses `spotify:webapi:` for a plain list of tracks.
        let is_real = !self.uri.is_empty() && !self.uri.starts_with("spotify:webapi:");
        is_real.then_some(self.uri)
    }

    pub(super) fn into_track(self) -> Option<Track> {
        let Decorations {
            identity,
            visual_identity,
            parent,
            creators,
            playback,
        } = self.decorations;
        if self.uri.is_empty() && identity.name.is_empty() {
            return None;
        }

        let parent = parent.map(|parent| parent.entity);
        let image_url = preferred_cover(&visual_identity.cover)
            .or_else(|| preferred_cover(&parent.as_ref()?.decorations.visual_identity.cover))
            .map(|cover| cover.url.clone());
        let explicit = playback
            .content_ratings
            .iter()
            .any(|rating| rating.to_string().to_ascii_lowercase().contains("explicit"));

        Some(Track {
            id: id_of(&self.uri),
            uri: self.uri,
            name: identity.name,
            duration_ms: playback.duration_ms,
            explicit,
            playable: true,
            artists: creators
                .into_iter()
                .map(|creator| creator.entity.into_named_ref())
                .collect(),
            album: parent.map(Entity::into_named_ref),
            image_url,
            image_sizes: Vec::new(),
        })
    }

    fn into_named_ref(self) -> NamedRef {
        NamedRef {
            id: id_of(&self.uri),
            uri: (!self.uri.is_empty()).then_some(self.uri),
            name: self.decorations.identity.name,
        }
    }
}

fn id_of(uri: &str) -> Option<String> {
    let (_, id) = uri.rsplit_once(':')?;
    (!id.is_empty()).then(|| id.to_owned())
}

fn preferred_cover(covers: &[Cover]) -> Option<&Cover> {
    let rank = |cover: &&Cover| match cover.size.as_str() {
        "large" => 0,
        "default" => 1,
        "xlarge" => 2,
        _ => 3,
    };
    covers
        .iter()
        .filter(|cover| !cover.url.is_empty())
        .min_by_key(rank)
}

pub(super) fn queue_from(previous: Vec<Entry>, upcoming: Vec<Entry>) -> Queue {
    let convert = |entries: Vec<Entry>| {
        entries
            .into_iter()
            .filter_map(|entry| {
                let source = match entry.source {
                    Source::Context | Source::Unknown => QueueSource::Context,
                    Source::Queue => QueueSource::Queue,
                    Source::Autoplay => QueueSource::Autoplay,
                };
                let track = entry.item.into_track()?;
                Some(QueueEntry { source, track })
            })
            .collect()
    };
    Queue {
        previous: convert(previous),
        upcoming: convert(upcoming),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn parse(value: serde_json::Value) -> Event {
        serde_json::from_value(value).expect("event should parse")
    }

    #[test]
    fn playback_state_becomes_player_state() {
        let event = parse(json!({
            "type": "playback_state",
            "status": "playing",
            "item": {
                "uri": "spotify:track:abc",
                "entity_type": "track",
                "decorations": {
                    "identity": {"name": "Song"},
                    "visual_identity": {"cover": [
                        {"url": "https://i/small", "size": "small"},
                        {"url": "https://i/large", "size": "large"}
                    ]},
                    "parent": {"entity": {"uri": "spotify:album:al",
                        "decorations": {"identity": {"name": "Album"}}}},
                    "creators": [{"entity": {"uri": "spotify:artist:ar",
                        "decorations": {"identity": {"name": "Artist"}}}}],
                    "playback": {"duration_ms": 210000, "content_ratings": []}
                }
            },
            "context": {"uri": "spotify:playlist:p"},
            "position": {"position_ms": 45000, "timestamp_ms": 1747654321000u64, "speed": 1.0},
            "volume": 65,
            "is_active": true,
            "options": {"shuffle": true, "repeat": "track"},
            "something_new": 1
        }));
        let Event::PlaybackState(snapshot) = event else {
            panic!("wrong event");
        };
        let mut state = PlayerState::default();
        snapshot.apply(&mut state);

        assert_eq!(state.status, PlaybackStatus::Playing);
        assert_eq!(state.context_uri.as_deref(), Some("spotify:playlist:p"));
        assert_eq!(
            (state.position_ms, state.position_at),
            (45000, 1747654321000)
        );
        assert_eq!(
            (state.volume, state.shuffle, state.active),
            (65, true, true)
        );
        assert_eq!(state.repeat, RepeatMode::Track);
        let track = state.track.expect("track");
        assert_eq!(track.id.as_deref(), Some("abc"));
        assert_eq!(track.image_url.as_deref(), Some("https://i/large"));
        assert_eq!(track.album.expect("album").name, "Album");
        assert_eq!(track.artists[0].id.as_deref(), Some("ar"));
        assert!(!track.explicit);
    }

    #[test]
    fn the_quality_tier_is_read_and_unknown_ones_are_ignored() {
        let quality = |tier: &str| {
            let Event::PlaybackState(snapshot) =
                parse(json!({"type": "playback_state", "audio_quality": {"tier": tier}}))
            else {
                panic!("wrong event");
            };
            let mut state = PlayerState::default();
            snapshot.apply(&mut state);
            state.quality
        };
        assert_eq!(quality("very_high"), Some(model::AudioQuality::VeryHigh));
        assert_eq!(quality("lossless"), Some(model::AudioQuality::Lossless));
        assert_eq!(quality("hologram"), None);
    }

    #[test]
    fn missing_and_null_fields_are_tolerated() {
        let Event::PlaybackState(snapshot) =
            parse(json!({"type": "playback_state", "item": null, "status": "warping"}))
        else {
            panic!("wrong event");
        };
        let mut state = PlayerState {
            volume: 30,
            ..PlayerState::default()
        };
        snapshot.apply(&mut state);
        assert_eq!(state.status, PlaybackStatus::Idle);
        assert_eq!(state.track, None);
        assert_eq!(state.volume, 30);

        let Event::QueueChanged { previous, upcoming } = parse(json!({
            "type": "queue_changed",
            "upcoming": [
                {"item": {"uri": "spotify:track:a", "decorations": {}}},
                {"source": "mystery", "item": {"uri": "spotify:track:b"}},
                {}
            ]
        })) else {
            panic!("wrong event");
        };
        let queue = queue_from(previous, upcoming);
        assert!(queue.previous.is_empty());
        assert_eq!(queue.upcoming.len(), 2);
        assert_eq!(queue.upcoming[1].source, QueueSource::Context);
    }

    #[test]
    fn unknown_events_parse_as_unknown() {
        let event = parse(json!({"type": "lyrics_changed", "lines": []}));
        assert!(matches!(event, Event::Unknown));
    }

    #[test]
    fn web_api_placeholder_is_not_a_context() {
        let entity = Entity {
            uri: "spotify:webapi:123".into(),
            ..Entity::default()
        };
        assert_eq!(entity.into_context_uri(), None);
    }

    #[test]
    fn commands_serialize_to_the_documented_shape() {
        let json = |command: Command| command.to_json().expect("serializes");
        assert_eq!(
            json(Command::Play { uri: None }),
            r#"{"type":"command","command":"play"}"#
        );
        assert_eq!(
            json(Command::Seek { position_ms: 5 }),
            r#"{"type":"command","command":"seek","position_ms":5}"#
        );
        assert_eq!(
            json(Command::SkipPrev),
            r#"{"type":"command","command":"skip_prev"}"#
        );
    }
}
