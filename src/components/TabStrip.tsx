import { useLayoutEffect, useRef, type KeyboardEvent, type PointerEvent } from "react";
import { duration, Flip, gsap, reducedMotion, seconds, useGSAP } from "../lib/motion";
import { isPinned, routeKey, routeTitle, type Route } from "../lib/routes";
import { useTabs } from "../stores/tabs";
import { Icon, type IconName } from "./icons";
import { IconButton } from "./IconButton";
import { TopSearch } from "./TopSearch";

const icons: Record<Route["kind"], IconName> = {
  home: "home",
  search: "search",
  liked: "saved",
  albums: "album",
  artists: "artist",
  playlists: "playlist",
  settings: "settings",
  setup: "settings",
  album: "album",
  artist: "artist",
  playlist: "playlist",
};

const DRAG_THRESHOLD = 6;

// Leaves a copy of a closed tab in place so it can collapse while the others slide over it.
function collapse(tab: HTMLElement) {
  const ghost = tab.cloneNode(true) as HTMLElement;
  ghost.className = "tab-ghost";
  ghost.setAttribute("aria-hidden", "true");
  ghost.inert = true;
  ghost.removeAttribute("data-flip-id");
  ghost.style.left = `${tab.offsetLeft}px`;
  ghost.style.width = `${tab.offsetWidth}px`;
  tab.parentElement!.append(ghost);
  gsap.to(ghost, {
    scaleX: 0,
    opacity: 0,
    transformOrigin: "left",
    duration: duration.base,
    onComplete: () => ghost.remove(),
  });
}

export function TabStrip() {
  const tabs = useTabs((s) => s.tabs);
  const activeKey = useTabs((s) => s.activeKey);
  const canGoBack = useTabs((s) => s.cursor > 0);
  const canGoForward = useTabs((s) => s.cursor < s.history.length - 1);
  const list = useRef<HTMLDivElement>(null);
  const indicator = useRef<HTMLSpanElement>(null);
  const before = useRef<Flip.FlipState>(null);
  const dragged = useRef(false);

  // Positions have to be read before React applies the change, so listen to the store.
  useLayoutEffect(
    () =>
      useTabs.subscribe((now, previous) => {
        if (now.tabs === previous.tabs || reducedMotion()) return;
        const elements = [...list.current!.querySelectorAll<HTMLElement>(".tab")];
        before.current = Flip.getState(elements);
        const kept = new Set(now.tabs.map(routeKey));
        elements.filter((tab) => !kept.has(tab.dataset.flipId!)).forEach(collapse);
      }),
    [],
  );

  useGSAP(
    () => {
      const strip = list.current!;
      if (before.current) {
        Flip.from(before.current, {
          targets: strip.querySelectorAll(".tab"),
          duration: duration.base,
          ease: "power2.out",
          scale: true,
          onEnter: (entering) =>
            gsap.fromTo(
              entering,
              { scaleX: 0.3, opacity: 0, transformOrigin: "left" },
              { scaleX: 1, opacity: 1, duration: duration.base, ease: "power2.out" },
            ),
        });
        before.current = null;
      }
      const active = strip.querySelector<HTMLElement>(".tab.active");
      if (!active) return;
      gsap.to(indicator.current, {
        x: active.offsetLeft,
        scaleX: active.offsetWidth,
        duration: seconds(duration.slow),
        ease: "power3.out",
        overwrite: true,
      });
      active.scrollIntoView({ block: "nearest", inline: "nearest" });
    },
    { dependencies: [tabs, activeKey] },
  );

  useLayoutEffect(() => {
    const observer = new ResizeObserver(() => {
      const active = list.current!.querySelector<HTMLElement>(".tab.active");
      if (active) {
        gsap.set(indicator.current, { x: active.offsetLeft, scaleX: active.offsetWidth });
      }
    });
    observer.observe(list.current!);
    return () => observer.disconnect();
  }, []);

  const startDrag = (key: string, event: PointerEvent) => {
    dragged.current = false;
    if (event.button !== 0) return;
    const start = event.clientX;
    const moved = ({ clientX }: globalThis.PointerEvent) => {
      if (Math.abs(clientX - start) < DRAG_THRESHOLD && !dragged.current) return;
      dragged.current = true;
      const strip = list.current!;
      const x = clientX - strip.getBoundingClientRect().left + strip.scrollLeft;
      const over = [...strip.querySelectorAll<HTMLElement>(".tab")].findIndex(
        (tab) => x >= tab.offsetLeft && x < tab.offsetLeft + tab.offsetWidth,
      );
      if (over !== -1) useTabs.getState().move(key, over);
    };
    const done = () => {
      window.removeEventListener("pointermove", moved);
      window.removeEventListener("pointerup", done);
      window.removeEventListener("pointercancel", done);
    };
    window.addEventListener("pointermove", moved);
    window.addEventListener("pointerup", done);
    window.addEventListener("pointercancel", done);
  };

  const onKeyDown = (route: Route, index: number, event: KeyboardEvent) => {
    const { move, close, open } = useTabs.getState();
    const key = routeKey(route);
    const step = event.key === "ArrowLeft" ? -1 : event.key === "ArrowRight" ? 1 : 0;

    if (step && event.altKey && event.shiftKey) move(key, index + step);
    else if (step && !event.altKey) {
      const next = tabs[(index + step + tabs.length) % tabs.length];
      open(next);
      list.current!.querySelector<HTMLElement>(`[data-flip-id="${routeKey(next)}"] button`)?.focus();
    } else if (event.key === "Delete") {
      close(key);
      // The next active tab is only in the DOM after React renders.
      requestAnimationFrame(() =>
        list.current?.querySelector<HTMLElement>(".tab.active button")?.focus(),
      );
    } else return;
    event.preventDefault();
  };

  return (
    <header className="tab-bar">
      <IconButton
        icon="back"
        label="Back (Alt+Left)"
        disabled={!canGoBack}
        onClick={() => useTabs.getState().travel(-1)}
      />
      <IconButton
        icon="forward"
        label="Forward (Alt+Right)"
        disabled={!canGoForward}
        onClick={() => useTabs.getState().travel(1)}
      />
      <div ref={list} className="tabs" role="tablist" aria-label="Open tabs">
        {tabs.map((route, index) => {
          const key = routeKey(route);
          const active = key === activeKey;
          const title = routeTitle(route);
          return (
            <div
              key={key}
              data-flip-id={key}
              role="presentation"
              className={active ? "tab active" : "tab"}
              onAuxClick={(event) => event.button === 1 && useTabs.getState().close(key)}
            >
              <button
                type="button"
                role="tab"
                aria-selected={active}
                aria-controls="view"
                tabIndex={active ? 0 : -1}
                title={title}
                onPointerDown={(event) => startDrag(key, event)}
                onClick={() => !dragged.current && useTabs.getState().open(route)}
                onKeyDown={(event) => onKeyDown(route, index, event)}
              >
                <Icon name={icons[route.kind]} />
                <span className="truncate">{title}</span>
              </button>
              {!isPinned(route) && (
                <IconButton
                  icon="close"
                  label={`Close ${title}`}
                  tabIndex={-1}
                  onClick={() => useTabs.getState().close(key)}
                />
              )}
            </div>
          );
        })}
        <span ref={indicator} className="tab-indicator" />
      </div>
      <TopSearch />
    </header>
  );
}
