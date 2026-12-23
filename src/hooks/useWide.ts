import { useSyncExternalStore } from "react";

// Room for the library and side panel to sit beside the content.
const wide = window.matchMedia("(min-width: 1100px)");

function subscribe(changed: () => void) {
  wide.addEventListener("change", changed);
  return () => wide.removeEventListener("change", changed);
}

export function useWide(): boolean {
  return useSyncExternalStore(subscribe, () => wide.matches);
}
