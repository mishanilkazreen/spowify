import { useEffect } from "react";
import { usePresence } from "../hooks/usePresence";
import { useResource } from "../hooks/useResource";
import type { Card, Page } from "../lib/contract";
import { fetchPlaylists, playlistPages } from "../lib/pages";
import type { Route } from "../lib/routes";
import { loadMore } from "../stores/cache";
import { openDialog } from "../stores/overlays";
import { openRoute } from "../stores/tabs";
import { useUi } from "../stores/ui";
import { Icon, type IconName } from "./icons";
import { IconButton } from "./IconButton";
import { PagingTail } from "./PagingTail";
import { Resource } from "./States";

const sections: [IconName, string, Route["kind"] & ("liked" | "albums" | "artists" | "playlists")][] =
  [
    ["saved", "Liked tracks", "liked"],
    ["album", "Albums", "albums"],
    ["artist", "Artists", "artists"],
    ["playlist", "Playlists", "playlists"],
  ];

function go(route: Route) {
  openRoute(route);
  useUi.getState().toggleDrawer(false);
}

function DrawerBody() {
  const playlists = useResource<Page<Card>>("playlists", fetchPlaylists);
  return (
    <>
      <ul className="drawer-sections">
        {sections.map(([icon, label, kind]) => (
          <li key={kind}>
            <button type="button" onClick={() => go({ kind })}>
              <Icon name={icon} /> {label}
            </button>
          </li>
        ))}
      </ul>
      <header>
        <h2>Your playlists</h2>
        <IconButton
          icon="plus"
          label="New playlist"
          onClick={() => openDialog({ type: "playlistForm" })}
        />
      </header>
      <div className="drawer-list">
        <Resource {...playlists}>
          {(page) => (
            <>
              {page.items.length === 0 && <p className="muted">No playlists yet.</p>}
              <ul>
                {page.items.map((card) => (
                  <li key={card.id}>
                    <button
                      type="button"
                      className="truncate"
                      title={card.name}
                      onClick={() => go({ kind: "playlist", id: card.id, title: card.name })}
                    >
                      {card.name}
                    </button>
                  </li>
                ))}
              </ul>
              <PagingTail
                nextOffset={page.nextOffset}
                loading={playlists.loadingMore}
                error={playlists.moreError}
                onMore={() => loadMore("playlists", playlistPages)}
              />
            </>
          )}
        </Resource>
      </div>
    </>
  );
}

export function Drawer() {
  const open = useUi((s) => s.drawerOpen);
  const { ref, mounted } = usePresence(open, { x: -280 });

  useEffect(() => {
    if (!open || !mounted) return;
    ref.current?.querySelector("button")?.focus();
    const outside = (event: Event) => {
      const target = event.target as Element;
      if (!target.closest(".drawer, .rail, dialog")) useUi.getState().toggleDrawer(false);
    };
    window.addEventListener("pointerdown", outside);
    return () => window.removeEventListener("pointerdown", outside);
  }, [open, mounted, ref]);

  if (!mounted) return null;
  return (
    <div
      ref={ref}
      className="drawer"
      role="region"
      aria-label="Library"
      onKeyDown={(event) => event.key === "Escape" && useUi.getState().toggleDrawer(false)}
    >
      <DrawerBody />
    </div>
  );
}
