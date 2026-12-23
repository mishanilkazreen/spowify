import { useVirtualizer } from "@tanstack/react-virtual";
import {
  useCallback,
  useEffect,
  useId,
  useLayoutEffect,
  useRef,
  useState,
  type KeyboardEvent,
  type PointerEvent,
} from "react";
import { play } from "../lib/actions";
import type { Track, TrackRow } from "../lib/contract";
import { errorText } from "../lib/errors";
import { pixels } from "../lib/tokens";
import { playRequest, type PlaySource } from "../lib/play";
import { usePlayer } from "../stores/player";
import { openTrackMenu } from "./trackMenu";
import { TrackRowView, type Columns } from "./TrackRowView";
import { useScrollMemory } from "../hooks/useScrollMemory";

export interface Editing {
  move: (from: number, insertBefore: number) => void;
  remove: (uri: string) => void;
}

interface Props {
  label: string;
  tracks: (Track | TrackRow)[];
  source: PlaySource;
  columns?: Partial<Columns>;
  // Fills the remaining height, scrolls on its own and renders only visible rows.
  virtual?: { memoryKey: string; total: number; more: boolean; onEnd: () => void };
  moreError?: unknown;
  editing?: Editing;
}

export function TrackTable({ label, tracks, source, columns, virtual, moreError, editing }: Props) {
  const id = useId();
  const [rowHeight] = useState(() => pixels("--row-height"));
  const scroller = useRef<HTMLDivElement>(null);
  const dropLine = useRef<HTMLDivElement>(null);
  const [chosen, setSelected] = useState(0);
  // Rows can disappear from under the selection.
  const selected = Math.max(0, Math.min(chosen, tracks.length - 1));
  const currentUri = usePlayer((s) => s.player?.track?.uri);
  const album = columns?.album ?? true;
  const added = columns?.added ?? false;

  // eslint-disable-next-line react-hooks/incompatible-library
  const rows = useVirtualizer({
    count: tracks.length,
    getScrollElement: () => scroller.current,
    estimateSize: () => rowHeight,
    overscan: 8,
    enabled: virtual !== undefined,
  });
  const visible = virtual ? rows.getVirtualItems() : [];
  const lastVisible = visible[visible.length - 1]?.index ?? 0;
  useScrollMemory(virtual?.memoryKey, scroller);

  useEffect(() => {
    if (virtual?.more && !moreError && lastVisible >= tracks.length - 12) virtual.onEnd();
  }, [virtual, moreError, lastVisible, tracks.length]);

  // Rows are memoised, so their callbacks read the latest props from here.
  const latest = useRef({ tracks, source, editing });
  useLayoutEffect(() => {
    latest.current = { tracks, source, editing };
  });

  const playAt = useCallback((index: number) => {
    const { tracks, source } = latest.current;
    if (tracks[index]?.playable) play(playRequest(source, tracks, index));
  }, []);

  const menuAt = useCallback((index: number, x: number, y: number) => {
    const { tracks, source, editing } = latest.current;
    const track = tracks[index];
    const copies = tracks.filter((other) => other.uri === track.uri).length;
    const extra = editing
      ? [
          { label: "Move up", disabled: index === 0, onSelect: () => editing.move(index, index - 1) },
          {
            label: "Move down",
            disabled: index === tracks.length - 1,
            onSelect: () => editing.move(index, index + 2),
          },
          {
            label:
              copies > 1
                ? `Remove all ${copies} copies from this playlist`
                : "Remove from this playlist",
            onSelect: () => editing.remove(track.uri),
          },
        ]
      : [];
    openTrackMenu({ track, tracks, index, source, x, y, extra });
  }, []);

  const drag = useCallback((from: number, event: PointerEvent) => {
    event.preventDefault();
    const area = scroller.current!;
    const line = dropLine.current!;
    let target = from;
    const moved = ({ clientY }: globalThis.PointerEvent) => {
      const box = area.getBoundingClientRect();
      if (clientY < box.top + 24) area.scrollTop -= 16;
      if (clientY > box.bottom - 24) area.scrollTop += 16;
      const offset = clientY - box.top + area.scrollTop;
      const nearest = Math.round(offset / rowHeight);
      target = Math.max(0, Math.min(nearest, latest.current.tracks.length));
      line.style.opacity = "1";
      line.style.transform = `translateY(${target * rowHeight}px)`;
    };
    const done = () => {
      window.removeEventListener("pointermove", moved);
      window.removeEventListener("pointerup", done);
      window.removeEventListener("pointercancel", done);
      line.style.opacity = "0";
      if (target !== from && target !== from + 1) latest.current.editing?.move(from, target);
    };
    window.addEventListener("pointermove", moved);
    window.addEventListener("pointerup", done);
    window.addEventListener("pointercancel", done);
  }, [rowHeight]);

  const select = useCallback((index: number) => {
    setSelected(index);
    scroller.current?.focus({ preventScroll: true });
  }, []);

  const onKeyDown = (event: KeyboardEvent) => {
    if (event.target !== event.currentTarget) return;
    const index = selected;
    const steps: Record<string, number> = {
      ArrowUp: index - 1,
      ArrowDown: index + 1,
      PageUp: index - 10,
      PageDown: index + 10,
      Home: 0,
      End: tracks.length - 1,
    };

    if (editing && event.altKey && event.shiftKey && /^Arrow(Up|Down)$/.test(event.key)) {
      const up = event.key === "ArrowUp";
      const next = up ? index - 1 : index + 1;
      if (next < 0 || next >= tracks.length) return;
      editing.move(index, up ? next : index + 2);
      setSelected(next);
    } else if (event.key in steps && !event.altKey) {
      const next = Math.max(0, Math.min(steps[event.key], tracks.length - 1));
      setSelected(next);
      if (virtual) rows.scrollToIndex(next);
      else document.getElementById(`${id}-${next}`)?.scrollIntoView({ block: "nearest" });
    } else if (event.key === "Enter") playAt(index);
    else if (event.key === "ContextMenu" || (event.shiftKey && event.key === "F10")) {
      const box = document.getElementById(`${id}-${index}`)?.getBoundingClientRect();
      if (box) menuAt(index, box.left + 48, box.bottom);
    } else return;
    event.preventDefault();
  };

  const row = (index: number, style?: { transform: string }) => (
    <TrackRowView
      key={`${index}:${tracks[index].uri}`}
      id={`${id}-${index}`}
      index={index}
      track={tracks[index]}
      columns={{ album, added }}
      current={tracks[index].uri === currentUri}
      selected={index === selected}
      draggable={editing !== undefined}
      style={style}
      onSelect={select}
      onPlay={playAt}
      onMenu={menuAt}
      onDrag={drag}
    />
  );

  return (
    <div
      className={`track-table ${album ? "has-album" : ""} ${added ? "has-added" : ""} ${virtual ? "fill" : ""}`}
    >
      <div
        ref={scroller}
        className="track-scroll"
        role="grid"
        tabIndex={0}
        aria-label={label}
        aria-rowcount={virtual?.total ?? tracks.length}
        aria-activedescendant={tracks.length ? `${id}-${selected}` : undefined}
        onKeyDown={onKeyDown}
      >
        {virtual ? (
          <div className="track-space" style={{ height: rows.getTotalSize() }}>
            {visible.map((item) => row(item.index, { transform: `translateY(${item.start}px)` }))}
            <div ref={dropLine} className="drop-line" />
          </div>
        ) : (
          tracks.map((_, index) => row(index))
        )}
      </div>
      {moreError != null && virtual && (
        <p className="more-error" role="alert">
          {errorText(moreError)}{" "}
          <button type="button" className="link" onClick={virtual.onEnd}>
            Try again
          </button>
        </p>
      )}
    </div>
  );
}
