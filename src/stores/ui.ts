import { create } from "zustand";

export type Panel = "now" | "queue" | "devices";
export type Theme = "system" | "light" | "dark";
export type LibraryKind = "playlists" | "albums" | "artists";

// Only interface preferences are stored. Nothing from Spotify goes here.
const KEY = "undertone.preferences";

const defaults = {
  reduceMotion: false,
  theme: "system" as Theme,
  libraryPinned: true,
  libraryCollapsed: false,
  // Null until the user resizes, so the token decides.
  libraryWidth: null as number | null,
  libraryKind: "playlists" as LibraryKind,
};

export type Preferences = typeof defaults;

function stored(): Preferences {
  try {
    return { ...defaults, ...JSON.parse(localStorage.getItem(KEY) ?? "{}") };
  } catch {
    return defaults;
  }
}

interface UiState extends Preferences {
  drawerOpen: boolean;
  panel: Panel | null;
  searchQuery: string;
  searchFocus: number;
  prefer: (changes: Partial<Preferences>) => void;
  toggleDrawer: (open?: boolean) => void;
  togglePanel: (panel: Panel) => void;
  showPanel: (panel: Panel) => void;
  closePanel: () => void;
  setSearchQuery: (query: string) => void;
  focusSearch: () => void;
}

export const useUi = create<UiState>()((set, get) => ({
  ...stored(),
  drawerOpen: false,
  panel: null,
  searchQuery: "",
  searchFocus: 0,
  prefer: (changes) => {
    set(changes);
    const state = get();
    const saved = Object.keys(defaults).map((key) => [key, state[key as keyof Preferences]]);
    localStorage.setItem(KEY, JSON.stringify(Object.fromEntries(saved)));
  },
  toggleDrawer: (open) => set((s) => ({ drawerOpen: open ?? !s.drawerOpen })),
  togglePanel: (panel) => set((s) => ({ panel: s.panel === panel ? null : panel })),
  showPanel: (panel) => set({ panel }),
  closePanel: () => set({ panel: null }),
  setSearchQuery: (searchQuery) => set({ searchQuery }),
  focusSearch: () => set((s) => ({ searchFocus: s.searchFocus + 1 })),
}));
