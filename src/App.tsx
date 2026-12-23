import { lazy, Suspense, useEffect, useState } from "react";
import { Shell } from "./components/Shell";
import { ErrorState, Loading } from "./components/States";
import { Toasts } from "./components/Toasts";
import type { SetupStatus } from "./lib/contract";
import { refreshSetup, useSetup, watchSetup } from "./stores/setup";
import { useUi } from "./stores/ui";

const Setup = lazy(() => import("./screens/setup/Setup"));

function needsSetup({ hasClientId, signedIn, soloist }: SetupStatus, skipped: boolean) {
  if (!hasClientId || !signedIn) return true;
  const waiting = ["notInstalled", "installing", "needsKey", "needsPairing"];
  return !skipped && waiting.includes(soloist.state);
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
  const theme = useUi((s) => s.theme);
  useEffect(watchSetup, []);
  useEffect(() => {
    if (theme === "system") delete document.documentElement.dataset.theme;
    else document.documentElement.dataset.theme = theme;
  }, [theme]);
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
