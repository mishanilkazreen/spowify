import { useRef, useState, type KeyboardEvent } from "react";
import { usePresence } from "../hooks/usePresence";
import { duration, gsap, seconds, useGSAP } from "../lib/motion";
import { pixels } from "../lib/tokens";
import { useUi, type Panel } from "../stores/ui";
import { DevicesPanel } from "./DevicesPanel";
import { IconButton } from "./IconButton";
import { NowPanel } from "./NowPanel";
import { QueuePanel } from "./QueuePanel";

const panels: [Panel, string][] = [
  ["now", "Now playing"],
  ["queue", "Queue"],
  ["devices", "Devices"],
];

const order = (panel: Panel) => panels.findIndex(([name]) => name === panel);

function Body({ panel, direction }: { panel: Panel; direction: number }) {
  const ref = useRef<HTMLDivElement>(null);

  useGSAP(() => {
    if (!direction) return;
    // A slide only, because the panel holds cover art.
    gsap.from(ref.current, {
      x: direction * pixels("--motion-shift"),
      duration: seconds(duration.base),
      ease: "power2.out",
      clearProps: "transform",
    });
  });

  return (
    <div ref={ref} className="panel-body" role="tabpanel" aria-label={panels[order(panel)][1]}>
      {panel === "now" && <NowPanel />}
      {panel === "queue" && <QueuePanel />}
      {panel === "devices" && <DevicesPanel />}
    </div>
  );
}

export function SidePanel() {
  const panel = useUi((s) => s.panel);
  const { ref, mounted } = usePresence(panel !== null, { xPercent: 100 });
  // The last panel shown stays visible while it slides out.
  const [shown, setShown] = useState<{ panel: Panel | null; direction: number }>({
    panel,
    direction: 0,
  });
  if (panel && panel !== shown.panel) {
    const direction = shown.panel ? Math.sign(order(panel) - order(shown.panel)) : 0;
    setShown({ panel, direction });
  }
  if (!mounted || !shown.panel) return null;

  const { closePanel, showPanel } = useUi.getState();

  const onTabKey = (event: KeyboardEvent) => {
    const step = event.key === "ArrowLeft" ? -1 : event.key === "ArrowRight" ? 1 : 0;
    if (!step || event.altKey) return;
    event.preventDefault();
    const next = (order(shown.panel!) + step + panels.length) % panels.length;
    showPanel(panels[next][0]);
    ref.current!.querySelectorAll<HTMLElement>("header [role=tab]")[next].focus();
  };

  return (
    <aside
      ref={ref}
      className="side-panel"
      aria-label="Side panel"
      onKeyDown={(event) => event.key === "Escape" && closePanel()}
    >
      <header role="tablist" aria-label="Side panel">
        {panels.map(([name, label]) => (
          <button
            type="button"
            role="tab"
            key={name}
            className="segment"
            tabIndex={shown.panel === name ? 0 : -1}
            aria-selected={shown.panel === name}
            onClick={() => showPanel(name)}
            onKeyDown={onTabKey}
          >
            {label}
          </button>
        ))}
        <IconButton icon="close" label="Close panel" onClick={closePanel} />
      </header>
      <Body key={shown.panel} panel={shown.panel} direction={shown.direction} />
    </aside>
  );
}
