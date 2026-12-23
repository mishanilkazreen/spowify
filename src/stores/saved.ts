import { create } from "zustand";
import { attempt } from "../lib/actions";
import { call } from "../lib/api";
import type { Card, Page } from "../lib/contract";
import { mutate, release } from "./cache";

export const useSaved = create<{ saved: Record<string, boolean> }>()(() => ({ saved: {} }));

// The library list each kind of saved item appears in.
const lists: Record<string, string> = {
  track: "liked",
  album: "albums",
  artist: "artists",
  playlist: "playlists",
};

function remember(uri: string, value: boolean) {
  useSaved.setState(({ saved }) => ({ saved: { ...saved, [uri]: value } }));
}

export function checkSaved(uri: string) {
  if (uri in useSaved.getState().saved) return;
  call("check_saved", { uris: [uri] }).then(
    ([value]) => {
      // A toggle made while this was in flight is newer.
      if (!(uri in useSaved.getState().saved)) remember(uri, value);
    },
    () => {},
  );
}

// Takes an item out of a loaded list while keeping the pages already fetched.
function dropFromList(list: string, uri: string) {
  if (list === "artists") {
    mutate<Card[]>(list, (cards) => cards.filter((card) => card.uri !== uri));
    return;
  }
  mutate<Page<{ uri: string }>>(list, (page) => {
    const items = page.items.filter((item) => item.uri !== uri);
    const removed = page.items.length - items.length;
    // Later items move up in Spotify's list, so the next page starts earlier.
    const nextOffset = page.nextOffset === null ? null : page.nextOffset - removed;
    return { items, total: page.total - removed, nextOffset };
  });
}

export async function toggleSaved(uri: string) {
  const next = !useSaved.getState().saved[uri];
  remember(uri, next);
  const ok = await attempt(
    call("set_saved", { uris: [uri], saved: next }),
    next ? "Saved to your library" : "Removed from your library",
  );
  if (!ok) return remember(uri, !next);
  const list = lists[uri.split(":")[1]];
  if (next) release(list);
  else dropFromList(list, uri);
}
