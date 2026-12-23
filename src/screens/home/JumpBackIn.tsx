import { Cover } from "../../components/Cover";
import { Icon } from "../../components/icons";
import { IconButton } from "../../components/IconButton";
import { play } from "../../lib/actions";
import type { Card, Page, Track, TrackRow } from "../../lib/contract";
import { playRequest } from "../../lib/play";
import type { Route } from "../../lib/routes";
import { openRoute } from "../../stores/tabs";

const ALBUMS = 4;
const PLAYLISTS = 3;

interface Tile {
  route: Route;
  name: string;
  detail: string;
  imageUrl: string | null;
  play: () => void;
}

function likedTile(liked: Page<TrackRow>): Tile[] {
  const first = liked.items.findIndex((track) => track.playable);
  if (first === -1) return [];
  return [
    {
      route: { kind: "liked" },
      name: "Liked tracks",
      detail: `${liked.total} tracks`,
      imageUrl: null,
      play: () => play(playRequest({ type: "tracks" }, liked.items, first)),
    },
  ];
}

function albumTiles(recent: Track[]): Tile[] {
  const tiles = new Map<string, Tile>();
  for (const track of recent) {
    const { id, uri, name } = track.album ?? {};
    if (!id || !uri || tiles.has(id)) continue;
    tiles.set(id, {
      route: { kind: "album", id, title: name! },
      name: name!,
      detail: track.artists.map((artist) => artist.name).join(", "),
      imageUrl: track.imageUrl,
      play: () => play({ type: "context", uri }),
    });
  }
  return [...tiles.values()].slice(0, ALBUMS);
}

function playlistTiles(playlists: Card[]): Tile[] {
  return playlists.slice(0, PLAYLISTS).map((card) => ({
    route: { kind: "playlist", id: card.id, title: card.name },
    name: card.name,
    detail: card.subtitle,
    imageUrl: card.imageUrl,
    play: () => play({ type: "context", uri: card.uri }),
  }));
}

interface Props {
  liked?: Page<TrackRow>;
  recent?: Track[];
  playlists?: Page<Card>;
}

/** Built from whichever sources have arrived. Each source reports its own errors elsewhere. */
export function JumpBackIn({ liked, recent, playlists }: Props) {
  const tiles = [
    ...(liked ? likedTile(liked) : []),
    ...albumTiles(recent ?? []),
    ...playlistTiles(playlists?.items ?? []),
  ];
  if (tiles.length === 0) return null;

  return (
    <section aria-label="Jump back in">
      <h2>Jump back in</h2>
      <ul className="tiles">
        {tiles.map((tile) => (
          <li key={"id" in tile.route ? tile.route.id : tile.route.kind} className="tile">
            <button type="button" className="tile-open" onClick={() => openRoute(tile.route)}>
              {tile.route.kind === "liked" ? (
                <span className="cover cover-list">
                  <Icon name="saved" />
                </span>
              ) : (
                <Cover url={tile.imageUrl} size="list" />
              )}
              <span className="names">
                <span className="name truncate" title={tile.name}>
                  {tile.name}
                </span>
                <span className="sub truncate">{tile.detail}</span>
              </span>
            </button>
            <IconButton
              icon="play"
              label={`Play ${tile.name}`}
              className="card-play"
              onClick={tile.play}
            />
          </li>
        ))}
      </ul>
    </section>
  );
}
