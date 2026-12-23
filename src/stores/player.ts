import { create } from "zustand";
import { call, on } from "../lib/api";
import type { PlayerState, Queue } from "../lib/contract";

interface Store {
  player: PlayerState | null;
  queue: Queue | null;
}

export const usePlayer = create<Store>()(() => ({ player: null, queue: null }));

/** Follows player events. Returns a function that stops listening. */
export function watchPlayer(): () => void {
  const stops = [
    on("player://state", (player) => usePlayer.setState({ player })),
    on("player://queue", (queue) => usePlayer.setState({ queue })),
  ];

  // The player may not be running yet; events fill these in once it is.
  Promise.all(stops).then(() => {
    call("get_player_state").then(
      (player) => usePlayer.setState((s) => ({ player: s.player ?? player })),
      () => {},
    );
    call("get_queue").then(
      (queue) => usePlayer.setState((s) => ({ queue: s.queue ?? queue })),
      () => {},
    );
  });

  return () => stops.forEach((stop) => stop.then((unlisten) => unlisten()));
}

export function positionNow(player: PlayerState): number {
  const elapsed = player.status === "playing" ? Date.now() - player.positionAt : 0;
  const position = player.positionMs + Math.max(0, elapsed);
  return Math.min(position, player.track?.durationMs ?? 0);
}
