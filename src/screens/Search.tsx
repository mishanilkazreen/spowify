import { useCallback, useEffect, useState } from "react";
import { CardGrid } from "../components/Cards";
import { ScrollPage } from "../components/Page";
import { Empty, Resource } from "../components/States";
import { TrackTable } from "../components/TrackTable";
import { useResource } from "../hooks/useResource";
import { call } from "../lib/api";
import type { SearchResults } from "../lib/contract";
import { useUi } from "../stores/ui";

const SHELF = 20;
const DEBOUNCE_MS = 300;

function useDebounced(value: string): string {
  const [debounced, setDebounced] = useState(value);
  useEffect(() => {
    const timer = setTimeout(() => setDebounced(value), DEBOUNCE_MS);
    return () => clearTimeout(timer);
  }, [value]);
  return debounced;
}

// Results are cached under their own query, so a late reply can't replace a newer one.
function Results({ query }: { query: string }) {
  const fetcher = useCallback(() => call("search", { query }), [query]);
  const results = useResource<SearchResults>(`search:${query}`, fetcher);

  return (
    <Resource {...results}>
      {({ tracks, albums, artists, playlists }) => {
        const shelves = [
          ["Artists", artists],
          ["Albums", albums],
          ["Playlists", playlists],
        ] as const;
        if (tracks.length + albums.length + artists.length + playlists.length === 0) {
          return (
            <Empty title={`No matches for "${query}"`}>
              <p>Check the spelling or try fewer words.</p>
            </Empty>
          );
        }
        return (
          <>
            {tracks.length > 0 && (
              <section>
                <h2>Tracks</h2>
                <TrackTable label="Tracks" tracks={tracks.slice(0, SHELF)} source={{ type: "tracks" }} />
              </section>
            )}
            {shelves.map(
              ([title, cards]) =>
                cards.length > 0 && (
                  <section key={title}>
                    <h2>{title}</h2>
                    <CardGrid cards={cards.slice(0, SHELF)} />
                  </section>
                ),
            )}
          </>
        );
      }}
    </Resource>
  );
}

export default function Search() {
  const query = useUi((s) => s.searchQuery);
  const settled = useDebounced(query.trim());

  return (
    <ScrollPage memoryKey="search">
      <h1 className="visually-hidden">Search</h1>
      {settled ? (
        <Results query={settled} />
      ) : (
        <Empty title="Find something to play">
          <p>Type in the search field above. Ctrl+K takes you there.</p>
        </Empty>
      )}
    </ScrollPage>
  );
}
