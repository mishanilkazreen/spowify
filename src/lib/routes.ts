export type Route =
  | { kind: "home" | "search" | "liked" | "albums" | "artists" | "playlists" | "settings" | "setup" }
  | { kind: "album" | "artist" | "playlist"; id: string; title: string };

export function routeKey(route: Route): string {
  return "id" in route ? `${route.kind}:${route.id}` : route.kind;
}

const titles = {
  home: "Home",
  search: "Search",
  liked: "Liked tracks",
  albums: "Albums",
  artists: "Artists",
  playlists: "Playlists",
  settings: "Settings",
  setup: "Setup",
};

export function routeTitle(route: Route): string {
  return "id" in route ? route.title : titles[route.kind];
}

export function isPinned(route: Route): boolean {
  return route.kind === "home" || route.kind === "search";
}
