import type { PlayRequest, Track } from "./contract";

export type PlaySource = { type: "context"; uri: string } | { type: "tracks" };

const URI_LIMIT = 100;

export function playRequest(source: PlaySource, tracks: Track[], index: number): PlayRequest {
  const chosen = tracks[index];
  if (source.type === "context") {
    return { type: "context", uri: source.uri, offsetUri: chosen.uri };
  }
  const playable = tracks.filter((track) => track.playable);
  const position = Math.max(0, playable.indexOf(chosen));
  const start = Math.max(0, Math.min(position - URI_LIMIT / 2, playable.length - URI_LIMIT));
  return {
    type: "tracks",
    uris: playable.slice(start, start + URI_LIMIT).map((track) => track.uri),
    startIndex: position - start,
  };
}
