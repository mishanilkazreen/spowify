import { useCallback } from "react";
import { DetailHeader } from "../components/DetailHeader";
import { Icon } from "../components/icons";
import { Empty, Resource } from "../components/States";
import { TrackTable, type Editing } from "../components/TrackTable";
import { useResource } from "../hooks/useResource";
import { attempt } from "../lib/actions";
import { call } from "../lib/api";
import type { PlaylistDetail, TrackRow } from "../lib/contract";
import { load, loadMore, mutate } from "../stores/cache";
import { openDialog } from "../stores/overlays";

export default function Playlist({ id }: { id: string }) {
  const key = `playlist:${id}`;
  const fetcher = useCallback(() => call("get_playlist", { id }), [id]);
  const playlist = useResource<PlaylistDetail>(key, fetcher);

  const more = () =>
    loadMore(key, {
      get: (detail: PlaylistDetail) => detail.tracks,
      set: (detail, tracks) => ({ ...detail, tracks }),
      fetch: (offset) => call("get_playlist_tracks", { id, offset }),
    });

  const edit = (change: (items: TrackRow[]) => TrackRow[]) =>
    mutate<PlaylistDetail>(key, (detail) =>
      detail.tracks
        ? { ...detail, tracks: { ...detail.tracks, items: change(detail.tracks.items) } }
        : detail,
    );

  const editing: Editing = {
    move: async (from, insertBefore) => {
      edit((items) => {
        const next = [...items];
        const [moved] = next.splice(from, 1);
        next.splice(insertBefore > from ? insertBefore - 1 : insertBefore, 0, moved);
        return next;
      });
      const ok = await attempt(call("move_playlist_track", { id, from, insertBefore }));
      if (!ok) load(key, fetcher);
    },
    remove: async (uri) => {
      await attempt(call("remove_from_playlist", { id, uris: [uri] }), "Removed from playlist");
      load(key, fetcher);
    },
  };

  return (
    <div className="page column">
      <Resource {...playlist}>
        {({ card, description, ownerName, editable, public: isPublic, tracks }) => (
          <>
            <DetailHeader
              card={card}
              saveLabel={["Save playlist", "Saved"]}
              actions={
                editable && (
                  <button
                    type="button"
                    className="button"
                    onClick={() =>
                      openDialog({ type: "playlistForm", playlist: card, description })
                    }
                  >
                    <Icon name="edit" /> Edit details
                  </button>
                )
              }
            >
              {description && (
                <p className="description truncate" title={description}>
                  {description}
                </p>
              )}
              <p className="meta">
                <span>By {ownerName}</span>
                <span>{isPublic ? "Public" : "Private"}</span>
                {tracks && <span>{tracks.total} tracks</span>}
              </p>
            </DetailHeader>
            {!tracks ? (
              <Empty title="Spotify doesn't share this playlist's tracks">
                <p>You can still play it here, or open it in Spotify to see the list.</p>
              </Empty>
            ) : tracks.items.length === 0 ? (
              <Empty title="This playlist is empty">
                {editable && <p>Add tracks from the menu on any track.</p>}
              </Empty>
            ) : (
              <TrackTable
                label={card.name}
                tracks={tracks.items}
                source={{ type: "context", uri: card.uri }}
                columns={{ added: true }}
                editing={editable ? editing : undefined}
                moreError={playlist.moreError}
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
