import type { Card } from "../lib/contract";
import { openRoute } from "../stores/tabs";
import { Cover } from "./Cover";

export function CardGrid({ cards, row }: { cards: Card[]; row?: boolean }) {
  return (
    <ul className={row ? "cards cards-row" : "cards"}>
      {cards.map((card) => (
        <li key={card.id}>
          <button
            type="button"
            className="card"
            onClick={() => openRoute({ kind: card.kind, id: card.id, title: card.name })}
          >
            <Cover url={card.imageUrl} size="card" fallback={card.kind} />
            <span className="name truncate" title={card.name}>
              {card.name}
            </span>
            <span className="sub truncate" title={card.subtitle}>
              {card.subtitle}
            </span>
          </button>
        </li>
      ))}
    </ul>
  );
}
