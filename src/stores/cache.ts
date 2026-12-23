import { create } from "zustand";
import type { AppError, Page } from "../lib/contract";
import { errorText, toAppError } from "../lib/errors";
import { useToasts } from "./toasts";

export interface Entry<T = unknown> {
  data?: T;
  fetchedAt?: number;
  error?: AppError;
  loading?: boolean;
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

// Changes whenever the key is reloaded or dropped.
export function generation(key: string): symbol | undefined {
  return tickets.get(key);
}

export function peek<T>(key: string): Entry<T> | undefined {
  return useCache.getState().entries[key] as Entry<T> | undefined;
}

export async function load<T>(key: string, fetcher: () => Promise<T>) {
  const ticket = Symbol();
  const previous = peek<T>(key);
  tickets.set(key, ticket);
  // Re-adding the key puts it last in line for trimming.
  useCache.setState(({ entries }) => {
    const next = { ...entries };
    delete next[key];
    next[key] = { data: previous?.data, fetchedAt: previous?.fetchedAt, loading: true };
    return { entries: next };
  });
  trim();
  try {
    const data = await fetcher();
    if (tickets.get(key) === ticket) patch(key, { data, fetchedAt: Date.now() });
  } catch (error) {
    if (tickets.get(key) !== ticket) return;
    if (previous?.data === undefined) return patch(key, { error: toAppError(error) });
    patch(key, { data: peek(key)?.data, fetchedAt: previous.fetchedAt });
    useToasts.getState().push(errorText(error), "error");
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
  const entry = peek<D>(key);
  if (!entry?.data || entry.loading || entry.loadingMore) return;
  const offset = lens.get(entry.data)?.nextOffset;
  if (offset == null) return;

  const ticket = tickets.get(key);
  patch(key, { ...entry, loadingMore: true, moreError: undefined });
  try {
    const next = await lens.fetch(offset);
    const current = peek<D>(key);
    if (tickets.get(key) !== ticket || !current?.data) return;
    const page = lens.get(current.data);
    // A removal while fetching shifts the offsets, which makes this page wrong.
    const data =
      page?.nextOffset === offset
        ? lens.set(current.data, { ...next, items: [...page.items, ...next.items] })
        : current.data;
    patch(key, { ...current, data, loadingMore: false });
  } catch (error) {
    if (tickets.get(key) !== ticket) return;
    patch(key, { ...peek(key), loadingMore: false, moreError: toAppError(error) });
  }
}
