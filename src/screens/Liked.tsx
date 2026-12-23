import { Empty, Resource } from "../components/States";
import { TrackTable } from "../components/TrackTable";
import { useResource } from "../hooks/useResource";
import type { Page, TrackRow } from "../lib/contract";
import { fetchLiked, likedPages } from "../lib/pages";
import { loadMore } from "../stores/cache";

export default function Liked() {
  const liked = useResource<Page<TrackRow>>("liked", fetchLiked);
  return (
    <div className="page column">
      <h1>Liked tracks</h1>
      <Resource {...liked}>
        {(page) =>
          page.items.length === 0 ? (
            <Empty title="No liked tracks yet">
              <p>Save a track from its menu and it lands here.</p>
            </Empty>
          ) : (
            <TrackTable
              label="Liked tracks"
              tracks={page.items}
              source={{ type: "tracks" }}
              columns={{ added: true }}
              moreError={liked.moreError}
              virtual={{
                memoryKey: "liked",
                total: page.total,
                more: page.nextOffset != null,
                onEnd: () => loadMore("liked", likedPages),
              }}
            />
          )
        }
      </Resource>
    </div>
  );
}
