import type { Card, Page } from "../lib/contract";
import { loadMore, type PageLens } from "../stores/cache";
import { CardGrid } from "./Cards";
import { EndSentinel } from "./EndSentinel";
import { Empty, ErrorState, Loading } from "./States";

interface Props<D> {
  cacheKey: string;
  page: Page<Card>;
  lens: PageLens<D, Card>;
  empty: string;
  loadingMore?: boolean;
  moreError?: Parameters<typeof ErrorState>[0]["error"];
}

export function PagedCards<D>(props: Props<D>) {
  const { cacheKey, page, lens, empty, loadingMore, moreError } = props;
  const more = () => loadMore(cacheKey, lens);
  if (page.items.length === 0) return <Empty title={empty} />;
  return (
    <>
      <CardGrid cards={page.items} />
      {moreError && <ErrorState error={moreError} retry={more} />}
      {loadingMore && <Loading rows={2} />}
      {page.nextOffset != null && !moreError && (
        <EndSentinel key={page.nextOffset} onReach={more} />
      )}
    </>
  );
}
