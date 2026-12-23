//! Remembers which songs, albums and artists are saved, and which songs are in playlists. Spotify
//! can't list the playlists a song is in, so the app only remembers the ones it has seen.

use std::collections::{HashMap, HashSet};

use crate::links;

#[derive(Default)]
pub struct SavedSongs {
    /// URIs of songs, albums and artists. `None` means the request hasn't been answered yet.
    liked: HashMap<String, Option<bool>>,
    /// Pairs of a playlist id and a song URI.
    placed: HashSet<(String, String)>,
}

impl SavedSongs {
    /// Returns whether something is saved or followed, or `None` if unknown.
    pub fn is_liked(&self, uri: &str) -> Option<bool> {
        self.liked.get(uri).copied().flatten()
    }

    /// Returns the URIs that haven't been checked yet and marks them as requested.
    pub fn take_unknown<'a>(&mut self, uris: impl Iterator<Item = &'a str>) -> Vec<String> {
        let mut unknown = Vec::new();
        for uri in uris {
            if links::can_be_saved(uri) && !self.liked.contains_key(uri) {
                self.liked.insert(uri.to_owned(), None);
                unknown.push(uri.to_owned());
            }
        }
        unknown
    }

    pub fn set_liked(&mut self, uri: String, liked: bool) {
        self.liked.insert(uri, Some(liked));
    }

    /// Allows songs to be checked again after a failed request.
    pub fn forget_unanswered(&mut self, uris: &[String]) {
        for uri in uris {
            if self.liked.get(uri) == Some(&None) {
                self.liked.remove(uri);
            }
        }
    }

    pub fn is_in_playlist(&self, playlist: &str, uri: &str) -> bool {
        // A set of `String` pairs can only be searched with owned strings.
        self.placed.contains(&(playlist.to_owned(), uri.to_owned()))
    }

    pub fn set_in_playlist(&mut self, playlist: &str, uri: &str, inside: bool) {
        let place = (playlist.to_owned(), uri.to_owned());
        if inside {
            self.placed.insert(place);
        } else {
            self.placed.remove(&place);
        }
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn asks_about_each_song_once() {
        let mut saved = SavedSongs::default();
        let uris = [
            "spotify:track:a",
            "spotify:local:x:y:z:1",
            "spotify:track:a",
        ];

        assert_eq!(saved.take_unknown(uris.into_iter()), ["spotify:track:a"]);
        assert!(saved.take_unknown(uris.into_iter()).is_empty());
        assert_eq!(saved.is_liked("spotify:track:a"), None);

        saved.forget_unanswered(&["spotify:track:a".into()]);
        assert_eq!(saved.take_unknown(uris.into_iter()).len(), 1);

        saved.set_liked("spotify:track:a".into(), true);
        saved.forget_unanswered(&["spotify:track:a".into()]);
        assert_eq!(saved.is_liked("spotify:track:a"), Some(true));
    }

    #[test]
    fn remembers_the_playlists_a_song_was_put_in() {
        let mut saved = SavedSongs::default();
        saved.set_in_playlist("p1", "spotify:track:a", true);

        assert!(saved.is_in_playlist("p1", "spotify:track:a"));
        assert!(!saved.is_in_playlist("p2", "spotify:track:a"));
        saved.set_in_playlist("p1", "spotify:track:a", false);
        assert!(!saved.is_in_playlist("p1", "spotify:track:a"));
    }
}
