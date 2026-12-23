import { openRoute, useTabs } from "../stores/tabs";
import { useUi } from "../stores/ui";
import { IconButton } from "./IconButton";

function Mark() {
  return (
    <svg className="mark" width="28" height="28" viewBox="0 0 28 28" aria-label="Undertone">
      <path d="M8 6v8a6 6 0 0 0 12 0V6" fill="none" stroke="var(--amber)" strokeWidth="3" />
      <path d="M11 24h6" stroke="var(--periwinkle)" strokeWidth="2" strokeLinecap="round" />
    </svg>
  );
}

export function Rail() {
  const activeKey = useTabs((s) => s.activeKey);
  const drawerOpen = useUi((s) => s.drawerOpen);
  const current = (key: string) => (activeKey === key ? "page" : undefined);

  return (
    <nav className="rail" aria-label="Main">
      <Mark />
      <IconButton
        icon="library"
        label="Library"
        aria-expanded={drawerOpen}
        onClick={() => useUi.getState().toggleDrawer()}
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
