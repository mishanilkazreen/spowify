import { memo, type CSSProperties, type MouseEvent, type PointerEvent } from "react";
import type { Track, TrackRow } from "../lib/contract";
import { clock, day } from "../lib/format";
import { Cover } from "./Cover";
import { IconButton } from "./IconButton";

export interface Columns {
  album: boolean;
  added: boolean;
}

interface Props {
  id: string;
  track: Track | TrackRow;
  index: number;
  columns: Columns;
  current: boolean;
  selected: boolean;
  draggable: boolean;
  style?: CSSProperties;
  onSelect: (index: number) => void;
  onPlay: (index: number) => void;
  onMenu: (index: number, x: number, y: number) => void;
  onDrag: (index: number, event: PointerEvent) => void;
}

export function Explicit() {
  return <span className="tag">explicit</span>;
}

export const TrackRowView = memo(function TrackRowView({
  id,
  track,
  index,
  columns,
  current,
  selected,
  draggable,
  style,
  onSelect,
  onPlay,
  onMenu,
  onDrag,
}: Props) {
  const artists = track.artists.map((artist) => artist.name).join(", ");
  const added = "addedAt" in track ? day(track.addedAt) : "";
  const contextMenu = (event: MouseEvent) => {
    event.preventDefault();
    onSelect(index);
    onMenu(index, event.clientX, event.clientY);
  };

  return (
    <div
      id={id}
      role="row"
      aria-rowindex={index + 1}
      aria-selected={selected}
      aria-disabled={!track.playable}
      aria-current={current ? "true" : undefined}
      className="track-row"
      style={style}
      onClick={() => onSelect(index)}
      onDoubleClick={() => onPlay(index)}
      onContextMenu={contextMenu}
    >
      <span role="gridcell" className="cell-index">
        {draggable ? (
          <IconButton
            icon="grip"
            label="Drag to reorder"
            className="grip"
            tabIndex={-1}
            onPointerDown={(event) => onDrag(index, event)}
          />
        ) : (
          index + 1
        )}
      </span>
      <span role="gridcell" className="cell-title">
        <Cover url={track.imageUrl} />
        <span className="names">
          <span className="name truncate" title={track.name}>
            {track.name}
          </span>
          <span className="sub">
            {track.explicit && <Explicit />}
            {!track.playable && <span className="tag">unavailable</span>}
            <span className="truncate" title={artists}>
              {artists}
            </span>
          </span>
        </span>
      </span>
      {columns.album && (
        <span role="gridcell" className="cell-album truncate" title={track.album?.name}>
          {track.album?.name}
        </span>
      )}
      {columns.added && (
        <span role="gridcell" className="cell-added truncate">
          {added}
        </span>
      )}
      <span role="gridcell" className="cell-time">
        {clock(track.durationMs)}
      </span>
      <span role="gridcell">
        <IconButton
          icon="more"
          label={`More actions for ${track.name}`}
          tabIndex={-1}
          onClick={(event) => {
            const box = event.currentTarget.getBoundingClientRect();
            onSelect(index);
            onMenu(index, box.right - 200, box.bottom);
          }}
          onDoubleClick={(event) => event.stopPropagation()}
        />
      </span>
    </div>
  );
});
