import type { PageLens } from "../stores/cache";
import { call } from "./api";
import type { Card, Page, TrackRow } from "./contract";

const whole = <T>(fetch: (offset: number) => Promise<Page<T>>): PageLens<Page<T>, T> => ({
  get: (page) => page,
  set: (_, page) => page,
  fetch,
});

export const playlistPages = whole<Card>((offset) => call("get_playlists", { offset }));
export const albumPages = whole<Card>((offset) => call("get_saved_albums", { offset }));
export const likedPages = whole<TrackRow>((offset) => call("get_saved_tracks", { offset }));

export const fetchArtists = () => call("get_followed_artists");
export const fetchPlaylists = () => playlistPages.fetch(0);
export const fetchAlbums = () => albumPages.fetch(0);
export const fetchLiked = () => likedPages.fetch(0);
