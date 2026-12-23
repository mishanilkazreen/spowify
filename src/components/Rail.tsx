import { useWide } from "../hooks/useWide";
import { openRoute, useTabs } from "../stores/tabs";
import { useUi } from "../stores/ui";
import { IconButton } from "./IconButton";

function Mark() {
  return (
    <svg className="mark" viewBox="0 0 28 28" aria-label="Undertone">
      <path className="mark-line" d="M8 6v8a6 6 0 0 0 12 0V6" fill="none" strokeWidth="3" />
      <path className="mark-base" d="M11 24h6" strokeWidth="2" strokeLinecap="round" />
    </svg>
  );
}

export function Rail() {
  const wide = useWide();
  const pinned = useUi((s) => s.libraryPinned) && wide;
  const collapsed = useUi((s) => s.libraryCollapsed);
  const activeKey = useTabs((s) => s.activeKey);
  const drawerOpen = useUi((s) => s.drawerOpen);
  const current = (key: string) => (activeKey === key ? "page" : undefined);

  return (
    <nav className="rail" aria-label="Main">
      <Mark />
      <IconButton
        icon="library"
        label="Library"
        aria-expanded={pinned ? !collapsed : drawerOpen}
        onClick={() => {
          const ui = useUi.getState();
          if (pinned) ui.prefer({ libraryCollapsed: !collapsed });
          else ui.toggleDrawer();
        }}
      />
      {(["home", "search", "liked"] as const).map((kind) => (
        <IconButton
          key={kind}
          icon={kind === "liked" ? "saved" : kind}
          label={kind === "liked" ? "Liked tracks" : kind === "home" ? "Home" : "Search"}
          aria-current={current(kind)}
          onClick={() => {
            openRoute({ kind });
            if (kind === "search") useUi.getState().focusSearch();
          }}
        />
      ))}
      <span className="spacer" />
      <IconButton
        icon="settings"
        label="Settings"
        aria-current={current("settings")}
        onClick={() => openRoute({ kind: "settings" })}
      />
    </nav>
  );
}
