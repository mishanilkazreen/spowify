import { Icon } from "../components/icons";
import { ScrollPage } from "../components/Page";
import { PagedCards } from "../components/PagedCards";
import { Resource } from "../components/States";
import { useResource } from "../hooks/useResource";
import type { Card, Page } from "../lib/contract";
import { fetchPlaylists, playlistPages } from "../lib/pages";
import { openDialog } from "../stores/overlays";

export default function Playlists() {
  const playlists = useResource<Page<Card>>("playlists", fetchPlaylists);
  return (
    <ScrollPage memoryKey="playlists">
      <header className="page-head">
        <h1>Playlists</h1>
        <button type="button" className="button" onClick={() => openDialog({ type: "playlistForm" })}>
          <Icon name="plus" /> New playlist
        </button>
      </header>
      <Resource {...playlists}>
        {(page) => (
          <PagedCards
            cacheKey="playlists"
            page={page}
            lens={playlistPages}
            empty="No playlists yet"
            loadingMore={playlists.loadingMore}
            moreError={playlists.moreError}
          />
        )}
      </Resource>
    </ScrollPage>
  );
}
