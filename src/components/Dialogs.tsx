import { useState, type FormEvent } from "react";
import { attempt } from "../lib/actions";
import { call } from "../lib/api";
import type { Card, Page } from "../lib/contract";
import { useResource } from "../hooks/useResource";
import { loadMore, mutate, release } from "../stores/cache";
import { closeDialog, openDialog, useOverlays } from "../stores/overlays";
import { openRoute, useTabs } from "../stores/tabs";
import { Dialog } from "./Dialog";
import { EndSentinel } from "./EndSentinel";
import { Empty, Resource } from "./States";
import { fetchPlaylists, playlistPages } from "../lib/pages";

function AddToPlaylist({ uris }: { uris: string[] }) {
  const playlists = useResource<Page<Card>>("playlists", fetchPlaylists);

  const add = async (card: Card) => {
    closeDialog();
    const ok = await attempt(
      call("add_to_playlist", { id: card.id, uris }),
      `Added to ${card.name}`,
    );
    if (ok) release(`playlist:${card.id}`);
  };

  return (
    <Dialog title="Add to playlist" onClose={closeDialog}>
      <button
        type="button"
        className="button"
        onClick={() => openDialog({ type: "playlistForm", uris })}
      >
        New playlist
      </button>
      <div className="dialog-list">
        <Resource {...playlists}>
          {(page) =>
            page.items.length === 0 ? (
              <Empty title="You have no playlists yet" />
            ) : (
              <>
                {page.items.map((card) => (
                  <button type="button" key={card.id} title={card.name} onClick={() => add(card)}>
                    {card.name}
                  </button>
                ))}
                {page.nextOffset != null && (
                  <EndSentinel
                    key={page.nextOffset}
                    onReach={() => loadMore("playlists", playlistPages)}
                  />
                )}
              </>
            )
          }
        </Resource>
      </div>
    </Dialog>
  );
}

interface FormProps {
  playlist?: Card;
  description?: string;
  // Tracks to add to a newly created playlist.
  uris?: string[];
}

function PlaylistForm({ playlist, description = "", uris }: FormProps) {
  const [name, setName] = useState(playlist?.name ?? "");
  const [about, setAbout] = useState(description);
  const [busy, setBusy] = useState(false);

  const save = async () => {
    const values = { name: name.trim(), description: about.trim() };
    if (playlist) {
      await call("update_playlist", { id: playlist.id, ...values });
      release(`playlist:${playlist.id}`);
      useTabs.getState().rename(`playlist:${playlist.id}`, values.name);
      mutate<Page<Card>>("playlists", (page) => ({
        ...page,
        items: page.items.map((card) =>
          card.id === playlist.id ? { ...card, name: values.name } : card,
        ),
      }));
    } else {
      const card = await call("create_playlist", values);
      if (uris) await call("add_to_playlist", { id: card.id, uris });
      release("playlists");
      openRoute({ kind: "playlist", id: card.id, title: card.name });
    }
  };

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    setBusy(true);
    if (await attempt(save(), playlist ? "Playlist updated" : "Playlist created")) closeDialog();
    else setBusy(false);
  };

  return (
    <Dialog title={playlist ? "Edit playlist" : "New playlist"} onClose={closeDialog}>
      <form onSubmit={submit}>
        <label>
          Name
          <input value={name} onChange={(e) => setName(e.target.value)} required maxLength={100} />
        </label>
        <label>
          Description
          <textarea value={about} onChange={(e) => setAbout(e.target.value)} maxLength={300} />
        </label>
        <button type="submit" className="button primary" disabled={busy || !name.trim()}>
          {playlist ? "Save changes" : "Create playlist"}
        </button>
      </form>
    </Dialog>
  );
}

export function Dialogs() {
  const dialog = useOverlays((s) => s.dialog);
  if (!dialog) return null;
  if (dialog.type === "addToPlaylist") return <AddToPlaylist uris={dialog.uris} />;
  return <PlaylistForm {...dialog} />;
}
