import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import type { AppError, Commands, Events } from "./contract";

export function call<K extends keyof Commands>(
  command: K,
  ...args: Commands[K]["args"] extends void ? [] : [Commands[K]["args"]]
): Promise<Commands[K]["result"]> {
  return invoke(command, args[0] as Record<string, unknown> | undefined);
}

export function on<K extends keyof Events>(
  event: K,
  handler: (payload: Events[K]) => void,
): Promise<UnlistenFn> {
  return listen<Events[K]>(event, ({ payload }) => handler(payload));
}

export function isAppError(error: unknown): error is AppError {
  return typeof error === "object" && error !== null && "kind" in error;
}
