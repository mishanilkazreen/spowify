import { attempt, play } from "../lib/actions";
import { call } from "../lib/api";
import type { Track } from "../lib/contract";
import { openInSpotify } from "../lib/format";
import { playRequest, type PlaySource } from "../lib/play";
import { openDialog, openMenu, type MenuItem } from "../stores/overlays";
import { checkSaved, toggleSaved } from "../stores/saved";
import { openRoute } from "../stores/tabs";

interface Options {
  track: Track;
  tracks: Track[];
  index: number;
  source: PlaySource;
  x: number;
  y: number;
  extra?: MenuItem[];
}

export function openTrackMenu({ track, tracks, index, source, x, y, extra = [] }: Options) {
  const { album, id, playable, uri } = track;
  checkSaved(uri);

  const items: MenuItem[] = [
    { label: "Play", disabled: !playable, onSelect: () => play(playRequest(source, tracks, index)) },
    {
      label: "Add to queue",
      disabled: !playable,
      onSelect: () => attempt(call("add_to_queue", { uri }), "Added to queue"),
    },
    {
      label: "Add to playlist",
      onSelect: () => openDialog({ type: "addToPlaylist", uris: [uri] }),
    },
    { label: "Save to library", savedUri: uri, onSelect: () => toggleSaved(uri) },
  ];

  if (album?.id) {
    const albumId = album.id;
    items.push({
      label: "Go to album",
      onSelect: () => openRoute({ kind: "album", id: albumId, title: album.name }),
    });
  }
  for (const artist of track.artists.slice(0, 3)) {
    const artistId = artist.id;
    if (!artistId) continue;
    items.push({
      label: `Go to ${artist.name}`,
      onSelect: () => openRoute({ kind: "artist", id: artistId, title: artist.name }),
    });
  }
  if (id) items.push({ label: "Open in Spotify", onSelect: () => openInSpotify("track", id) });

  openMenu({ x, y, label: `Actions for ${track.name}`, items: [...items, ...extra] });
}
