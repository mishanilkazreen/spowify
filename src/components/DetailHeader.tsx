import { useEffect, type ReactNode } from "react";
import { play } from "../lib/actions";
import type { Card } from "../lib/contract";
import { openInSpotify } from "../lib/format";
import { checkSaved, toggleSaved, useSaved } from "../stores/saved";
import { Cover } from "./Cover";
import { Icon } from "./icons";

interface Props {
  card: Card;
  saveLabel: [save: string, saved: string];
  children?: ReactNode;
  actions?: ReactNode;
}

export function DetailHeader({ card, saveLabel, children, actions }: Props) {
  const saved = useSaved((s) => s.saved[card.uri]);
  useEffect(() => checkSaved(card.uri), [card.uri]);

  return (
    <header className="detail">
      <Cover url={card.imageUrl} size="header" fallback={card.kind} />
      <div className="detail-text">
        <h1 className="truncate" title={card.name}>
          {card.name}
        </h1>
        {children}
        <div className="actions">
          <button
            type="button"
            className="button primary"
            onClick={() => play({ type: "context", uri: card.uri })}
          >
            <Icon name="play" /> Play
          </button>
          <button
            type="button"
            className="button"
            aria-pressed={saved === true}
            onClick={() => toggleSaved(card.uri)}
          >
            <Icon name="saved" /> {saved ? saveLabel[1] : saveLabel[0]}
          </button>
          {actions}
          <button
            type="button"
            className="button quiet"
            onClick={() => openInSpotify(card.kind, card.id)}
          >
            <Icon name="external" /> Open in Spotify
          </button>
        </div>
      </div>
    </header>
  );
}
