import { useEffect, useRef } from "react";
import { attempt } from "../lib/actions";
import { call } from "../lib/api";
import { clock } from "../lib/format";
import { positionNow, usePlayer } from "../stores/player";
import { Slider, type SliderHandle } from "./Slider";

const TICK_MS = 250;
// How long to trust a seek before the player confirms it.
const SEEK_HOLD_MS = 1500;

export function SeekBar() {
  const length = usePlayer((s) => s.player?.track?.durationMs ?? 0);
  const slider = useRef<SliderHandle>(null);
  const elapsed = useRef<HTMLSpanElement>(null);
  const heldUntil = useRef(0);

  // Progress is written straight to the DOM so playback never re-renders the app.
  useEffect(() => {
    let timer: ReturnType<typeof setInterval> | undefined;
    const draw = () => {
      const { player } = usePlayer.getState();
      if (Date.now() < heldUntil.current) return;
      const position = player ? positionNow(player) : 0;
      const total = player?.track?.durationMs ?? 0;
      if (slider.current?.show(total ? position / total : 0)) {
        elapsed.current!.textContent = clock(position);
      }
    };
    const sync = () => {
      draw();
      clearInterval(timer);
      const playing = usePlayer.getState().player?.status === "playing";
      if (playing && !document.hidden) timer = setInterval(draw, TICK_MS);
    };
    const stop = usePlayer.subscribe((now, before) => {
      if (now.player === before.player) return;
      if (now.player?.positionAt !== before.player?.positionAt) heldUntil.current = 0;
      sync();
    });
    document.addEventListener("visibilitychange", sync);
    sync();
    return () => {
      stop();
      clearInterval(timer);
      document.removeEventListener("visibilitychange", sync);
    };
  }, []);

  return (
    <div className="seek">
      <span ref={elapsed} className="time">
        0:00
      </span>
      <Slider
        ref={slider}
        label="Seek"
        disabled={length === 0}
        keyStep={() => (length ? 5000 / length : 0)}
        text={(fraction) => `${clock(fraction * length)} of ${clock(length)}`}
        onScrub={(fraction) => {
          elapsed.current!.textContent = clock(fraction * length);
        }}
        onCommit={(fraction) => {
          heldUntil.current = Date.now() + SEEK_HOLD_MS;
          elapsed.current!.textContent = clock(fraction * length);
          attempt(call("seek", { positionMs: Math.round(fraction * length) }));
        }}
      />
      <span className="time">{clock(length)}</span>
    </div>
  );
}
