import { isAppError } from "./api";
import type { AppError, ErrorKind } from "./contract";

const messages: Record<ErrorKind, string> = {
  notSignedIn: "You're signed out. Sign in to carry on.",
  playerUnavailable: "The player isn't ready.",
  forbidden: "Spotify doesn't allow this.",
  notFound: "That couldn't be found.",
  rateLimited: "Spotify asked us to slow down.",
  network: "Couldn't reach Spotify. Check your connection.",
  invalidInput: "That value wasn't accepted.",
  internal: "Something went wrong in the app.",
};

export function toAppError(error: unknown): AppError {
  return isAppError(error) ? error : { kind: "internal", message: "" };
}

export function errorText(error: unknown): string {
  const { kind, message } = toAppError(error);
  // Rust writes its messages for users.
  return message || (messages[kind] ?? messages.internal);
}
