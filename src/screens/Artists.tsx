import { CardGrid } from "../components/Cards";
import { ScrollPage } from "../components/Page";
import { Empty, Resource } from "../components/States";
import { useResource } from "../hooks/useResource";
import { fetchArtists } from "../lib/pages";
import type { Card } from "../lib/contract";

export default function Artists() {
  const artists = useResource<Card[]>("artists", fetchArtists);
  return (
    <ScrollPage memoryKey="artists">
      <h1>Artists</h1>
      <Resource {...artists}>
        {(cards) =>
          cards.length === 0 ? (
            <Empty title="You don't follow any artists yet" />
          ) : (
            <CardGrid cards={cards} />
          )
        }
      </Resource>
    </ScrollPage>
  );
}
