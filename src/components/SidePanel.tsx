import { useState } from "react";
import { usePresence } from "../hooks/usePresence";
import { useUi } from "../stores/ui";
import { DevicesPanel } from "./DevicesPanel";
import { IconButton } from "./IconButton";
import { QueuePanel } from "./QueuePanel";

export function SidePanel() {
  const panel = useUi((s) => s.panel);
  const { ref, mounted } = usePresence(panel !== null, { x: 328 });
  // The last panel shown stays visible while it slides out.
  const [shown, setShown] = useState(panel);
  if (panel && panel !== shown) setShown(panel);
  if (!mounted) return null;

  const { closePanel, togglePanel } = useUi.getState();
  const title = shown === "devices" ? "Devices" : "Queue";

  return (
    <aside
      ref={ref}
      className="side-panel"
      aria-label={title}
      onKeyDown={(event) => event.key === "Escape" && closePanel()}
    >
      <header>
        {(["queue", "devices"] as const).map((name) => (
          <button
            type="button"
            key={name}
            className="segment"
            aria-pressed={shown === name}
            onClick={() => shown !== name && togglePanel(name)}
          >
            {name === "queue" ? "Queue" : "Devices"}
          </button>
        ))}
        <IconButton icon="close" label="Close panel" onClick={closePanel} />
      </header>
      <div className="panel-body">{shown === "devices" ? <DevicesPanel /> : <QueuePanel />}</div>
    </aside>
  );
}
