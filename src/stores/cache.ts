import { create } from "zustand";
import type { AppError, Page } from "../lib/contract";
import { toAppError } from "../lib/errors";

export interface Entry<T = unknown> {
  data?: T;
  fetchedAt?: number;
  error?: AppError;
  moreError?: AppError;
  loadingMore?: boolean;
}

interface CacheState {
  entries: Record<string, Entry>;
}

const LIMIT = 24;

export const useCache = create<CacheState>()(() => ({ entries: {} }));

// A reply is only kept if its ticket is still the key's latest.
const tickets = new Map<string, symbol>();

function patch(key: string, entry: Entry) {
  useCache.setState(({ entries }) => ({ entries: { ...entries, [key]: entry } }));
}

function trim() {
  const keys = Object.keys(useCache.getState().entries);
  keys.slice(0, Math.max(0, keys.length - LIMIT)).forEach(evict);
}

export function evict(key: string) {
  tickets.delete(key);
  useCache.setState(({ entries }) => {
    const rest = { ...entries };
    delete rest[key];
    return { entries: rest };
  });
}

/** Drops a tab's data, including keys nested under it such as `search:<query>`. */
export function release(prefix: string) {
  Object.keys(useCache.getState().entries)
    .filter((key) => key === prefix || key.startsWith(`${prefix}:`))
    .forEach(evict);
}

export function clearCache() {
  tickets.clear();
  useCache.setState({ entries: {} });
}

export async function load<T>(key: string, fetcher: () => Promise<T>) {
  const ticket = Symbol();
  const previous = useCache.getState().entries[key];
  // Re-adding the key puts it last in line for trimming.
  evict(key);
  tickets.set(key, ticket);
  patch(key, { data: previous?.data });
  trim();
  try {
    const data = await fetcher();
    if (tickets.get(key) === ticket) patch(key, { data, fetchedAt: Date.now() });
  } catch (error) {
    if (tickets.get(key) === ticket) patch(key, { error: toAppError(error) });
  }
}

export function mutate<T>(key: string, change: (data: T) => T) {
  const entry = useCache.getState().entries[key] as Entry<T> | undefined;
  if (entry?.data !== undefined) patch(key, { ...entry, data: change(entry.data) });
}

export interface PageLens<D, T> {
  get: (data: D) => Page<T> | null;
  set: (data: D, page: Page<T>) => D;
  fetch: (offset: number) => Promise<Page<T>>;
}

export async function loadMore<D, T>(key: string, lens: PageLens<D, T>) {
  const entry = useCache.getState().entries[key] as Entry<D> | undefined;
  if (!entry?.data || entry.loadingMore) return;
  const offset = lens.get(entry.data)?.nextOffset;
  if (offset == null) return;

  const ticket = tickets.get(key);
  patch(key, { data: entry.data, loadingMore: true });
  try {
    const next = await lens.fetch(offset);
    if (tickets.get(key) !== ticket) return;
    mutate<D>(key, (data) => {
      const items = [...(lens.get(data)?.items ?? []), ...next.items];
      return lens.set(data, { ...next, items });
    });
    patch(key, { data: useCache.getState().entries[key].data });
  } catch (error) {
    if (tickets.get(key) === ticket) patch(key, { data: entry.data, moreError: toAppError(error) });
  }
}
