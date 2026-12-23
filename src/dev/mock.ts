import { emit } from "@tauri-apps/api/event";
import { mockIPC } from "@tauri-apps/api/mocks";
import type {
  Card,
  Commands,
  Page,
  PlayerState,
  Queue,
  SetupStatus,
  Track,
  TrackRow,
} from "../lib/contract";

const words = ["Lantern", "Quarry", "Salt", "Meridian", "Paper", "Orchard", "Low Tide", "Copper", "Fern", "Signal"];
const nouns = ["Hours", "Weather", "Letters", "Engine", "Rooms", "Static", "Harbour", "Geometry", "Season"];
const artistNames = ["Vesna Holloway", "The Milk Run", "Orrin Vale", "Kite Department", "Sable Arcade", "Ines Marlow", "North Pier Choir", "Tamsin Oduya"];
const palette = ["#7c8cf8", "#f2a65a", "#5fb8a5", "#d97a9b", "#b7a3e0", "#c9b458"];

const pick = <T>(list: T[], i: number) => list[i % list.length];
const title = (i: number) => `${pick(words, i * 7 + 3)} ${pick(nouns, i * 5 + 1)}`;

function art(i: number): string {
  const a = pick(palette, i);
  const b = pick(palette, i + 2);
  const svg = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 8 8"><path fill="${a}" d="M0 0h8v8H0z"/><path fill="#14161c" d="M${1 + (i % 3)} 1h2v6h-2z"/><path fill="${b}" d="M1 ${2 + (i % 4)}h6v2H1z"/></svg>`;
  return `data:image/svg+xml,${encodeURIComponent(svg)}`;
}

function track(i: number): Track {
  const artist = i % artistNames.length;
  const album = i % 12;
  return {
    id: `t${i}`,
    uri: `spotify:track:t${i}`,
    name: i % 17 === 4 ? `${title(i)} (a much longer alternate take recorded at the old station)` : title(i),
    durationMs: 140_000 + ((i * 7919) % 160_000),
    explicit: i % 7 === 2,
    playable: i % 11 !== 6,
    artists: [{ id: `r${artist}`, uri: `spotify:artist:r${artist}`, name: artistNames[artist] }],
    album: { id: `a${album}`, uri: `spotify:album:a${album}`, name: title(album + 40) },
    imageUrl: art(album),
  };
}

const row = (i: number): TrackRow => ({
  ...track(i),
  addedAt: new Date(2026, 10, 28 - (i % 27)).toISOString(),
  position: i,
});

// Every fifth raw position is a skipped entry, and the fourth row repeats the first.
const playlistRow = (i: number): TrackRow => ({
  ...row(i === 3 ? 0 : i),
  position: i + Math.floor(i / 5),
});

function card(kind: Card["kind"], i: number): Card {
  const prefix = { album: "a", artist: "r", playlist: "p" }[kind];
  const name = kind === "artist" ? pick(artistNames, i) : title(i + (kind === "album" ? 40 : 80));
  const subtitle = kind === "artist" ? "Artist" : kind === "album" ? pick(artistNames, i) : "Playlist";
  const editable = kind === "playlist" && i % 3 !== 2;
  const uri = `spotify:${kind}:${prefix}${i}`;
  const songCount = kind === "playlist" ? 12 + i * 3 : null;
  const imageUrl = art(i + 1);
  return { kind, id: `${prefix}${i}`, uri, name, subtitle, imageUrl, editable, owned: editable, songCount };
}

const range = <T>(count: number, make: (i: number) => T, from = 0) =>
  Array.from({ length: count }, (_, i) => make(i + from));

function page<T>(make: (i: number) => T, offset: number, total: number, size = 50): Page<T> {
  const count = Math.max(0, Math.min(size, total - offset));
  const next = offset + count;
  return { items: range(count, make, offset), total, nextOffset: next < total ? next : null };
}

export function installMock() {
  const fresh = new URLSearchParams(location.search).get("mock") === "setup";
  let setup: SetupStatus = fresh
    ? { hasClientId: false, signedIn: false, soloist: { state: "notInstalled" } }
    : { hasClientId: true, signedIn: true, soloist: { state: "ready", deviceName: "Undertone" } };
  let player: PlayerState = {
    status: "paused",
    track: track(1),
    contextUri: null,
    positionMs: 42_000,
    positionAt: Date.now(),
    volume: 60,
    shuffle: false,
    repeat: "off",
    active: true,
  };
  const queue: Queue = {
    previous: [{ source: "context", track: track(0) }],
    upcoming: range(9, (i) => ({ source: i < 2 ? "queue" : i > 6 ? "autoplay" : "context", track: track(i + 2) })),
  };

  const setSetup = (change: Partial<SetupStatus>) => {
    setup = { ...setup, ...change };
    emit("setup://status", setup);
  };
  const setPlayer = (change: Partial<PlayerState>) => {
    player = { ...player, positionAt: Date.now(), ...change };
    emit("player://state", player);
  };
  const position = () =>
    player.positionMs + (player.status === "playing" ? Date.now() - player.positionAt : 0);
  const profile = { id: "me", name: "Demo Listener", imageUrl: null };

  const handlers: { [K in keyof Commands]: (args: Commands[K]["args"]) => Commands[K]["result"] } = {
    get_setup_status: () => setup,
    save_client_id: () => setSetup({ hasClientId: true, signedIn: false }),
    sign_in: () => {
      setSetup({ signedIn: true });
      return profile;
    },
    sign_out: () => setSetup({ signedIn: false }),
    install_soloist: () => {
      let received = 0;
      const timer = setInterval(() => {
        received += 3_000_000;
        const done = received >= 24_000_000;
        if (done) clearInterval(timer);
        setSetup({
          soloist: done ? { state: "needsKey" } : { state: "installing", receivedBytes: received, totalBytes: 24_000_000 },
        });
      }, 200);
    },
    save_soloist_key: () => {
      setSetup({ soloist: { state: "needsPairing", deviceName: "Undertone" } });
      setTimeout(() => setSetup({ soloist: { state: "ready", deviceName: "Undertone" } }), 3000);
    },
    restart_soloist: () => {},
    get_profile: () => profile,
    get_home: () => ({
      recentTracks: range(8, track),
      topTracks: range(8, track, 20),
      topArtists: range(8, (i) => card("artist", i)),
    }),
    search: ({ query }) =>
      query.startsWith("zz")
        ? { tracks: [], albums: [], artists: [], playlists: [] }
        : {
            tracks: range(6, track, query.length),
            albums: range(8, (i) => card("album", i)),
            artists: range(5, (i) => card("artist", i)),
            playlists: range(4, (i) => card("playlist", i)),
          },
    get_playlists: ({ offset }) => page((i) => card("playlist", i), offset, 14),
    get_saved_tracks: ({ offset }) => page(row, offset, 640),
    get_saved_albums: ({ offset }) => page((i) => card("album", i), offset, 36, 24),
    get_followed_artists: () => range(8, (i) => card("artist", i)),
    get_album: ({ id }) => ({
      card: { ...card("album", Number(id.slice(1))), id },
      artists: track(Number(id.slice(1))).artists,
      releaseDate: "2025-03-14",
      tracks: page(track, 0, 11),
    }),
    get_album_tracks: ({ offset }) => page(track, offset, 11),
    get_artist: ({ id }) => ({
      card: { ...card("artist", Number(id.slice(1))), id },
      albums: page((i) => card("album", i), 0, 30, 12),
    }),
    get_artist_albums: ({ offset }) => page((i) => card("album", i), offset, 30, 12),
    get_playlist: ({ id }) => {
      const index = Number(id.slice(1));
      return {
        card: card("playlist", index),
        description: "Slow mornings, long drives and the walk home.",
        ownerName: index % 3 === 2 ? "Someone else" : "Demo Listener",
        editable: index % 3 !== 2,
        public: false,
        snapshotId: "s1",
        tracks: index === 2 ? null : page(playlistRow, 0, 320),
      };
    },
    get_playlist_tracks: ({ offset }) => page(playlistRow, offset, 320),
    check_saved: ({ uris }) => uris.map((uri) => uri.endsWith("1")),
    set_saved: () => {},
    create_playlist: () => card("playlist", 30),
    update_playlist: () => {},
    add_to_playlist: () => {},
    remove_from_playlist: () => {},
    move_playlist_track: () => {},
    get_player_state: () => player,
    get_queue: () => queue,
    play: ({ request }) => {
      const uri = request.type === "tracks" ? request.uris[request.startIndex] : request.offsetUri;
      setPlayer({ status: "playing", positionMs: 0, track: track(Number(uri?.split(":")[2].slice(1) ?? 0)) });
    },
    resume: () => setPlayer({ status: "playing", positionMs: position() }),
    pause: () => setPlayer({ status: "paused", positionMs: position() }),
    skip_next: () => setPlayer({ positionMs: 0, track: track(3) }),
    skip_previous: () => setPlayer({ positionMs: 0, track: track(0) }),
    seek: ({ positionMs }) => setPlayer({ positionMs }),
    set_volume: ({ volume }) => setPlayer({ volume, positionMs: position() }),
    set_shuffle: ({ enabled }) => setPlayer({ shuffle: enabled, positionMs: position() }),
    set_repeat: ({ mode }) => setPlayer({ repeat: mode, positionMs: position() }),
    add_to_queue: () => {},
    get_devices: () => [
      { id: "d1", name: "Undertone", kind: "Computer", active: true, restricted: false, isThisApp: true },
      { id: "d2", name: "Kitchen speaker", kind: "Speaker", active: false, restricted: false, isThisApp: false },
      { id: "d3", name: "Living room screen", kind: "TV", active: false, restricted: true, isThisApp: false },
    ],
    transfer_playback: () => {},
  };

  // Switches, as comma-separated command names: ?fail= rejects, ?limit= rate limits for 5s,
  // ?slow= delays by two seconds. window.mockSwitches changes them while running.
  const params = new URLSearchParams(location.search);
  const listed = (name: string) => new Set(params.get(name)?.split(",") ?? []);
  const switches = { fail: listed("fail"), limit: listed("limit"), slow: listed("slow") };
  const calls: [string, unknown][] = [];
  const limitedUntil = new Map<string, number>();
  const playTrack = (i: number) =>
    setPlayer({ status: "playing", positionMs: 0, track: track(i) });
  Object.assign(window, { mockSwitches: switches, mockCalls: calls, mockPlay: playTrack });

  mockIPC(
    async (command, args) => {
      if (command.startsWith("plugin:")) return;
      calls.push([command, args]);
      if (switches.slow.has(command)) await new Promise((done) => setTimeout(done, 2000));
      if (switches.limit.delete(command)) limitedUntil.set(command, Date.now() + 5000);
      const wait = (limitedUntil.get(command) ?? 0) - Date.now();
      if (wait > 0) {
        throw { kind: "rateLimited", message: "", retryAfterSecs: Math.ceil(wait / 1000) };
      }
      if (switches.fail.has(command)) {
        throw { kind: "network", message: `The mock refused ${command}.` };
      }
      const handler = handlers[command as keyof Commands] as (args: unknown) => unknown;
      return handler(args);
    },
    { shouldMockEvents: true },
  );
}
