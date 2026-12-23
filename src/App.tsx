import { lazy, Suspense, useEffect, useState } from "react";
import { Dialogs } from "./components/Dialogs";
import { Dock } from "./components/Dock";
import { Drawer } from "./components/Drawer";
import { MenuHost } from "./components/MenuHost";
import { Rail } from "./components/Rail";
import { SidePanel } from "./components/SidePanel";
import { ErrorState, Loading } from "./components/States";
import { TabStrip } from "./components/TabStrip";
import { Toasts } from "./components/Toasts";
import { ViewHost } from "./components/ViewHost";
import { useShortcuts } from "./hooks/useShortcuts";
import type { SetupStatus } from "./lib/contract";
import { watchPlayer } from "./stores/player";
import { refreshSetup, useSetup, watchSetup } from "./stores/setup";
import { useUi } from "./stores/ui";

const Setup = lazy(() => import("./screens/setup/Setup"));

function needsSetup({ hasClientId, signedIn, soloist }: SetupStatus, skipped: boolean) {
  if (!hasClientId || !signedIn) return true;
  const waiting = ["notInstalled", "installing", "needsKey", "needsPairing"];
  return !skipped && waiting.includes(soloist.state);
}

function Shell() {
  useShortcuts();
  const panelOpen = useUi((s) => s.panel !== null);
  useEffect(watchPlayer, []);

  return (
    <div className={panelOpen ? "shell panel-open" : "shell"}>
      <Rail />
      <div className="workspace">
        <TabStrip />
        <ViewHost />
        <Drawer />
        <SidePanel />
        <Dock />
      </div>
      <MenuHost />
      <Dialogs />
    </div>
  );
}

function Gate() {
  const status = useSetup((s) => s.status);
  const error = useSetup((s) => s.error);
  const skipped = useSetup((s) => s.skipped);
  const [onboarding, setOnboarding] = useState(false);

  // Stays on setup through passing states such as "starting" until playback is ready or skipped.
  if (status) {
    const needed = needsSetup(status, skipped);
    const finished = status.signedIn && (skipped || status.soloist.state === "ready");
    if (needed && !onboarding) setOnboarding(true);
    else if (finished && onboarding) setOnboarding(false);
  }

  if (!status) {
    return error ? <ErrorState error={error} retry={refreshSetup} /> : <Loading />;
  }
  if (!onboarding) return <Shell />;
  return (
    <Suspense fallback={<Loading />}>
      <Setup />
    </Suspense>
  );
}

export function App() {
  const reduceMotion = useUi((s) => s.reduceMotion);
  useEffect(watchSetup, []);
  useEffect(() => {
    document.documentElement.toggleAttribute("data-still", reduceMotion);
  }, [reduceMotion]);

  return (
    <>
      <Gate />
      <Toasts />
    </>
  );
}
