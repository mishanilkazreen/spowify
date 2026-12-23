import { openUrl } from "@tauri-apps/plugin-opener";

export function clock(ms: number): string {
  const total = Math.max(0, Math.floor(ms / 1000));
  const hours = Math.floor(total / 3600);
  const minutes = Math.floor(total / 60) % 60;
  const seconds = String(total % 60).padStart(2, "0");
  if (hours === 0) return `${minutes}:${seconds}`;
  return `${hours}:${String(minutes).padStart(2, "0")}:${seconds}`;
}

const dayFormat = new Intl.DateTimeFormat(undefined, { dateStyle: "medium" });

export function day(iso: string | null): string {
  return iso ? dayFormat.format(new Date(iso)) : "";
}

export function megabytes(bytes: number): string {
  return `${(bytes / 1_048_576).toFixed(1)} MB`;
}

export function openInSpotify(type: "track" | "album" | "artist" | "playlist", id: string) {
  return openUrl(`https://open.spotify.com/${type}/${id}`);
}
