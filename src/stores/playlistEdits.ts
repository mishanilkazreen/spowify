import { attempt } from "../lib/actions";
import { call } from "../lib/api";
import type { Page, PlaylistDetail, TrackRow } from "../lib/contract";
import { generation, mutate, peek } from "./cache";

interface Chain {
  tail: Promise<void>;
  // Bumped on failure, which cancels the edits that were built on the failed one.
  epoch: number;
}

const chains = new Map<string, Chain>();

export function editsSettled(key: string): Promise<void> {
  return chains.get(key)?.tail ?? Promise.resolve();
}

function setTracks(key: string, tracks: Page<TrackRow>) {
  mutate<PlaylistDetail>(key, (detail) => ({ ...detail, tracks }));
}

// Shows the edit at once and sends it after the ones already waiting.
function edit(key: string, next: Page<TrackRow>, send: () => Promise<unknown>, done?: string) {
  const previous = peek<PlaylistDetail>(key)!.data!.tracks!;
  const loaded = generation(key);
  const chain = chains.get(key) ?? { tail: Promise.resolve(), epoch: 0 };
  const { epoch } = chain;
  chains.set(key, chain);
  setTracks(key, next);

  chain.tail = chain.tail.then(async () => {
    if (chain.epoch !== epoch || (await attempt(send(), done))) return;
    chain.epoch += 1;
    if (generation(key) === loaded) setTracks(key, previous);
  });
}

export function moveTrack(id: string, from: number, insertBefore: number) {
  const key = `playlist:${id}`;
  const tracks = peek<PlaylistDetail>(key)?.data?.tracks;
  const moved = tracks?.items[from];
  if (!tracks || !moved) return;

  const source = moved.position;
  const before =
    tracks.items[insertBefore]?.position ?? tracks.items[tracks.items.length - 1].position + 1;
  const landing = before > source ? before - 1 : before;
  const renumber = (position: number) => {
    if (position === source) return landing;
    const closed = position > source ? position - 1 : position;
    return closed >= landing ? closed + 1 : closed;
  };
  const items = tracks.items
    .map((row) => ({ ...row, position: renumber(row.position) }))
    .sort((a, b) => a.position - b.position);

  edit(key, { ...tracks, items }, () =>
    call("move_playlist_track", { id, from: source, insertBefore: before }),
  );
}

/** Spotify removes every copy of the track. */
export function removeTrack(id: string, uri: string) {
  const key = `playlist:${id}`;
  const tracks = peek<PlaylistDetail>(key)?.data?.tracks;
  if (!tracks) return;

  const removed = tracks.items.filter((row) => row.uri === uri).map((row) => row.position);
  const earlier = (position: number) => removed.filter((other) => other < position).length;
  const items = tracks.items
    .filter((row) => row.uri !== uri)
    .map((row) => ({ ...row, position: row.position - earlier(row.position) }));
  const nextOffset =
    tracks.nextOffset === null ? null : tracks.nextOffset - earlier(tracks.nextOffset);

  edit(
    key,
    { items, total: tracks.total - removed.length, nextOffset },
    () => call("remove_from_playlist", { id, uris: [uri] }),
    removed.length > 1 ? `Removed ${removed.length} copies from the playlist` : "Removed from playlist",
  );
}
