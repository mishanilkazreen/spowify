import type { AppError, Card, Page } from "../lib/contract";
import { loadMore, type PageLens } from "../stores/cache";
import { CardGrid } from "./Cards";
import { PagingTail } from "./PagingTail";
import { Empty } from "./States";

interface Props<D> {
  cacheKey: string;
  page: Page<Card>;
  lens: PageLens<D, Card>;
  empty: string;
  loadingMore?: boolean;
  moreError?: AppError;
}

export function PagedCards<D>(props: Props<D>) {
  const { cacheKey, page, lens, empty, loadingMore, moreError } = props;
  const more = () => loadMore(cacheKey, lens);
  if (page.items.length === 0 && page.nextOffset == null) return <Empty title={empty} />;
  return (
    <>
      <CardGrid cards={page.items} />
      <PagingTail
        nextOffset={page.nextOffset}
        loading={loadingMore}
        error={moreError}
        onMore={more}
      />
    </>
  );
}
