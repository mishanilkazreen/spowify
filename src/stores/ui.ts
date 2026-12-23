import { create } from "zustand";

export type Panel = "queue" | "devices";

const MOTION_KEY = "undertone.reduceMotion";

interface UiState {
  drawerOpen: boolean;
  panel: Panel | null;
  reduceMotion: boolean;
  searchQuery: string;
  searchFocus: number;
  toggleDrawer: (open?: boolean) => void;
  togglePanel: (panel: Panel) => void;
  closePanel: () => void;
  setReduceMotion: (value: boolean) => void;
  setSearchQuery: (query: string) => void;
  focusSearch: () => void;
}

export const useUi = create<UiState>()((set) => ({
  drawerOpen: false,
  panel: null,
  reduceMotion: localStorage.getItem(MOTION_KEY) === "true",
  searchQuery: "",
  searchFocus: 0,
  toggleDrawer: (open) => set((s) => ({ drawerOpen: open ?? !s.drawerOpen })),
  togglePanel: (panel) => set((s) => ({ panel: s.panel === panel ? null : panel })),
  closePanel: () => set({ panel: null }),
  setReduceMotion: (reduceMotion) => {
    localStorage.setItem(MOTION_KEY, String(reduceMotion));
    set({ reduceMotion });
  },
  setSearchQuery: (searchQuery) => set({ searchQuery }),
  focusSearch: () => set((s) => ({ searchFocus: s.searchFocus + 1 })),
}));
