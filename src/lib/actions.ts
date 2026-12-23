import { useToasts } from "../stores/toasts";
import { call } from "./api";
import type { PlayRequest } from "./contract";
import { errorText } from "./errors";

/** Runs a command the user asked for, reporting failure in a toast. Resolves to whether it worked. */
export async function attempt(work: Promise<unknown>, done?: string): Promise<boolean> {
  try {
    await work;
    if (done) useToasts.getState().push(done);
    return true;
  } catch (error) {
    useToasts.getState().push(errorText(error), "error");
    return false;
  }
}

export function play(request: PlayRequest) {
  return attempt(call("play", { request }));
}
