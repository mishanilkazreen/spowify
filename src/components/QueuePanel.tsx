import type { QueueEntry } from "../lib/contract";
import { usePlayer } from "../stores/player";
import { Cover } from "./Cover";
import { IconButton } from "./IconButton";
import { Empty } from "./States";
import { openTrackMenu } from "./trackMenu";
import { Explicit } from "./TrackRowView";

const sources = { context: "", queue: "Queued by you", autoplay: "Autoplay" };

function Entries({ title, entries }: { title: string; entries: QueueEntry[] }) {
  if (entries.length === 0) return null;
  const tracks = entries.map((entry) => entry.track);
  return (
    <section>
      <h3>{title}</h3>
      <ul className="queue">
        {entries.map(({ track, source }, index) => (
          <li key={`${index}:${track.uri}`}>
            <Cover url={track.imageUrl} />
            <span className="names">
              <span className="name truncate" title={track.name}>
                {track.name}
              </span>
              <span className="sub">
                {track.explicit && <Explicit />}
                <span className="truncate">
                  {track.artists.map((artist) => artist.name).join(", ")}
                </span>
              </span>
              {sources[source] && <span className="origin">{sources[source]}</span>}
            </span>
            <IconButton
              icon="more"
              label={`More actions for ${track.name}`}
              onClick={(event) => {
                const box = event.currentTarget.getBoundingClientRect();
                openTrackMenu({
                  track,
                  tracks,
                  index,
                  source: { type: "tracks" },
                  x: box.right - 200,
                  y: box.bottom,
                });
              }}
            />
          </li>
        ))}
      </ul>
    </section>
  );
}

export function QueuePanel() {
  const queue = usePlayer((s) => s.queue);
  if (!queue || queue.previous.length + queue.upcoming.length === 0) {
    return (
      <Empty title="The queue is empty">
        <p>Play something, or add tracks from their menu.</p>
      </Empty>
    );
  }
  return (
    <>
      <Entries title="Up next" entries={queue.upcoming} />
      <Entries title="Played" entries={queue.previous} />
    </>
  );
}
