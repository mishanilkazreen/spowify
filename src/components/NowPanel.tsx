import { useCallback, useEffect } from "react";
import { useResource } from "../hooks/useResource";
import { play } from "../lib/actions";
import { call } from "../lib/api";
import type { AlbumDetail, Track } from "../lib/contract";
import { openInSpotify } from "../lib/format";
import { openRoute } from "../stores/tabs";
import { usePlayer } from "../stores/player";
import { checkSaved, toggleSaved, useSaved } from "../stores/saved";
import { useUi } from "../stores/ui";
import { Cover } from "./Cover";
import { Icon } from "./icons";
import { IconButton } from "./IconButton";
import { Empty, Resource } from "./States";
import { Explicit } from "./TrackRowView";

const NEXT_UP = 2;
const FROM_ALBUM = 6;

function names(track: Track): string {
  return track.artists.map((artist) => artist.name).join(", ");
}

function TrackSummary({ track }: { track: Track }) {
  return (
    <>
      <Cover url={track.imageUrl} />
      <span className="names">
        <span className="name truncate" title={track.name}>
          {track.name}
        </span>
        <span className="sub">
          {track.explicit && <Explicit />}
          <span className="truncate">{names(track)}</span>
        </span>
      </span>
    </>
  );
}

// Cached by album, so a reply for a track that has moved on can't show here.
function MoreFromAlbum({ id, current }: { id: string; current: string }) {
  const fetcher = useCallback(() => call("get_album", { id }), [id]);
  const album = useResource<AlbumDetail>(`album:${id}`, fetcher);

  return (
    <section aria-label="More from this album">
      <h3>More from this album</h3>
      <Resource {...album}>
        {({ card, tracks }) => {
          // The tracks after this one, wrapping round to the start of the album.
          const at = tracks.items.findIndex((track) => track.uri === current);
          const others = [...tracks.items.slice(at + 1), ...tracks.items.slice(0, at + 1)]
            .filter((track) => track.uri !== current)
            .slice(0, FROM_ALBUM);
          if (others.length === 0) return <p className="muted">This is the only track.</p>;
          return (
            <ul>
              {others.map((track) => (
                <li key={track.uri}>
                  <button
                    type="button"
                    className="queue-button"
                    disabled={!track.playable}
                    onClick={() =>
                      play({ type: "context", uri: card.uri, offsetUri: track.uri })
                    }
                  >
                    <TrackSummary track={track} />
                  </button>
                </li>
              ))}
            </ul>
          );
        }}
      </Resource>
    </section>
  );
}

function NextUp() {
  const upcoming = usePlayer((s) => s.queue?.upcoming);
  if (!upcoming?.length) return null;
  return (
    <section aria-label="Next up">
      <h3>Next up</h3>
      <ul>
        {upcoming.slice(0, NEXT_UP).map(({ track }, index) => (
          <li key={`${index}:${track.uri}`} className="queue-button">
            <TrackSummary track={track} />
          </li>
        ))}
      </ul>
      <button
        type="button"
        className="link muted"
        onClick={() => useUi.getState().showPanel("queue")}
      >
        Open queue
      </button>
    </section>
  );
}

export function NowPanel() {
  const track = usePlayer((s) => s.player?.track);
  const saved = useSaved((s) => (track ? s.saved[track.uri] : false));
  // False while the panel slides away, so nothing new is fetched then.
  const open = useUi((s) => s.panel === "now");

  useEffect(() => {
    if (track) checkSaved(track.uri);
  }, [track]);

  if (!track) {
    return (
      <Empty title="Nothing playing">
        <p>Pick a track and its details show here.</p>
      </Empty>
    );
  }
  const { album, id } = track;

  return (
    <div className="now-panel">
      <Cover url={track.imageUrl} size="panel" />
      <div className="now-title">
        <div>
          <h2 title={track.name}>{track.name}</h2>
          <p className="meta">
            {track.explicit && <Explicit />}
            {track.artists.map((artist) => (
              <button
                type="button"
                key={artist.uri ?? artist.name}
                className="link"
                disabled={!artist.id}
                onClick={() =>
                  artist.id && openRoute({ kind: "artist", id: artist.id, title: artist.name })
                }
              >
                {artist.name}
              </button>
            ))}
          </p>
        </div>
        <IconButton
          icon="saved"
          label={saved ? "Remove from library" : "Save to library"}
          aria-pressed={saved === true}
          onClick={() => toggleSaved(track.uri)}
        />
      </div>
      {album?.id && (
        <button
          type="button"
          className="link muted truncate"
          title={album.name}
          onClick={() => openRoute({ kind: "album", id: album.id!, title: album.name })}
        >
          {album.name}
        </button>
      )}
      {id && (
        <button type="button" className="button" onClick={() => openInSpotify("track", id)}>
          <Icon name="external" /> Open in Spotify
        </button>
      )}
      <NextUp />
      {open && album?.id && <MoreFromAlbum id={album.id} current={track.uri} />}
    </div>
  );
}
