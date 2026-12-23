import type { PlayRequest, Track } from "./contract";

export type PlaySource = { type: "context"; uri: string } | { type: "tracks" };

const URI_LIMIT = 100;

export function playRequest(source: PlaySource, tracks: Track[], index: number): PlayRequest {
  const chosen = tracks[index];
  if (source.type === "context") {
    return { type: "context", uri: source.uri, offsetUri: chosen.uri };
  }
  const uris = tracks
    .slice(index)
    .filter((track) => track.playable)
    .slice(0, URI_LIMIT)
    .map((track) => track.uri);
  return { type: "tracks", uris, startIndex: 0 };
}
