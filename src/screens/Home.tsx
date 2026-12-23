import { ScrollPage } from "../components/Page";
import { Shelf } from "../components/Shelf";
import { Empty, Resource } from "../components/States";
import { TrackTable } from "../components/TrackTable";
import { useResource } from "../hooks/useResource";
import { call } from "../lib/api";
import type { Card, HomeFeed, Page, Track, TrackRow } from "../lib/contract";
import { fetchAlbums, fetchArtists, fetchLiked, fetchPlaylists } from "../lib/pages";
import type { Route } from "../lib/routes";
import type { Entry } from "../stores/cache";
import { JumpBackIn } from "./home/JumpBackIn";

const SHELF = 20;
const MAX_AGE_MS = 5 * 60_000;
const fetchHome = () => call("get_home");

interface ShelfSectionProps<T> {
  title: string;
  source: Entry<T> & { reload: () => void };
  pick: (data: T) => Card[];
  all: { label: string; route: Route };
}

// Loads, fails and empties on its own, so one source never blanks the page.
function ShelfSection<T>({ title, source, pick, all }: ShelfSectionProps<T>) {
  if (source.data !== undefined) {
    const cards = pick(source.data).slice(0, SHELF);
    return cards.length > 0 ? <Shelf title={title} cards={cards} all={all} /> : null;
  }
  return (
    <section aria-label={title}>
      <h2>{title}</h2>
      <Resource {...source}>{() => null}</Resource>
    </section>
  );
}

function TrackShelf({ title, tracks }: { title: string; tracks: Track[] }) {
  if (tracks.length === 0) return null;
  return (
    <section>
      <h2>{title}</h2>
      <TrackTable label={title} tracks={tracks.slice(0, SHELF)} source={{ type: "tracks" }} />
    </section>
  );
}

export default function Home() {
  const home = useResource<HomeFeed>("home", fetchHome, MAX_AGE_MS);
  const liked = useResource<Page<TrackRow>>("liked", fetchLiked);
  const playlists = useResource<Page<Card>>("playlists", fetchPlaylists);
  const albums = useResource<Page<Card>>("albums", fetchAlbums);
  const artists = useResource<Card[]>("artists", fetchArtists);

  const nothing =
    home.data?.recentTracks.length === 0 &&
    home.data.topTracks.length === 0 &&
    playlists.data?.items.length === 0 &&
    albums.data?.items.length === 0 &&
    artists.data?.length === 0;

  return (
    <ScrollPage memoryKey="home">
      <h1 className="visually-hidden">Home</h1>
      {nothing && (
        <Empty title="Nothing here yet">
          <p>Play or save some music and it will show up here.</p>
        </Empty>
      )}
      <JumpBackIn
        liked={liked.data}
        recent={home.data?.recentTracks}
        playlists={playlists.data}
      />
      <ShelfSection
        title="Your playlists"
        source={playlists}
        pick={(page) => page.items}
        all={{ label: "All playlists", route: { kind: "playlists" } }}
      />
      <ShelfSection
        title="Saved albums"
        source={albums}
        pick={(page) => page.items}
        all={{ label: "All albums", route: { kind: "albums" } }}
      />
      <ShelfSection
        title="Artists you play most"
        source={home}
        pick={(feed) => feed.topArtists}
        all={{ label: "Followed artists", route: { kind: "artists" } }}
      />
      {/* A failed feed is already reported by the artists section above. */}
      {home.data && (
        <div className="shelf-columns">
          <TrackShelf title="Recently played" tracks={home.data.recentTracks} />
          <TrackShelf title="Top tracks" tracks={home.data.topTracks} />
        </div>
      )}
    </ScrollPage>
  );
}
