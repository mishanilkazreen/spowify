import { ScrollPage } from "../components/Page";
import { PagedCards } from "../components/PagedCards";
import { Resource } from "../components/States";
import { useResource } from "../hooks/useResource";
import type { Card, Page } from "../lib/contract";
import { albumPages, fetchAlbums } from "../lib/pages";

export default function Albums() {
  const albums = useResource<Page<Card>>("albums", fetchAlbums);
  return (
    <ScrollPage memoryKey="albums">
      <h1>Albums</h1>
      <Resource {...albums}>
        {(page) => (
          <PagedCards
            cacheKey="albums"
            page={page}
            lens={albumPages}
            empty="No saved albums yet"
            loadingMore={albums.loadingMore}
            moreError={albums.moreError}
          />
        )}
      </Resource>
    </ScrollPage>
  );
}
