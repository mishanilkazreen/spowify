import { create } from "zustand";
import { isPinned, routeKey, type Route } from "../lib/routes";
import { forgetScroll } from "../hooks/useScrollMemory";
import { release } from "./cache";

const HISTORY_LIMIT = 50;

interface TabsState {
  tabs: Route[];
  activeKey: string;
  // 1 when the new view lies to the right of the old one, -1 when to the left.
  direction: 1 | -1;
  history: Route[];
  cursor: number;
  open: (route: Route) => void;
  close: (key: string) => void;
  move: (key: string, to: number) => void;
  cycle: (step: 1 | -1) => void;
  travel: (step: 1 | -1) => void;
  rename: (key: string, title: string) => void;
}

const home: Route = { kind: "home" };

function show(s: TabsState, route: Route) {
  const key = routeKey(route);
  const known = s.tabs.findIndex((tab) => routeKey(tab) === key);
  const tabs = known === -1 ? [...s.tabs, route] : s.tabs;
  const to = known === -1 ? s.tabs.length : known;
  const from = s.tabs.findIndex((tab) => routeKey(tab) === s.activeKey);
  const direction: 1 | -1 = to < from ? -1 : 1;
  return { tabs, activeKey: key, direction };
}

function visit(s: TabsState, route: Route) {
  if (routeKey(route) === s.activeKey) return s;
  const history = [...s.history.slice(0, s.cursor + 1), route].slice(-HISTORY_LIMIT);
  return { ...show(s, route), history, cursor: history.length - 1 };
}

// Drops a closed tab from history, merging the repeats that leaves side by side.
function forget(history: Route[], cursor: number, closed: string) {
  const kept: Route[] = [];
  let position = 0;
  history.forEach((route, i) => {
    const key = routeKey(route);
    const last = kept[kept.length - 1];
    if (key !== closed && (!last || routeKey(last) !== key)) kept.push(route);
    if (i <= cursor) position = Math.max(0, kept.length - 1);
  });
  return { history: kept, cursor: position };
}

const initial = {
  tabs: [home, { kind: "search" }] as Route[],
  activeKey: "home",
  direction: 1 as const,
  history: [home],
  cursor: 0,
};

export const useTabs = create<TabsState>()((set, get) => ({
  ...initial,

  open: (route) => set((s) => visit(s, route)),

  close: (key) => {
    const { tabs, activeKey } = get();
    const index = tabs.findIndex((tab) => routeKey(tab) === key);
    if (index === -1 || isPinned(tabs[index])) return;
    const rest = tabs.filter((_, i) => i !== index);
    set({ tabs: rest });
    if (key === activeKey) get().open(rest[Math.min(index, rest.length - 1)]);
    set((s) => forget(s.history, s.cursor, key));
    // The library and Home also show the whole lists, so only a tab's own data goes.
    if (key.includes(":") || key === "settings") release(key);
    forgetScroll(key);
  },

  move: (key, to) =>
    set((s) => {
      const from = s.tabs.findIndex((tab) => routeKey(tab) === key);
      // Home and Search keep the first two places.
      const target = Math.max(2, Math.min(to, s.tabs.length - 1));
      if (from < 2 || from === target) return s;
      const tabs = [...s.tabs];
      tabs.splice(target, 0, ...tabs.splice(from, 1));
      return { tabs };
    }),

  cycle: (step) => {
    const { tabs, activeKey, open } = get();
    const index = tabs.findIndex((tab) => routeKey(tab) === activeKey);
    open(tabs[(index + step + tabs.length) % tabs.length]);
  },

  travel: (step) =>
    set((s) => {
      const route = s.history[s.cursor + step];
      if (!route) return s;
      return { ...show(s, route), direction: step, cursor: s.cursor + step };
    }),

  rename: (key, title) =>
    set((s) => ({
      tabs: s.tabs.map((tab) => (routeKey(tab) === key && "id" in tab ? { ...tab, title } : tab)),
    })),
}));

export function resetTabs() {
  useTabs.setState(initial);
}

export function openRoute(route: Route) {
  useTabs.getState().open(route);
}
