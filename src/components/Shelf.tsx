import { useEffect, useRef, type KeyboardEvent } from "react";
import type { Card } from "../lib/contract";
import type { Route } from "../lib/routes";
import { duration, gsap, seconds } from "../lib/motion";
import { openRoute } from "../stores/tabs";
import { CardItem } from "./Cards";
import { IconButton } from "./IconButton";

interface Props {
  title: string;
  cards: Card[];
  all?: { label: string; route: Route };
}

export function Shelf({ title, cards, all }: Props) {
  const viewport = useRef<HTMLDivElement>(null);
  const track = useRef<HTMLUListElement>(null);

  useEffect(() => {
    const element = track.current;
    return () => gsap.killTweensOf(element);
  }, []);

  // Scrolls at once, then slides the row from where it was, so only a transform animates.
  const scrollBy = (distance: number) => {
    const box = viewport.current!;
    const offset = Number(gsap.getProperty(track.current, "x"));
    const before = box.scrollLeft;
    box.scrollLeft = before + distance;
    gsap.fromTo(
      track.current,
      { x: offset + box.scrollLeft - before },
      { x: 0, duration: seconds(duration.slow), ease: "power3.out", overwrite: true },
    );
  };

  const page = (step: 1 | -1) => scrollBy(step * viewport.current!.clientWidth * 0.85);

  const onKeyDown = (event: KeyboardEvent) => {
    const step = event.key === "ArrowLeft" ? -1 : event.key === "ArrowRight" ? 1 : 0;
    if (!step || event.altKey) return;
    const buttons = [...track.current!.querySelectorAll<HTMLElement>(".card-open")];
    const from = buttons.findIndex((button) =>
      button.closest("li")!.contains(document.activeElement),
    );
    const next = buttons[from + step];
    if (!next) return;
    event.preventDefault();
    next.focus({ preventScroll: true });
    const box = viewport.current!.getBoundingClientRect();
    const card = next.closest("li")!.getBoundingClientRect();
    if (card.left < box.left) scrollBy(card.left - box.left);
    else if (card.right > box.right) scrollBy(card.right - box.right);
  };

  return (
    <section aria-label={title}>
      <header className="section-head">
        <h2>{title}</h2>
        {all && (
          <button type="button" className="link muted" onClick={() => openRoute(all.route)}>
            {all.label}
          </button>
        )}
        <IconButton icon="back" label={`Scroll ${title} back`} onClick={() => page(-1)} />
        <IconButton icon="forward" label={`Scroll ${title} on`} onClick={() => page(1)} />
      </header>
      <div ref={viewport} className="shelf-viewport">
        <ul ref={track} className="shelf" onKeyDown={onKeyDown}>
          {cards.map((card) => (
            <CardItem key={card.id} card={card} />
          ))}
        </ul>
      </div>
    </section>
  );
}
