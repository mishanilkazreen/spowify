import { useEffect } from "react";
import { useShallow } from "zustand/react/shallow";
import { togglePlayback } from "../hooks/useShortcuts";
import { attempt } from "../lib/actions";
import { call } from "../lib/api";
import type { RepeatMode, SoloistStatus } from "../lib/contract";
import { usePlayer } from "../stores/player";
import { checkSaved, toggleSaved, useSaved } from "../stores/saved";
import { useSetup } from "../stores/setup";
import { openRoute } from "../stores/tabs";
import { useUi } from "../stores/ui";
import { Cover } from "./Cover";
import { IconButton } from "./IconButton";
import { SeekBar } from "./SeekBar";
import { Explicit } from "./TrackRowView";
import { VolumeControl } from "./VolumeControl";

const nextRepeat: Record<RepeatMode, RepeatMode> = {
  off: "context",
  context: "track",
  track: "off",
};

const repeatLabel: Record<RepeatMode, string> = {
  off: "Repeat is off",
  context: "Repeating the list",
  track: "Repeating this track",
};

function NowPlaying() {
  const track = usePlayer((s) => s.player?.track);
  const saved = useSaved((s) => (track ? s.saved[track.uri] : false));
  useEffect(() => {
    if (track) checkSaved(track.uri);
  }, [track]);

  if (!track) return <div className="now muted">Nothing playing</div>;
  const artist = track.artists[0];
  const artists = track.artists.map((a) => a.name).join(", ");
  const showDetails = () => useUi.getState().togglePanel("now");

  return (
    <div className="now">
      <button
        type="button"
        className="cover-button"
        tabIndex={-1}
        aria-hidden="true"
        onClick={showDetails}
      >
        <Cover url={track.imageUrl} size="dock" />
      </button>
      <div className="names">
        <button
          type="button"
          className="link name truncate"
          title={`${track.name}. Show now playing`}
          onClick={showDetails}
        >
          {track.name}
        </button>
        <span className="sub">
          {track.explicit && <Explicit />}
          <button
            type="button"
            className="link truncate"
            title={artists}
            disabled={!artist?.id}
            onClick={() =>
              artist?.id && openRoute({ kind: "artist", id: artist.id, title: artist.name })
            }
          >
            {artists}
          </button>
        </span>
      </div>
      <IconButton
        icon="saved"
        label={saved ? "Remove from library" : "Save to library"}
        aria-pressed={saved === true}
        onClick={() => toggleSaved(track.uri)}
      />
    </div>
  );
}

function Transport() {
  const { playing, shuffle, repeat } = usePlayer(
    useShallow((s) => ({
      playing: s.player?.status === "playing",
      shuffle: s.player?.shuffle ?? false,
      repeat: s.player?.repeat ?? "off",
    })),
  );
  return (
    <div className="transport">
      <div className="buttons">
        <IconButton
          icon="shuffle"
          label="Shuffle"
          aria-pressed={shuffle}
          onClick={() => attempt(call("set_shuffle", { enabled: !shuffle }))}
        />
        <IconButton icon="previous" label="Previous" onClick={() => attempt(call("skip_previous"))} />
        <IconButton
          icon={playing ? "pause" : "play"}
          label={playing ? "Pause" : "Play"}
          className="play-button"
          onClick={togglePlayback}
        />
        <IconButton icon="next" label="Next" onClick={() => attempt(call("skip_next"))} />
        <IconButton
          icon="repeat"
          label={repeatLabel[repeat]}
          className={repeat === "track" ? "repeat-one" : ""}
          aria-pressed={repeat !== "off"}
          onClick={() => attempt(call("set_repeat", { mode: nextRepeat[repeat] }))}
        />
      </div>
      <SeekBar />
    </div>
  );
}

function PanelButtons() {
  const panel = useUi((s) => s.panel);
  const togglePanel = useUi((s) => s.togglePanel);
  return (
    <>
      <IconButton
        icon="queue"
        label="Queue"
        aria-expanded={panel === "queue"}
        onClick={() => togglePanel("queue")}
      />
      <IconButton
        icon="devices"
        label="Devices"
        aria-expanded={panel === "devices"}
        onClick={() => togglePanel("devices")}
      />
    </>
  );
}

function unready(soloist: SoloistStatus): [message: string, action: string | null] {
  switch (soloist.state) {
    case "notInstalled":
      return ["Install the player to hear music here.", "Set up playback"];
    case "installing":
      return ["Installing the player.", "Show progress"];
    case "needsKey":
      return ["The player needs your Soloist key.", "Add key"];
    case "starting":
      return ["Starting the player.", null];
    case "needsPairing":
      return [`Pick ${soloist.deviceName} in a Spotify app to pair.`, "Show steps"];
    case "expired":
      return ["This player build has expired.", "Reinstall"];
    case "failed":
      return ["The player stopped working.", "Fix it"];
    case "ready":
      return ["", null];
  }
}

export function Dock() {
  const soloist = useSetup((s) => s.status?.soloist);

  if (soloist && soloist.state !== "ready") {
    const [message, action] = unready(soloist);
    return (
      <section className="dock unready" aria-label="Player">
        <p>{message}</p>
        {action && (
          <button type="button" className="button" onClick={() => openRoute({ kind: "setup" })}>
            {action}
          </button>
        )}
      </section>
    );
  }

  return (
    <section className="dock" aria-label="Player">
      <NowPlaying />
      <Transport />
      <div className="extras">
        <VolumeControl />
        <PanelButtons />
      </div>
    </section>
  );
}
