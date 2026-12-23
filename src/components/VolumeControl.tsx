import { useEffect, useRef } from "react";
import { attempt } from "../lib/actions";
import { call } from "../lib/api";
import { usePlayer } from "../stores/player";
import { Icon } from "./icons";
import { Slider, type SliderHandle } from "./Slider";

const THROTTLE_MS = 150;

export function VolumeControl() {
  const volume = usePlayer((s) => s.player?.volume ?? 0);
  const slider = useRef<SliderHandle>(null);
  const sentAt = useRef(0);

  useEffect(() => {
    slider.current?.show(volume / 100);
  }, [volume]);

  const send = (fraction: number) => {
    sentAt.current = Date.now();
    attempt(call("set_volume", { volume: Math.round(fraction * 100) }));
  };

  return (
    <div className="volume">
      <Icon name="volume" />
      <Slider
        ref={slider}
        label="Volume"
        keyStep={() => 0.05}
        text={(fraction) => `${Math.round(fraction * 100)}%`}
        onScrub={(fraction) => {
          if (Date.now() - sentAt.current >= THROTTLE_MS) send(fraction);
        }}
        onCommit={send}
      />
    </div>
  );
}
