import { useEffect, useRef, useState, type KeyboardEvent, type PointerEvent } from "react";
import { usePresence } from "../hooks/usePresence";
import { useResource } from "../hooks/useResource";
import { useWide } from "../hooks/useWide";
import type { Card, Page } from "../lib/contract";
import { duration, gsap, seconds, useGSAP } from "../lib/motion";
import { albumPages, fetchAlbums, fetchArtists, fetchPlaylists, playlistPages } from "../lib/pages";
import { routeKey, type Route } from "../lib/routes";
import { pixels } from "../lib/tokens";
import { loadMore, type PageLens } from "../stores/cache";
import { openDialog } from "../stores/overlays";
import { openRoute, useTabs } from "../stores/tabs";
import { useUi, type LibraryKind } from "../stores/ui";
import { Cover } from "./Cover";
import { Icon } from "./icons";
import { IconButton } from "./IconButton";
import { PagingTail } from "./PagingTail";
import { Empty, Resource } from "./States";

const kinds: [LibraryKind, string][] = [
  ["playlists", "Playlists"],
  ["albums", "Albums"],
  ["artists", "Artists"],
];

const RESIZE_STEP = 16;

// The overlay closes once something is chosen; the column stays.
function go(route: Route) {
  openRoute(route);
  useUi.getState().toggleDrawer(false);
}

interface ItemProps {
  route: Route;
  name: string;
  detail: string;
  card?: Card;
  collapsed: boolean;
}

function Item({ route, name, detail, card, collapsed }: ItemProps) {
  const current = useTabs((s) => s.activeKey === routeKey(route));
  return (
    <li>
      <button
        type="button"
        className="library-item"
        title={collapsed ? name : undefined}
        aria-label={collapsed ? name : undefined}
        aria-current={current ? "page" : undefined}
        onClick={() => go(route)}
      >
        {card ? (
          <Cover url={card.imageUrl} size="list" fallback={card.kind} />
        ) : (
          <span className="cover cover-list">
            <Icon name="saved" />
          </span>
        )}
        {!collapsed && (
          <span className="names">
            <span className="name truncate" title={name}>
              {name}
            </span>
            <span className="sub truncate">{detail}</span>
          </span>
        )}
      </button>
    </li>
  );
}

interface ListProps {
  cards: Card[];
  filter: string;
  collapsed: boolean;
  // More pages may still hold a match.
  complete: boolean;
}

function Items({ cards, filter, collapsed, complete }: ListProps) {
  const wanted = filter.trim().toLocaleLowerCase();
  const matches = cards.filter((card) => card.name.toLocaleLowerCase().includes(wanted));
  return (
    <>
      <ul>
        {!wanted && (
          <Item
            route={{ kind: "liked" }}
            name="Liked tracks"
            detail="Your saved tracks"
            collapsed={collapsed}
          />
        )}
        {matches.map((card) => (
          <Item
            key={card.id}
            route={{ kind: card.kind, id: card.id, title: card.name }}
            name={card.name}
            detail={card.subtitle}
            card={card}
            collapsed={collapsed}
          />
        ))}
      </ul>
      {matches.length === 0 && complete && (
        <Empty title={wanted ? "No matches" : "Nothing saved here yet"} />
      )}
    </>
  );
}

type ViewProps = Pick<ListProps, "filter" | "collapsed">;

interface PagedProps extends ViewProps {
  cacheKey: string;
  fetchFirst: () => Promise<Page<Card>>;
  lens: PageLens<Page<Card>, Card>;
}

function PagedList({ cacheKey, fetchFirst, lens, ...view }: PagedProps) {
  const list = useResource<Page<Card>>(cacheKey, fetchFirst);
  return (
    <Resource {...list}>
      {(page) => (
        <>
          <Items cards={page.items} complete={page.nextOffset === null} {...view} />
          <PagingTail
            nextOffset={page.nextOffset}
            loading={list.loadingMore}
            error={list.moreError}
            onMore={() => loadMore(cacheKey, lens)}
          />
        </>
      )}
    </Resource>
  );
}

function ArtistList(view: ViewProps) {
  const artists = useResource<Card[]>("artists", fetchArtists);
  return (
    <Resource {...artists}>{(cards) => <Items cards={cards} complete {...view} />}</Resource>
  );
}

function Contents({ column, collapsed }: { column: boolean; collapsed: boolean }) {
  const kind = useUi((s) => s.libraryKind);
  const wide = useWide();
  const [filter, setFilter] = useState("");
  const { prefer } = useUi.getState();
  const view = { filter: collapsed ? "" : filter, collapsed };

  return (
    <>
      <header className="library-head">
        {!collapsed && <h2>Library</h2>}
        <IconButton
          icon="plus"
          label="New playlist"
          onClick={() => openDialog({ type: "playlistForm" })}
        />
        {!collapsed && (
          <IconButton icon="external" label={`Open all ${kind}`} onClick={() => go({ kind })} />
        )}
        {column && (
          <IconButton
            icon={collapsed ? "expand" : "collapse"}
            label={collapsed ? "Expand library" : "Collapse to covers"}
            onClick={() => prefer({ libraryCollapsed: !collapsed })}
          />
        )}
        {wide && (
          <IconButton
            icon="pin"
            label={column ? "Unpin library" : "Pin library"}
            aria-pressed={column}
            onClick={() => {
              prefer({ libraryPinned: !column });
              useUi.getState().toggleDrawer(false);
            }}
          />
        )}
      </header>
      {!collapsed && (
        <>
          <div className="library-filter">
            <input
              className="field"
              type="search"
              aria-label="Filter library"
              placeholder="Filter"
              value={filter}
              onChange={(event) => setFilter(event.target.value)}
            />
          </div>
          <div className="segments" role="tablist" aria-label="Show">
            {kinds.map(([value, label]) => (
              <button
                type="button"
                role="tab"
                key={value}
                className="segment"
                aria-selected={kind === value}
                onClick={() => prefer({ libraryKind: value })}
              >
                {label}
              </button>
            ))}
          </div>
        </>
      )}
      <div className="library-list">
        {kind === "playlists" && (
          <PagedList
            cacheKey="playlists"
            fetchFirst={fetchPlaylists}
            lens={playlistPages}
            {...view}
          />
        )}
        {kind === "albums" && (
          <PagedList cacheKey="albums" fetchFirst={fetchAlbums} lens={albumPages} {...view} />
        )}
        {kind === "artists" && <ArtistList {...view} />}
      </div>
    </>
  );
}

// While dragging only a guide moves, so the page is laid out once, on release.
function Resizer({ panel }: { panel: () => HTMLElement }) {
  const guide = useRef<HTMLSpanElement>(null);
  const stored = useUi((s) => s.libraryWidth);
  const clamp = (width: number) =>
    Math.round(
      Math.max(pixels("--library-width-min"), Math.min(width, pixels("--library-width-max"))),
    );
  const commit = (width: number) => useUi.getState().prefer({ libraryWidth: clamp(width) });

  const onPointerDown = (event: PointerEvent<HTMLDivElement>) => {
    if (event.button !== 0) return;
    event.preventDefault();
    const handle = event.currentTarget;
    handle.setPointerCapture(event.pointerId);
    handle.classList.add("dragging");
    const start = event.clientX;
    const from = panel().offsetWidth;
    let width = from;
    handle.onpointermove = (move) => {
      width = clamp(from + move.clientX - start);
      guide.current!.style.transform = `translateX(${width - from}px)`;
    };
    handle.onpointerup = handle.onpointercancel = () => {
      handle.onpointermove = handle.onpointerup = handle.onpointercancel = null;
      handle.classList.remove("dragging");
      guide.current!.style.transform = "";
      if (width !== from) commit(width);
    };
  };

  const onKeyDown = (event: KeyboardEvent) => {
    const step = event.key === "ArrowLeft" ? -1 : event.key === "ArrowRight" ? 1 : 0;
    if (!step || event.altKey) return;
    event.preventDefault();
    commit(panel().offsetWidth + step * RESIZE_STEP);
  };

  return (
    <div
      className="library-resizer"
      role="separator"
      aria-orientation="vertical"
      aria-label="Library width"
      aria-valuenow={stored ?? pixels("--library-width")}
      aria-valuemin={pixels("--library-width-min")}
      aria-valuemax={pixels("--library-width-max")}
      tabIndex={0}
      onPointerDown={onPointerDown}
      onKeyDown={onKeyDown}
    >
      <span ref={guide} />
    </div>
  );
}

function widthStyle(width: number | null) {
  return width === null ? undefined : ({ "--library-user-width": `${width}px` } as object);
}

function Column() {
  const ref = useRef<HTMLElement>(null);
  const collapsed = useUi((s) => s.libraryCollapsed);
  const width = useUi((s) => s.libraryWidth);

  useGSAP(() => {
    gsap.from(ref.current, {
      xPercent: -100,
      duration: seconds(duration.base),
      ease: "power3.out",
      clearProps: "transform",
    });
  });

  return (
    <aside
      ref={ref}
      className={collapsed ? "library collapsed" : "library"}
      style={widthStyle(width)}
      aria-label="Library"
    >
      <Contents column collapsed={collapsed} />
      {!collapsed && <Resizer panel={() => ref.current!} />}
    </aside>
  );
}

function Overlay() {
  const open = useUi((s) => s.drawerOpen);
  const width = useUi((s) => s.libraryWidth);
  const { ref, mounted } = usePresence(open, { xPercent: -100 });

  useEffect(() => {
    if (!open || !mounted) return;
    ref.current?.querySelector("button")?.focus();
    const outside = (event: Event) => {
      const target = event.target as Element;
      if (!target.closest(".library, .rail, dialog")) useUi.getState().toggleDrawer(false);
    };
    window.addEventListener("pointerdown", outside);
    return () => window.removeEventListener("pointerdown", outside);
  }, [open, mounted, ref]);

  if (!mounted) return null;
  return (
    <aside
      ref={ref}
      className="library overlay"
      style={widthStyle(width)}
      aria-label="Library"
      onKeyDown={(event) => event.key === "Escape" && useUi.getState().toggleDrawer(false)}
    >
      <Contents column={false} collapsed={false} />
    </aside>
  );
}

export function Library() {
  const wide = useWide();
  const pinned = useUi((s) => s.libraryPinned);
  return wide && pinned ? <Column /> : <Overlay />;
}
