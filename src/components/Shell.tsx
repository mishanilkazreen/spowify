import { useEffect, useLayoutEffect, useRef } from "react";
import { useShortcuts } from "../hooks/useShortcuts";
import { useWide } from "../hooks/useWide";
import { duration, gsap, reducedMotion } from "../lib/motion";
import { watchPlayer } from "../stores/player";
import { useUi } from "../stores/ui";
import { Dialogs } from "./Dialogs";
import { Dock } from "./Dock";
import { Library } from "./Library";
import { MenuHost } from "./MenuHost";
import { Rail } from "./Rail";
import { SidePanel } from "./SidePanel";
import { TabStrip } from "./TabStrip";
import { ViewHost } from "./ViewHost";

/**
 * Slides the content from where it was when the library changes width.
 * The layout changes once; only a transform animates.
 */
function useContentSlide() {
  const content = useRef<HTMLElement>(null);
  const before = useRef<number>(null);
  const pinned = useUi((s) => s.libraryPinned);
  const collapsed = useUi((s) => s.libraryCollapsed);
  const width = useUi((s) => s.libraryWidth);

  useLayoutEffect(
    () =>
      useUi.subscribe((now, previous) => {
        const changed =
          now.libraryPinned !== previous.libraryPinned ||
          now.libraryCollapsed !== previous.libraryCollapsed ||
          now.libraryWidth !== previous.libraryWidth;
        // Read before React applies the change, including any slide still running.
        if (changed) before.current = content.current!.getBoundingClientRect().left;
      }),
    [],
  );

  useLayoutEffect(() => {
    const element = content.current!;
    if (before.current === null) return;
    gsap.killTweensOf(element);
    gsap.set(element, { x: 0 });
    const shift = before.current - element.getBoundingClientRect().left;
    before.current = null;
    if (!shift || reducedMotion()) return;
    gsap.fromTo(
      element,
      { x: shift },
      { x: 0, duration: duration.base, ease: "power3.out", clearProps: "transform" },
    );
  }, [pinned, collapsed, width]);

  return content;
}

/** Places the main regions. Their grid areas are named in styles/layout.css. */
export function Shell() {
  useShortcuts();
  useEffect(watchPlayer, []);
  const wide = useWide();
  const content = useContentSlide();

  return (
    <div className="shell" data-wide={wide || undefined}>
      <Rail />
      <TabStrip />
      <Library />
      <ViewHost ref={content} />
      <SidePanel />
      <Dock />
      <MenuHost />
      <Dialogs />
    </div>
  );
}
