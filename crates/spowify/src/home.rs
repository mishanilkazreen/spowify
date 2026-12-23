//! Picks what Home shows from the listening history and the user's playlists.

use std::collections::HashSet;
use std::rc::Rc;

use spowify_core::model::ImageSize;
use spowify_core::spotify::{Card, CardKind, HeardTrack, PlayRequest};

const TILES: usize = 6;
pub const HEARD_LATELY: usize = 6;

/// The album or playlist shown in the "Carry on" card, and how to play it.
#[derive(Debug, Clone, PartialEq)]
pub struct CarryOn {
    pub kind: CardKind,
    pub title: String,
    pub detail: String,
    /// The last song played from it. Spotify doesn't say how much of the song was played.
    pub last_song: String,
    pub image_url: Option<String>,
    pub image_sizes: Vec<ImageSize>,
    pub request: PlayRequest,
}

/// Finds the most recent album or playlist that isn't playing now.
pub fn carry_on(
    history: &[Rc<HeardTrack>],
    playlists: &[Rc<Card>],
    playing: Option<&str>,
) -> Option<CarryOn> {
    history
        .iter()
        .filter(|heard| playing.is_none() || heard.context_uri.as_deref() != playing)
        .find_map(|heard| {
            let track = &heard.track;
            let resume = |uri: &str| PlayRequest::Context {
                uri: uri.to_owned(),
                offset_uri: Some(track.uri.clone()),
            };
            let from = heard.context_uri.as_deref();
            if let Some(card) = playlists
                .iter()
                .find(|card| Some(card.uri.as_str()) == from)
            {
                return Some(CarryOn {
                    kind: CardKind::Playlist,
                    title: card.name.clone(),
                    detail: "Playlist".into(),
                    last_song: track.name.clone(),
                    image_url: card.image_url.clone(),
                    image_sizes: card.image_sizes.clone(),
                    request: resume(&card.uri),
                });
            }
            let album = track.album.as_ref()?;
            let uri = album.uri.as_deref()?;
            if Some(uri) == playing {
                return None;
            }
            Some(CarryOn {
                kind: CardKind::Album,
                title: album.name.clone(),
                detail: track.artists.first()?.name.clone(),
                last_song: track.name.clone(),
                image_url: track.image_url.clone(),
                image_sizes: track.image_sizes.clone(),
                request: resume(uri),
            })
        })
}

/// Picks recently played playlists, then fills up with others from the library.
pub fn tiles(history: &[Rc<HeardTrack>], playlists: &[Rc<Card>]) -> Vec<Rc<Card>> {
    let mut seen = HashSet::new();
    history
        .iter()
        .filter_map(|heard| {
            let uri = heard.context_uri.as_deref()?;
            playlists.iter().find(|card| card.uri == uri)
        })
        .chain(playlists)
        .filter(|card| seen.insert(card.uri.as_str()))
        .take(TILES)
        .cloned()
        .collect()
}

/// Returns the most recent songs without repeats.
pub fn heard_lately(history: &[Rc<HeardTrack>]) -> Vec<Rc<HeardTrack>> {
    let mut seen = HashSet::new();
    history
        .iter()
        .filter(|heard| seen.insert(heard.track.uri.as_str()))
        .take(HEARD_LATELY)
        .cloned()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mock::{playlist, track_row};

    fn heard(n: u32, context_uri: Option<&str>) -> Rc<HeardTrack> {
        Rc::new(HeardTrack {
            track: track_row(n).track,
            played_at: None,
            context_uri: context_uri.map(Into::into),
        })
    }

    fn playlists(count: u32) -> Vec<Rc<Card>> {
        (0..count).map(|n| Rc::new(playlist(n))).collect()
    }

    #[test]
    fn carries_on_with_the_last_playlist_from_the_last_song() {
        let playlists = playlists(3);
        let history = [heard(4, Some(&playlists[1].uri)), heard(5, None)];

        let found = carry_on(&history, &playlists, None).expect("something");

        assert_eq!(found.title, playlists[1].name);
        assert_eq!(
            found.request,
            PlayRequest::Context {
                uri: playlists[1].uri.clone(),
                offset_uri: Some(track_row(4).track.uri),
            }
        );
    }

    #[test]
    fn skips_what_is_playing_and_falls_back_to_the_album() {
        let playlists = playlists(3);
        let playing = playlists[1].uri.as_str();
        let history = [
            heard(4, Some(playing)),
            heard(5, Some("spotify:playlist:x")),
        ];

        let found = carry_on(&history, &playlists, Some(playing)).expect("something");

        let track = track_row(5).track;
        assert_eq!(found.title, track.album.expect("album").name);
        assert_eq!(found.last_song, track.name);
        assert_eq!(carry_on(&history[..1], &playlists, Some(playing)), None);
        assert_eq!(carry_on(&[], &playlists, None), None);
    }

    #[test]
    fn tiles_start_with_playlists_heard_lately() {
        let playlists = playlists(9);
        let from = |n: usize| heard(0, Some(&playlists[n].uri));
        let history = [from(7), from(2), from(7), heard(1, None)];

        let shown = tiles(&history, &playlists);

        let ids: Vec<_> = shown.iter().map(|card| card.id.as_str()).collect();
        assert_eq!(ids, ["p7", "p2", "p0", "p1", "p3", "p4"]);
    }

    #[test]
    fn heard_lately_leaves_out_repeats() {
        let history: Vec<_> = [3, 3, 1, 3, 2]
            .into_iter()
            .map(|n| heard(n, None))
            .collect();

        let shown = heard_lately(&history);

        let uris: Vec<_> = shown.iter().map(|heard| heard.track.uri.as_str()).collect();
        assert_eq!(
            uris,
            ["spotify:track:m3", "spotify:track:m1", "spotify:track:m2"]
        );
    }
}
