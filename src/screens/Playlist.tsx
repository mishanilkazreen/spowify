import { useCallback } from "react";
import { DetailHeader } from "../components/DetailHeader";
import { Icon } from "../components/icons";
import { Empty, Resource } from "../components/States";
import { TrackTable, type Editing } from "../components/TrackTable";
import { useResource } from "../hooks/useResource";
import { call } from "../lib/api";
import type { PlaylistDetail } from "../lib/contract";
import { loadMore } from "../stores/cache";
import { openDialog } from "../stores/overlays";
import { editsSettled, moveTrack, removeTrack } from "../stores/playlistEdits";

export default function Playlist({ id }: { id: string }) {
  const key = `playlist:${id}`;
  const fetcher = useCallback(() => call("get_playlist", { id }), [id]);
  const playlist = useResource<PlaylistDetail>(key, fetcher);

  const more = async () => {
    // Offsets are only right once Spotify has caught up with the edits.
    await editsSettled(key);
    await loadMore(key, {
      get: (detail: PlaylistDetail) => detail.tracks,
      set: (detail, tracks) => ({ ...detail, tracks }),
      fetch: (offset) => call("get_playlist_tracks", { id, offset }),
    });
  };

  const editing: Editing = {
    move: (from, insertBefore) => moveTrack(id, from, insertBefore),
    remove: (uri) => removeTrack(id, uri),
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
