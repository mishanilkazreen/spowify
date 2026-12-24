//! Runs the interface's requests on the tokio runtime and sends back the results.

use std::sync::Arc;

use spowify_core::error::Result;
use spowify_core::lyrics::{Lyrics, Song};
use spowify_core::model::Track;
use spowify_core::spotify::{
    AlbumDetail, ArtistDetail, ArtistFacts, Card, Device, HeardTrack, Page, PlaylistDetail,
    Profile, SearchResults, TrackRow,
};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};

use crate::backend::{Backend, Command};
use crate::covers::{CoverKey, Picture};

/// A list in the user's library.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shelf {
    Playlists,
    Albums,
    Artists,
}

/// Where a page of songs is loaded from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    Liked,
    /// Holds the playlist's id.
    Playlist(String),
    /// Holds the album's id.
    Album(String),
}

pub enum Request {
    Do(Command),
    Profile,
    History,
    /// Loads the number of Liked songs.
    CountLiked,
    Library {
        shelf: Shelf,
        offset: u32,
        epoch: u32,
    },
    Songs {
        source: Source,
        offset: u32,
        epoch: u32,
    },
    /// Loads a playlist's details and its first page of songs.
    Playlist {
        id: String,
        epoch: u32,
    },
    /// Loads an album's details and its first page of songs.
    Album {
        id: String,
        epoch: u32,
    },
    /// Loads an artist's details and their first page of albums.
    Artist {
        id: String,
        epoch: u32,
    },
    /// Loads the playing song's artist for the Now playing panel.
    NowArtist(String),
    /// Loads numbers about the playing song's artist.
    ArtistFacts(String),
    TopArtists,
    /// Loads a page of Liked songs to count them by artist.
    LikedPage {
        offset: u32,
        epoch: u32,
    },
    Lyrics {
        uri: String,
        song: Song,
    },
    ArtistAlbums {
        id: String,
        offset: u32,
        epoch: u32,
    },
    Search {
        text: String,
        epoch: u32,
    },
    CheckSaved(Vec<String>),
    /// Adds a song to a playlist unless it is there, or removes it.
    Place {
        playlist: String,
        uri: String,
        inside: bool,
    },
    /// Adds songs to a new playlist, without checking for duplicates.
    Fill {
        playlist: String,
        uris: Vec<String>,
    },
    CreatePlaylist {
        name: String,
        description: String,
    },
    UpdatePlaylist {
        playlist: String,
        name: String,
        description: String,
    },
    FindSongs {
        text: String,
        epoch: u32,
    },
    Devices,
}

/// The result of [`Request::Place`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Placed {
    Added,
    AlreadyThere,
    Removed,
}

pub enum Event {
    Failed(String),
    SignInEnded(Result<()>),
    Profile(Result<Profile>),
    History(Result<Vec<HeardTrack>>),
    LikedCount(u32),
    Library {
        shelf: Shelf,
        epoch: u32,
        page: Result<Page<Card>>,
    },
    Songs {
        epoch: u32,
        page: Result<Page<TrackRow>>,
    },
    Playlist {
        epoch: u32,
        detail: Result<Box<PlaylistDetail>>,
    },
    Album {
        epoch: u32,
        detail: Result<Box<AlbumDetail>>,
    },
    Artist {
        epoch: u32,
        detail: Result<Box<ArtistDetail>>,
    },
    NowArtist {
        id: String,
        detail: Result<Box<ArtistDetail>>,
    },
    ArtistFacts {
        id: String,
        facts: Result<ArtistFacts>,
    },
    TopArtists(Result<Vec<Card>>),
    LikedPage {
        epoch: u32,
        page: Result<Page<TrackRow>>,
    },
    Lyrics {
        uri: String,
        found: Result<Lyrics>,
    },
    ArtistAlbums {
        epoch: u32,
        page: Result<Page<Card>>,
    },
    Found {
        text: String,
        epoch: u32,
        results: Result<Box<SearchResults>>,
    },
    Saved {
        uri: String,
        saved: bool,
    },
    CheckedSaved {
        uris: Vec<String>,
        saved: Result<Vec<bool>>,
    },
    Placed {
        playlist: String,
        uri: String,
        outcome: Result<Placed>,
    },
    Filled {
        playlist: String,
        uris: Vec<String>,
        result: Result<()>,
    },
    PlaylistCreated(Result<Card>),
    PlaylistUpdated {
        playlist: String,
        name: String,
        description: String,
        result: Result<()>,
    },
    FoundSongs {
        epoch: u32,
        songs: Result<Vec<Track>>,
    },
    Devices(Result<Vec<Device>>),
    Cover {
        key: CoverKey,
        picture: Option<Picture>,
    },
}

/// Runs each request in its own task.
pub async fn serve<B: Backend>(
    backend: Arc<B>,
    mut requests: UnboundedReceiver<Request>,
    events: UnboundedSender<Event>,
) {
    while let Some(request) = requests.recv().await {
        let backend = Arc::clone(&backend);
        let events = events.clone();
        tokio::spawn(async move {
            if let Some(event) = handle(&*backend, request).await {
                // This only fails after the window has closed.
                let _ = events.send(event);
            }
        });
    }
}

/// Runs one request. Returns `None` if there is nothing to report.
pub async fn handle<B: Backend>(backend: &B, request: Request) -> Option<Event> {
    Some(match request {
        Request::Do(Command::SignIn) => Event::SignInEnded(backend.run(Command::SignIn).await),
        Request::Do(Command::SetSaved { uri, saved }) => {
            let command = Command::SetSaved {
                uri: uri.clone(),
                saved,
            };
            match backend.run(command).await {
                Ok(()) => Event::Saved { uri, saved },
                Err(error) => Event::Failed(error.message),
            }
        }
        Request::Do(command) => Event::Failed(backend.run(command).await.err()?.message),
        Request::Profile => Event::Profile(backend.profile().await),
        Request::History => Event::History(backend.history().await),
        Request::CountLiked => match backend.saved_tracks(0).await {
            Ok(page) => Event::LikedCount(page.total),
            Err(error) => Event::Failed(error.message),
        },
        Request::Library {
            shelf,
            offset,
            epoch,
        } => Event::Library {
            shelf,
            epoch,
            page: library_page(backend, shelf, offset).await,
        },
        Request::Songs {
            source,
            offset,
            epoch,
        } => Event::Songs {
            epoch,
            page: match &source {
                Source::Liked => backend.saved_tracks(offset).await,
                Source::Playlist(id) => backend.playlist_tracks(id, offset).await,
                Source::Album(id) => {
                    let page = backend.album_tracks(id, offset).await;
                    page.map(|page| album_rows(page, offset))
                }
            },
        },
        Request::Playlist { id, epoch } => Event::Playlist {
            epoch,
            detail: backend.playlist(&id).await.map(Box::new),
        },
        Request::Album { id, epoch } => Event::Album {
            epoch,
            detail: backend.album(&id).await.map(Box::new),
        },
        Request::Artist { id, epoch } => Event::Artist {
            epoch,
            detail: backend.artist(&id).await.map(Box::new),
        },
        Request::NowArtist(id) => Event::NowArtist {
            detail: backend.artist(&id).await.map(Box::new),
            id,
        },
        Request::ArtistFacts(id) => Event::ArtistFacts {
            facts: backend.artist_facts(&id).await,
            id,
        },
        Request::TopArtists => Event::TopArtists(backend.top_artists().await),
        Request::LikedPage { offset, epoch } => Event::LikedPage {
            epoch,
            page: backend.saved_tracks_in_background(offset).await,
        },
        Request::Lyrics { uri, song } => Event::Lyrics {
            found: backend.lyrics(&song).await,
            uri,
        },
        Request::ArtistAlbums { id, offset, epoch } => Event::ArtistAlbums {
            epoch,
            page: backend.artist_albums(&id, offset).await,
        },
        Request::Search { text, epoch } => Event::Found {
            epoch,
            results: backend.search(&text).await.map(Box::new),
            text,
        },
        Request::CheckSaved(uris) => Event::CheckedSaved {
            saved: backend.check_saved(&uris).await,
            uris,
        },
        Request::Place {
            playlist,
            uri,
            inside,
        } => Event::Placed {
            outcome: place(backend, &playlist, &uri, inside).await,
            playlist,
            uri,
        },
        Request::Fill { playlist, uris } => {
            let command = Command::AddToPlaylist {
                playlist: playlist.clone(),
                uris: uris.clone(),
            };
            Event::Filled {
                result: backend.run(command).await,
                playlist,
                uris,
            }
        }
        Request::CreatePlaylist { name, description } => {
            Event::PlaylistCreated(backend.create_playlist(&name, &description).await)
        }
        Request::UpdatePlaylist {
            playlist,
            name,
            description,
        } => {
            let command = Command::UpdatePlaylist {
                playlist: playlist.clone(),
                name: name.clone(),
                description: description.clone(),
            };
            Event::PlaylistUpdated {
                result: backend.run(command).await,
                playlist,
                name,
                description,
            }
        }
        Request::FindSongs { text, epoch } => Event::FoundSongs {
            epoch,
            songs: backend.search(&text).await.map(|found| found.tracks),
        },
        Request::Devices => Event::Devices(backend.devices().await),
    })
}

/// Turns a page of an album into rows like a playlist's.
pub fn album_rows(page: Page<Track>, offset: u32) -> Page<TrackRow> {
    let rows = (offset..)
        .zip(page.items)
        .map(|(position, track)| TrackRow {
            track,
            added_at: None,
            position,
        });
    Page {
        items: rows.collect(),
        total: page.total,
        next_offset: page.next_offset,
    }
}

async fn library_page<B: Backend>(backend: &B, shelf: Shelf, offset: u32) -> Result<Page<Card>> {
    match shelf {
        Shelf::Playlists => backend.playlists(offset).await,
        Shelf::Albums => backend.saved_albums(offset).await,
        Shelf::Artists => {
            let items = backend.followed_artists().await?;
            Ok(Page {
                total: u32::try_from(items.len()).unwrap_or(u32::MAX),
                items,
                next_offset: None,
            })
        }
    }
}

async fn place<B: Backend>(backend: &B, playlist: &str, uri: &str, inside: bool) -> Result<Placed> {
    let (playlist, uri) = (playlist.to_owned(), uri.to_owned());
    if !inside {
        let command = Command::RemoveFromPlaylist { playlist, uri };
        return backend.run(command).await.map(|()| Placed::Removed);
    }
    // Spotify allows duplicates in a playlist, so check first.
    if backend.playlist_contains(&playlist, &uri).await? {
        return Ok(Placed::AlreadyThere);
    }
    let command = Command::AddToPlaylist {
        playlist,
        uris: vec![uri],
    };
    backend.run(command).await.map(|()| Placed::Added)
}

#[cfg(test)]
mod tests {
    use spowify_core::spotify::PlayRequest;

    use super::*;
    use crate::mock::{Mock, Scenario, track_row};

    #[tokio::test]
    async fn a_command_reports_nothing_and_the_player_shows_it() {
        let mock = Mock::new(Scenario::Ready);
        let mut player = mock.player_state();
        player.mark_unchanged();
        let request = Request::Do(Command::Play(PlayRequest::Tracks {
            uris: vec![track_row(7).track.uri],
            start_index: 0,
        }));

        assert!(handle(&mock, request).await.is_none());

        assert!(player.has_changed().expect("open"));
        let state = player.borrow();
        let playing = state.track.as_ref().expect("a track");
        assert_eq!(playing.uri, track_row(7).track.uri);
    }

    #[tokio::test]
    async fn failures_come_back_with_their_message() {
        let mock = Mock::new(Scenario::Error);

        let request = Request::Library {
            shelf: Shelf::Playlists,
            offset: 0,
            epoch: 4,
        };
        let Some(Event::Library { epoch: 4, page, .. }) = handle(&mock, request).await else {
            panic!("a page");
        };

        assert!(page.expect_err("fails").message.contains("Spotify"));
    }

    #[tokio::test]
    async fn saving_reports_the_new_state() {
        let mock = Mock::new(Scenario::Ready);
        let uri = track_row(1).track.uri;

        let request = Request::Do(Command::SetSaved {
            uri: uri.clone(),
            saved: false,
        });
        let event = handle(&mock, request).await;

        assert!(matches!(event, Some(Event::Saved { saved: false, .. })));
        assert_eq!(mock.check_saved(&[uri]).await.expect("answers"), [false]);
    }

    #[tokio::test]
    async fn a_song_is_only_added_to_a_playlist_once() {
        let mock = Mock::new(Scenario::Ready);
        let place = async |inside| {
            let request = Request::Place {
                playlist: "p1".into(),
                uri: track_row(200).track.uri,
                inside,
            };
            match handle(&mock, request).await {
                Some(Event::Placed { outcome, .. }) => outcome.expect("works"),
                _ => panic!("an outcome"),
            }
        };

        assert_eq!(place(true).await, Placed::Added);
        assert_eq!(place(true).await, Placed::AlreadyThere);
        assert_eq!(place(false).await, Placed::Removed);
        assert_eq!(place(true).await, Placed::Added);
    }
}
