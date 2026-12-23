import { create } from "zustand";
import type { Card } from "../lib/contract";

export interface MenuItem {
  label: string;
  // A uri turns the label into a save/remove toggle for it.
  savedUri?: string;
  disabled?: boolean;
  onSelect: () => void;
}

export interface MenuState {
  x: number;
  y: number;
  label: string;
  items: MenuItem[];
  returnFocus: HTMLElement | null;
}

export type DialogState =
  | { type: "addToPlaylist"; uris: string[] }
  | { type: "playlistForm"; playlist?: Card; description?: string; uris?: string[] };

interface Store {
  menu: MenuState | null;
  dialog: DialogState | null;
}

export const useOverlays = create<Store>()(() => ({ menu: null, dialog: null }));

export function openMenu(menu: Omit<MenuState, "returnFocus">) {
  const focused = document.activeElement;
  useOverlays.setState({
    menu: { ...menu, returnFocus: focused instanceof HTMLElement ? focused : null },
  });
}

export function closeMenu() {
  const { menu } = useOverlays.getState();
  useOverlays.setState({ menu: null });
  menu?.returnFocus?.focus({ preventScroll: true });
}

export function openDialog(dialog: DialogState) {
  useOverlays.setState({ dialog });
}

export function closeDialog() {
  useOverlays.setState({ dialog: null });
}
