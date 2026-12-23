import { play } from "../lib/actions";
import type { Card } from "../lib/contract";
import { openRoute } from "../stores/tabs";
import { Cover } from "./Cover";
import { IconButton } from "./IconButton";

// Play sits beside the title, since nothing may cover the art.
export function CardItem({ card }: { card: Card }) {
  const open = () => openRoute({ kind: card.kind, id: card.id, title: card.name });
  return (
    <li className="card">
      <button type="button" className="card-cover" tabIndex={-1} aria-hidden="true" onClick={open}>
        <Cover url={card.imageUrl} size="card" fallback={card.kind} />
      </button>
      <div className="card-text">
        <button type="button" className="card-open" onClick={open}>
          <span className="name truncate" title={card.name}>
            {card.name}
          </span>
          <span className="sub truncate" title={card.subtitle}>
            {card.subtitle}
          </span>
        </button>
        <IconButton
          icon="play"
          label={`Play ${card.name}`}
          className="card-play"
          onClick={() => play({ type: "context", uri: card.uri })}
        />
      </div>
    </li>
  );
}

export function CardGrid({ cards }: { cards: Card[] }) {
  return (
    <ul className="cards">
      {cards.map((card) => (
        <CardItem key={card.id} card={card} />
      ))}
    </ul>
  );
}
