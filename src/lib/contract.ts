// The commands and events Rust offers. Rust serializes these as camelCase.

export type RepeatMode = "off" | "context" | "track";
export type PlaybackStatus = "idle" | "playing" | "paused" | "buffering";

export interface NamedRef {
  id: string | null;
  uri: string | null;
  name: string;
}

export interface Track {
  id: string | null;
  uri: string;
  name: string;
  durationMs: number;
  explicit: boolean;
  playable: boolean;
  artists: NamedRef[];
  album: NamedRef | null;
  imageUrl: string | null;
}

export interface TrackRow extends Track {
  addedAt: string | null;
  // Index in Spotify's own list. Skipped entries leave gaps, so edits use this.
  position: number;
}

export interface Card {
  kind: "album" | "artist" | "playlist";
  id: string;
  uri: string;
  name: string;
  subtitle: string;
  imageUrl: string | null;
  // True for playlists the user can add tracks to.
  editable: boolean;
  // True for playlists the user made.
  owned: boolean;
  // Known for most playlists, null for anything else.
  songCount: number | null;
  // Only known for albums.
  albumKind?: "album" | "single" | "compilation" | null;
  releaseYear?: string | null;
}

export interface Page<T> {
  items: T[];
  total: number;
  nextOffset: number | null;
}

export interface Profile {
  id: string;
  name: string;
  imageUrl: string | null;
}

export interface AlbumDetail {
  card: Card;
  artists: NamedRef[];
  releaseDate: string | null;
  tracks: Page<Track>;
}

export interface ArtistDetail {
  card: Card;
  albums: Page<Card>;
}

export interface PlaylistDetail {
  card: Card;
  description: string;
  ownerName: string;
  editable: boolean;
  public: boolean;
  snapshotId: string;
  // Null when Spotify doesn't let this app read the playlist's tracks.
  tracks: Page<TrackRow> | null;
}

export interface SearchResults {
  tracks: Track[];
  albums: Card[];
  artists: Card[];
  playlists: Card[];
}

export interface HomeFeed {
  recentTracks: Track[];
  topTracks: Track[];
  topArtists: Card[];
}

export interface Device {
  id: string | null;
  name: string;
  kind: string;
  active: boolean;
  restricted: boolean;
  isThisApp: boolean;
}

export interface PlayerState {
  status: PlaybackStatus;
  track: Track | null;
  contextUri: string | null;
  positionMs: number;
  // Unix time in ms when positionMs was true. Extrapolate from it while playing.
  positionAt: number;
  volume: number;
  shuffle: boolean;
  repeat: RepeatMode;
  active: boolean;
}

export interface QueueEntry {
  source: "context" | "queue" | "autoplay";
  track: Track;
}

export interface Queue {
  previous: QueueEntry[];
  upcoming: QueueEntry[];
}

export type SoloistStatus =
  | { state: "notInstalled" }
  | { state: "installing"; receivedBytes: number; totalBytes: number | null }
  | { state: "needsKey" }
  | { state: "starting" }
  | { state: "needsPairing"; deviceName: string }
  | { state: "ready"; deviceName: string }
  | { state: "expired" }
  | { state: "failed"; message: string };

export interface SetupStatus {
  hasClientId: boolean;
  signedIn: boolean;
  soloist: SoloistStatus;
}

export type ErrorKind =
  | "notSignedIn"
  | "playerUnavailable"
  | "forbidden"
  | "notFound"
  | "rateLimited"
  | "network"
  | "invalidInput"
  | "internal";

// Every command rejects with this shape.
export interface AppError {
  kind: ErrorKind;
  message: string;
  retryAfterSecs?: number;
}

export type PlayRequest =
  // offsetUri starts an album or playlist at that track.
  | { type: "context"; uri: string; offsetUri?: string }
  | { type: "tracks"; uris: string[]; startIndex: number };

export interface Commands {
  // Setup
  get_setup_status: { args: void; result: SetupStatus };
  save_client_id: { args: { clientId: string }; result: void };
  sign_in: { args: void; result: Profile };
  sign_out: { args: void; result: void };
  install_soloist: { args: void; result: void };
  save_soloist_key: { args: { key: string }; result: void };
  restart_soloist: { args: void; result: void };

  // Library and browsing. offset defaults to 0.
  get_profile: { args: void; result: Profile };
  get_home: { args: void; result: HomeFeed };
  search: { args: { query: string }; result: SearchResults };
  get_playlists: { args: { offset: number }; result: Page<Card> };
  get_saved_tracks: { args: { offset: number }; result: Page<TrackRow> };
  get_saved_albums: { args: { offset: number }; result: Page<Card> };
  get_followed_artists: { args: void; result: Card[] };
  get_album: { args: { id: string }; result: AlbumDetail };
  get_album_tracks: { args: { id: string; offset: number }; result: Page<Track> };
  get_artist: { args: { id: string }; result: ArtistDetail };
  get_artist_albums: { args: { id: string; offset: number }; result: Page<Card> };
  get_playlist: { args: { id: string }; result: PlaylistDetail };
  get_playlist_tracks: {
    args: { id: string; offset: number };
    result: Page<TrackRow>;
  };

  // Editing. URIs may be tracks, albums, artists or playlists.
  check_saved: { args: { uris: string[] }; result: boolean[] };
  set_saved: { args: { uris: string[]; saved: boolean }; result: void };
  create_playlist: { args: { name: string; description: string }; result: Card };
  update_playlist: {
    args: { id: string; name: string; description: string };
    result: void;
  };
  add_to_playlist: { args: { id: string; uris: string[] }; result: void };
  remove_from_playlist: { args: { id: string; uris: string[] }; result: void };
  move_playlist_track: {
    // Both are TrackRow positions, as they were before the move.
    args: { id: string; from: number; insertBefore: number };
    result: void;
  };

  // Player
  get_player_state: { args: void; result: PlayerState };
  get_queue: { args: void; result: Queue };
  play: { args: { request: PlayRequest }; result: void };
  resume: { args: void; result: void };
  pause: { args: void; result: void };
  skip_next: { args: void; result: void };
  skip_previous: { args: void; result: void };
  seek: { args: { positionMs: number }; result: void };
  set_volume: { args: { volume: number }; result: void };
  set_shuffle: { args: { enabled: boolean }; result: void };
  set_repeat: { args: { mode: RepeatMode }; result: void };
  add_to_queue: { args: { uri: string }; result: void };
  get_devices: { args: void; result: Device[] };
  transfer_playback: { args: { deviceId: string }; result: void };
}

export interface Events {
  "player://state": PlayerState;
  "player://queue": Queue;
  "setup://status": SetupStatus;
}
