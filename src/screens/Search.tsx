import { useCallback, useEffect, useRef, useState } from "react";
import { CardGrid } from "../components/Cards";
import { Icon } from "../components/icons";
import { ScrollPage } from "../components/Page";
import { Empty, Resource } from "../components/States";
import { TrackTable } from "../components/TrackTable";
import { useResource } from "../hooks/useResource";
import { call } from "../lib/api";
import type { SearchResults } from "../lib/contract";
import { useUi } from "../stores/ui";

const SHELF = 20;
const DEBOUNCE_MS = 300;

// Remembered across mounts so that only a new request moves focus to the box.
let handledFocus = 0;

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
                    <CardGrid cards={cards.slice(0, SHELF)} row />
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
  const focus = useUi((s) => s.searchFocus);
  const input = useRef<HTMLInputElement>(null);
  const settled = useDebounced(query.trim());

  useEffect(() => {
    if (focus === handledFocus) return;
    handledFocus = focus;
    input.current?.select();
  }, [focus]);

  return (
    <ScrollPage memoryKey="search">
      <h1 className="visually-hidden">Search</h1>
      <label className="search-box">
        <Icon name="search" />
        <input
          ref={input}
          type="search"
          aria-label="Search Spotify"
          placeholder="Track, album, artist or playlist"
          value={query}
          onChange={(event) => useUi.getState().setSearchQuery(event.target.value)}
          onKeyDown={(event) => event.key === "Escape" && event.currentTarget.blur()}
        />
      </label>
      {settled ? (
        <Results query={settled} />
      ) : (
        <Empty title="Find something to play">
          <p>Ctrl+K brings you back here from anywhere.</p>
        </Empty>
      )}
    </ScrollPage>
  );
}
