import { useEffect } from "react";
import { attempt } from "../lib/actions";
import { call } from "../lib/api";
import { usePlayer } from "../stores/player";
import { openRoute, useTabs } from "../stores/tabs";
import { useUi } from "../stores/ui";

const TYPING = "input:not([type=checkbox]), textarea, [contenteditable=true]";
const TAKES_SPACE = "button, a, input, summary, [role=slider], [role=menuitem], [role=tab]";

export function togglePlayback() {
  const playing = usePlayer.getState().player?.status === "playing";
  return attempt(call(playing ? "pause" : "resume"));
}

function handle(event: KeyboardEvent) {
  const target = event.target as Element;
  const ctrl = event.ctrlKey || event.metaKey;
  if (target.closest(TYPING) || document.querySelector("dialog[open]")) return;

  const { activeKey, close, cycle, travel } = useTabs.getState();
  const key = event.key.toLowerCase();

  if (event.code === "Space" && !ctrl && !target.closest(TAKES_SPACE)) togglePlayback();
  else if (ctrl && (key === "k" || key === "l")) {
    openRoute({ kind: "search" });
    useUi.getState().focusSearch();
  } else if (ctrl && key === "w") close(activeKey);
  else if (ctrl && key === "tab") cycle(event.shiftKey ? -1 : 1);
  else if (event.altKey && !event.shiftKey && key === "arrowleft") travel(-1);
  else if (event.altKey && !event.shiftKey && key === "arrowright") travel(1);
  else return;

  event.preventDefault();
}

export function useShortcuts() {
  useEffect(() => {
    window.addEventListener("keydown", handle);
    return () => window.removeEventListener("keydown", handle);
  }, []);
}
