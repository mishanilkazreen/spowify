import { useCallback, useEffect, useEffectEvent } from "react";
import { load, peek, useCache, type Entry } from "../stores/cache";

export function useResource<T>(key: string, fetcher: () => Promise<T>, maxAgeMs?: number) {
  const entry = useCache((s) => s.entries[key]) as Entry<T> | undefined;
  const missing = entry === undefined;
  const fetchMissing = useEffectEvent(() => {
    // Another component may have asked for this key in the same commit.
    if (!peek(key)) load(key, fetcher);
  });

  useEffect(() => {
    if (missing) fetchMissing();
  }, [key, missing]);

  const refreshStale = useEffectEvent(() => {
    const at = entry?.fetchedAt;
    if (maxAgeMs && at && Date.now() - at > maxAgeMs) load(key, fetcher);
  });
  useEffect(() => refreshStale(), [key]);

  const reload = useCallback(() => load(key, fetcher), [key, fetcher]);
  return { ...entry, reload };
}
