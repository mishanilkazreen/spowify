import { useCallback } from "react";
import { DetailHeader } from "../components/DetailHeader";
import { Empty, Resource } from "../components/States";
import { TrackTable } from "../components/TrackTable";
import { useResource } from "../hooks/useResource";
import { call } from "../lib/api";
import type { AlbumDetail } from "../lib/contract";
import { loadMore } from "../stores/cache";
import { openRoute } from "../stores/tabs";

export default function Album({ id }: { id: string }) {
  const key = `album:${id}`;
  const fetcher = useCallback(() => call("get_album", { id }), [id]);
  const album = useResource<AlbumDetail>(key, fetcher);
  const more = () =>
    loadMore(key, {
      get: (detail: AlbumDetail) => detail.tracks,
      set: (detail, tracks) => ({ ...detail, tracks }),
      fetch: (offset) => call("get_album_tracks", { id, offset }),
    });

  return (
    <div className="page column">
      <Resource {...album}>
        {({ card, artists, releaseDate, tracks }) => (
          <>
            <DetailHeader card={card} saveLabel={["Save album", "Saved"]}>
              <p className="meta">
                {artists.map((artist) => (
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
                {releaseDate && <span>{releaseDate.slice(0, 4)}</span>}
                <span>{tracks.total} tracks</span>
              </p>
            </DetailHeader>
            {tracks.items.length === 0 ? (
              <Empty title="This album has no tracks" />
            ) : (
              <TrackTable
                label={card.name}
                tracks={tracks.items}
                source={{ type: "context", uri: card.uri }}
                columns={{ album: false }}
                moreError={album.moreError}
                virtual={{
                  memoryKey: key,
                  total: tracks.total,
                  more: tracks.nextOffset != null,
                  onEnd: more,
                }}
              />
            )}
          </>
        )}
      </Resource>
    </div>
  );
}
