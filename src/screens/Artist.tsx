import { useCallback } from "react";
import { DetailHeader } from "../components/DetailHeader";
import { ScrollPage } from "../components/Page";
import { PagedCards } from "../components/PagedCards";
import { Resource } from "../components/States";
import { useResource } from "../hooks/useResource";
import { call } from "../lib/api";
import type { ArtistDetail, Card, Page } from "../lib/contract";
import type { PageLens } from "../stores/cache";

export default function Artist({ id }: { id: string }) {
  const key = `artist:${id}`;
  const fetcher = useCallback(() => call("get_artist", { id }), [id]);
  const artist = useResource<ArtistDetail>(key, fetcher);

  const lens: PageLens<ArtistDetail, Card> = {
    get: (detail: ArtistDetail) => detail.albums,
    set: (detail: ArtistDetail, albums: Page<Card>) => ({ ...detail, albums }),
    fetch: (offset: number) => call("get_artist_albums", { id, offset }),
  };

  return (
    <ScrollPage memoryKey={key}>
      <Resource {...artist}>
        {({ card, albums }) => (
          <>
            <DetailHeader card={card} saveLabel={["Follow", "Following"]}>
              <p className="meta">{card.subtitle}</p>
            </DetailHeader>
            <section>
              <h2>Albums</h2>
              <PagedCards
                cacheKey={key}
                page={albums}
                lens={lens}
                empty="No albums to show"
                loadingMore={artist.loadingMore}
                moreError={artist.moreError}
              />
            </section>
          </>
        )}
      </Resource>
    </ScrollPage>
  );
}
