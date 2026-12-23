import type { AppError } from "../lib/contract";
import { errorText } from "../lib/errors";
import { EndSentinel } from "./EndSentinel";
import { Loading } from "./States";

interface Props {
  nextOffset: number | null;
  loading?: boolean;
  error?: AppError;
  onMore: () => void;
}

/** The end of a paged list: fetches the next page, or offers a retry if that failed. */
export function PagingTail({ nextOffset, loading, error, onMore }: Props) {
  if (error) {
    return (
      <p className="more-error" role="alert">
        {errorText(error)}{" "}
        <button type="button" className="link" onClick={onMore}>
          Try again
        </button>
      </p>
    );
  }
  if (loading) return <Loading rows={2} />;
  if (nextOffset == null) return null;
  return <EndSentinel key={nextOffset} onReach={onMore} />;
}
