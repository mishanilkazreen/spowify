import { lazy, Suspense, useRef, type Ref } from "react";
import { duration, gsap, seconds, useGSAP } from "../lib/motion";
import { routeKey, routeTitle, type Route } from "../lib/routes";
import { pixels } from "../lib/tokens";
import { useTabs } from "../stores/tabs";
import Home from "../screens/Home";
import { Loading } from "./States";

const Search = lazy(() => import("../screens/Search"));
const Liked = lazy(() => import("../screens/Liked"));
const Albums = lazy(() => import("../screens/Albums"));
const Artists = lazy(() => import("../screens/Artists"));
const Playlists = lazy(() => import("../screens/Playlists"));
const Album = lazy(() => import("../screens/Album"));
const Artist = lazy(() => import("../screens/Artist"));
const Playlist = lazy(() => import("../screens/Playlist"));
const Settings = lazy(() => import("../screens/Settings"));
const Setup = lazy(() => import("../screens/setup/Setup"));

const screens = {
  home: Home,
  search: Search,
  liked: Liked,
  albums: Albums,
  artists: Artists,
  playlists: Playlists,
  settings: Settings,
  setup: Setup,
};

function Screen({ route }: { route: Route }) {
  if (route.kind === "album") return <Album id={route.id} />;
  if (route.kind === "artist") return <Artist id={route.id} />;
  if (route.kind === "playlist") return <Playlist id={route.id} />;
  const Component = screens[route.kind as keyof typeof screens];
  return <Component />;
}

function View({ route }: { route: Route }) {
  const ref = useRef<HTMLDivElement>(null);

  useGSAP(() => {
    // A slide only, because the view holds cover art. Its headings fade in from CSS.
    gsap.from(ref.current, {
      x: pixels("--motion-shift") * useTabs.getState().direction,
      duration: seconds(duration.base),
      ease: "power2.out",
      clearProps: "transform",
    });
  });

  return (
    <div ref={ref} id="view" className="view" role="tabpanel" aria-label={routeTitle(route)}>
      <Suspense fallback={<Loading />}>
        <Screen route={route} />
      </Suspense>
    </div>
  );
}

export function ViewHost({ ref }: { ref: Ref<HTMLElement> }) {
  const route = useTabs((s) => s.tabs.find((tab) => routeKey(tab) === s.activeKey)!);
  return (
    <main ref={ref} className="views">
      <View key={routeKey(route)} route={route} />
    </main>
  );
}
