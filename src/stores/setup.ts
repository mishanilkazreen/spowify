import { create } from "zustand";
import { call, on } from "../lib/api";
import type { AppError, SetupStatus } from "../lib/contract";
import { toAppError } from "../lib/errors";
import { clearCache } from "./cache";
import { useSaved } from "./saved";
import { resetTabs } from "./tabs";
import { useUi } from "./ui";

interface Store {
  status: SetupStatus | null;
  error: AppError | null;
  // True once the user chooses to browse before the player is ready.
  skipped: boolean;
}

export const useSetup = create<Store>()(() => ({ status: null, error: null, skipped: false }));

export async function refreshSetup() {
  try {
    useSetup.setState({ status: await call("get_setup_status"), error: null });
  } catch (error) {
    useSetup.setState({ error: toAppError(error) });
  }
}

export function watchSetup(): () => void {
  const stop = on("setup://status", (status) => useSetup.setState({ status, error: null }));
  stop.then(refreshSetup);
  return () => stop.then((unlisten) => unlisten());
}

export async function signOut() {
  await call("sign_out");
  resetTabs();
  clearCache();
  useUi.setState({ searchQuery: "", panel: null, drawerOpen: false });
  useSaved.setState({ saved: {} });
  useSetup.setState({ skipped: false });
  await refreshSetup();
}
