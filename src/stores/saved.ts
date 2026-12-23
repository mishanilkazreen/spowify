import { create } from "zustand";
import { attempt } from "../lib/actions";
import { call } from "../lib/api";
import { release } from "./cache";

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
    ([value]) => remember(uri, value),
    () => {},
  );
}

export async function toggleSaved(uri: string) {
  const next = !useSaved.getState().saved[uri];
  remember(uri, next);
  const ok = await attempt(
    call("set_saved", { uris: [uri], saved: next }),
    next ? "Saved to your library" : "Removed from your library",
  );
  if (ok) release(lists[uri.split(":")[1]]);
  else remember(uri, !next);
}
