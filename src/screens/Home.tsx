import { CardGrid } from "../components/Cards";
import { ScrollPage } from "../components/Page";
import { Empty, Resource } from "../components/States";
import { TrackTable } from "../components/TrackTable";
import { useResource } from "../hooks/useResource";
import { call } from "../lib/api";
import type { HomeFeed, Track } from "../lib/contract";

const SHELF = 20;
const MAX_AGE_MS = 5 * 60_000;
const fetchHome = () => call("get_home");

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
  return (
    <ScrollPage memoryKey="home">
      <h1 className="visually-hidden">Home</h1>
      <Resource {...home}>
        {({ recentTracks, topTracks, topArtists }) =>
          recentTracks.length + topTracks.length + topArtists.length === 0 ? (
            <Empty title="Nothing here yet">
              <p>Play some music and it will show up here.</p>
            </Empty>
          ) : (
            <>
              {topArtists.length > 0 && (
                <section>
                  <h2>Artists you play most</h2>
                  <CardGrid cards={topArtists.slice(0, SHELF)} row />
                </section>
              )}
              <div className="shelf-columns">
                <TrackShelf title="Recently played" tracks={recentTracks} />
                <TrackShelf title="On repeat lately" tracks={topTracks} />
              </div>
            </>
          )
        }
      </Resource>
    </ScrollPage>
  );
}
