//! Runs the interface's requests on the tokio runtime and sends back the results.

use std::path::PathBuf;
use std::sync::Arc;

use spowify_core::error::{AppError, ErrorKind, Result};
use spowify_core::lyrics::Song;
use spowify_core::model::Track;
use spowify_core::spotify::{
    AccountProblem, AlbumDetail, ArtistDetail, ArtistFacts, Card, ConnectDevice, HeardTrack, Page,
    Playback, PlaylistCover, PlaylistDetail, PlaylistEdit, PlaylistSettings, Profile, Release,
    ReleaseGroup, SearchKind, SearchResults, TimeRange, TrackRow,
};
use spowify_extras::Artist;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};

use crate::backend::{Backend, Command, FoundLyrics, Plays, SongEdit, SystemOptions};
use crate::covers::{CoverKey, Picture};

/// The largest picture file to read.
const MAX_PICTURE_BYTES: u64 = 30 * 1024 * 1024;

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
    /// Liked songs by the artist with this id. They are never loaded from here.
    LikedBy(String),
}

/// Something that Home loads by itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HomePart {
    TopArtists,
    TopSongs,
    Releases,
    NewAlbums,
    Followed,
    /// Loads an artist's albums, and playlists named after them.
    Because {
        id: String,
        name: String,
    },
}

/// What [`HomePart`] found.
pub enum HomeFound {
    Cards(Vec<Card>),
    Songs(Vec<Track>),
    Releases(Vec<Release>),
    Because {
        albums: Vec<Card>,
        playlists: Vec<Card>,
    },
}

/// Something to do with the extra features.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExtrasAction {
    /// Connects them for the signed-in account, if it has Premium.
    Connect,
    Disconnect,
    /// Turns them on, which opens the browser.
    Accept,
    Decline,
    /// Stops them and forgets the choice.
    Forget,
}

/// A step of setting up whose result the interface waits for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SetupAction {
    ClientId,
    Install,
    Key,
}

pub enum Request {
    Do(Command),
    Extras(ExtrasAction),
    CheckAccount,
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
    /// Loads what the extra features know about an artist.
    ArtistExtras(String),
    /// Loads how often each song of an album was played.
    AlbumPlays(String),
    /// Loads another user's name and picture from the extra features.
    UserProfile(String),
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
    /// Loads some songs by an artist.
    ArtistSongs {
        id: String,
        name: String,
    },
    /// Finds an artist's songs among those the user plays most.
    TopSongsBy(String),
    Releases {
        id: String,
        group: ReleaseGroup,
        offset: u32,
        epoch: u32,
    },
    Search {
        text: String,
        epoch: u32,
    },
    /// Loads more results of one kind.
    SearchMore {
        text: String,
        kind: SearchKind,
        offset: u32,
        epoch: u32,
    },
    CheckSaved(Vec<String>),
    /// Adds a song to a playlist, or removes every copy of it.
    Place {
        playlist: String,
        uri: String,
        inside: bool,
        /// Adds the song even if the playlist already has it.
        anyway: bool,
    },
    /// Moves a song within a playlist, or removes one copy of it.
    EditSongs {
        playlist: String,
        edit: SongEdit,
    },
    EditPlaylist {
        playlist: String,
        edit: PlaylistEdit,
    },
    RemovePlaylist(String),
    CanUploadCovers,
    /// Reads a picture file and prepares it for Spotify.
    ReadPicture(PathBuf),
    UploadPicture {
        playlist: String,
        picture: PlaylistCover,
    },
    Home(HomePart),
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
    SystemOptions,
    /// Loads what plays on any device.
    Playback,
}

/// The result of [`Request::Place`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Placed {
    Added,
    AlreadyThere,
    Removed,
}

pub enum Event {
    Failed(AppError),
    SignInEnded(Result<()>),
    SetupEnded(SetupAction, Result<()>),
    /// The end of [`ExtrasAction::Accept`].
    ExtrasEnded(Result<()>),
    Account(Option<AccountProblem>),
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
    AlbumPlays {
        id: String,
        found: Option<Arc<Plays>>,
    },
    ArtistExtras {
        id: String,
        /// `None` if the extra features can't tell.
        found: Option<Arc<Artist>>,
    },
    UserProfile {
        id: String,
        found: Option<Arc<Profile>>,
    },
    NowArtist {
        id: String,
        card: Result<Box<Card>>,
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
        found: Result<FoundLyrics>,
    },
    ArtistSongs {
        id: String,
        songs: Result<Vec<Track>>,
    },
    TopSongsBy {
        id: String,
        songs: Result<Vec<Track>>,
    },
    Releases {
        id: String,
        group: ReleaseGroup,
        epoch: u32,
        page: Result<Page<Release>>,
    },
    Found {
        text: String,
        epoch: u32,
        results: Result<Box<SearchResults>>,
    },
    FoundMore {
        text: String,
        kind: SearchKind,
        epoch: u32,
        /// The results and the offset of the next ones.
        page: Result<(SearchResults, Option<u32>)>,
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
    SongsEdited {
        playlist: String,
        /// How many other copies of a removed song had to be added again.
        result: Result<u32>,
    },
    PlaylistEdited {
        playlist: String,
        edit: PlaylistEdit,
        /// What Spotify saved, if that could be read.
        saved: Result<Option<PlaylistSettings>>,
    },
    PlaylistRemoved {
        playlist: String,
        result: Result<()>,
    },
    CanUploadCovers(Result<bool>),
    PictureRead(Result<PlaylistCover>),
    PictureUploaded {
        playlist: String,
        picture: PlaylistCover,
        result: Result<()>,
    },
    Home {
        part: HomePart,
        found: Result<HomeFound>,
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
    Devices(Result<Vec<ConnectDevice>>),
    SystemOptions(SystemOptions),
    Playback(Result<Option<Box<Playback>>>),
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
        Request::Do(command @ (Command::SignIn | Command::SignInAsking)) => {
            Event::SignInEnded(backend.run(command).await)
        }
        Request::Do(command @ Command::SaveClientId(_)) => {
            Event::SetupEnded(SetupAction::ClientId, backend.run(command).await)
        }
        Request::Do(command @ Command::InstallSoloist) => {
            Event::SetupEnded(SetupAction::Install, backend.run(command).await)
        }
        Request::Do(command @ Command::SaveSoloistKey(_)) => {
            Event::SetupEnded(SetupAction::Key, backend.run(command).await)
        }
        Request::Extras(action) => return extras(backend, action).await,
        Request::SystemOptions => Event::SystemOptions(backend.system_options().await),
        Request::CheckAccount => Event::Account(backend.account_problem().await),
        Request::Do(Command::SetSaved { uri, saved }) => {
            let command = Command::SetSaved {
                uri: uri.clone(),
                saved,
            };
            match backend.run(command).await {
                Ok(()) => Event::Saved { uri, saved },
                Err(error) => Event::Failed(error),
            }
        }
        Request::Do(command) => Event::Failed(backend.run(command).await.err()?),
        Request::Profile => Event::Profile(backend.profile().await),
        Request::History => Event::History(backend.history().await),
        // Nobody asked for the count, so a failure isn't shown.
        Request::CountLiked => Event::LikedCount(backend.saved_tracks(0).await.ok()?.total),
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
                Source::LikedBy(_) => Ok(Page {
                    items: Vec::new(),
                    total: 0,
                    next_offset: None,
                }),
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
        Request::AlbumPlays(id) => Event::AlbumPlays {
            found: backend.extras_album_plays(&id).await,
            id,
        },
        Request::ArtistExtras(id) => Event::ArtistExtras {
            found: backend.extras_artist(&id).await,
            id,
        },
        Request::UserProfile(id) => Event::UserProfile {
            found: backend.extras_profile(&id).await,
            id,
        },
        Request::NowArtist(id) => Event::NowArtist {
            card: backend.artist_card(&id).await.map(Box::new),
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
            found: backend.lyrics(&uri, &song).await,
            uri,
        },
        Request::ArtistSongs { id, name } => Event::ArtistSongs {
            songs: backend.artist_songs(&id, &name).await,
            id,
        },
        Request::TopSongsBy(id) => Event::TopSongsBy {
            songs: top_songs_by(backend, &id).await,
            id,
        },
        Request::Releases {
            id,
            group,
            offset,
            epoch,
        } => Event::Releases {
            page: backend.artist_releases(&id, group, offset).await,
            id,
            group,
            epoch,
        },
        Request::Search { text, epoch } => Event::Found {
            epoch,
            results: backend.search(&text).await.map(Box::new),
            text,
        },
        Request::SearchMore {
            text,
            kind,
            offset,
            epoch,
        } => Event::FoundMore {
            page: backend.search_more(&text, kind, offset).await,
            text,
            kind,
            epoch,
        },
        Request::CheckSaved(uris) => Event::CheckedSaved {
            saved: backend.check_saved(&uris).await,
            uris,
        },
        Request::Place {
            playlist,
            uri,
            inside,
            anyway,
        } => Event::Placed {
            outcome: place(backend, &playlist, &uri, inside, anyway).await,
            playlist,
            uri,
        },
        Request::EditSongs { playlist, edit } => Event::SongsEdited {
            result: backend.edit_songs(&playlist, &edit).await,
            playlist,
        },
        Request::EditPlaylist { playlist, edit } => Event::PlaylistEdited {
            saved: backend.edit_playlist(&playlist, &edit).await,
            playlist,
            edit,
        },
        Request::RemovePlaylist(playlist) => Event::PlaylistRemoved {
            result: backend.run(Command::RemovePlaylist(playlist.clone())).await,
            playlist,
        },
        Request::CanUploadCovers => Event::CanUploadCovers(backend.can_upload_covers().await),
        Request::ReadPicture(path) => Event::PictureRead(read_picture(path).await),
        Request::UploadPicture { playlist, picture } => Event::PictureUploaded {
            result: backend.upload_cover(&playlist, &picture).await,
            playlist,
            picture,
        },
        Request::Home(part) => Event::Home {
            found: home_part(backend, &part).await,
            part,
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
        Request::Playback => {
            Event::Playback(backend.playback().await.map(|found| found.map(Box::new)))
        }
    })
}

async fn extras<B: Backend>(backend: &B, action: ExtrasAction) -> Option<Event> {
    let result = match action {
        ExtrasAction::Accept => {
            return Some(Event::ExtrasEnded(accept_extras(backend).await));
        }
        ExtrasAction::Connect => connect_extras(backend).await,
        ExtrasAction::Disconnect => {
            backend.set_extras_account(None);
            Ok(())
        }
        ExtrasAction::Decline => backend.decline_extras().await,
        ExtrasAction::Forget => backend.forget_extras().await,
    };
    // The app works without the extra features, so these failures aren't shown.
    if let Err(error) = result {
        tracing::warn!(%error, "could not update the extra features");
    }
    None
}

/// Gives the extra features the signed-in account. They must never get one without Premium.
async fn connect_extras<B: Backend>(backend: &B) -> Result<()> {
    match backend.account_problem().await {
        Some(AccountProblem::NoPremium) => Err(AppError::new(
            ErrorKind::PremiumRequired,
            "Spotify Premium is needed for this.",
        )),
        Some(AccountProblem::Refused) => Err(AppError::new(
            ErrorKind::Forbidden,
            "Spotify refused this account.",
        )),
        None => {
            let account = backend.profile().await?.id;
            backend.set_extras_account(Some(&account));
            Ok(())
        }
    }
}

async fn accept_extras<B: Backend>(backend: &B) -> Result<()> {
    connect_extras(backend).await?;
    backend.accept_extras().await
}

/// Lists an artist's songs among the user's most played, those of the last weeks first.
async fn top_songs_by<B: Backend>(backend: &B, id: &str) -> Result<Vec<Track>> {
    let mut songs: Vec<Track> = Vec::new();
    for range in [TimeRange::Month, TimeRange::HalfYear, TimeRange::Year] {
        for song in backend.top_tracks(range).await? {
            let is_theirs = song.artists.iter().any(|a| a.id.as_deref() == Some(id));
            if is_theirs && songs.iter().all(|other| other.uri != song.uri) {
                songs.push(song);
            }
        }
    }
    Ok(songs)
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

async fn home_part<B: Backend>(backend: &B, part: &HomePart) -> Result<HomeFound> {
    Ok(match part {
        HomePart::TopArtists => HomeFound::Cards(backend.top_artists().await?),
        HomePart::TopSongs => HomeFound::Songs(backend.top_tracks(TimeRange::Month).await?),
        HomePart::Releases => HomeFound::Releases(backend.recent_releases().await?),
        HomePart::NewAlbums => HomeFound::Cards(backend.new_albums().await?),
        HomePart::Followed => HomeFound::Cards(backend.followed_artists().await?),
        HomePart::Because { id, name } => {
            let albums = backend.more_by(id).await;
            let playlists = backend.artist_playlists(name).await;
            // One of them is enough for the row.
            let (albums, playlists) = match (albums, playlists) {
                (Err(error), Err(_)) => return Err(error),
                (albums, playlists) => (albums.unwrap_or_default(), playlists.unwrap_or_default()),
            };
            HomeFound::Because { albums, playlists }
        }
    })
}

async fn read_picture(path: PathBuf) -> Result<PlaylistCover> {
    let unreadable = |_| AppError::new(ErrorKind::InvalidInput, "That file can't be read.");
    let found = tokio::fs::metadata(&path).await.map_err(unreadable)?;
    if found.is_dir() {
        return Err(AppError::new(
            ErrorKind::InvalidInput,
            "That's a folder. Choose a picture file.",
        ));
    }
    if found.len() > MAX_PICTURE_BYTES {
        return Err(AppError::new(
            ErrorKind::InvalidInput,
            "That picture is too large. Choose one under 30 MB.",
        ));
    }
    let bytes = tokio::fs::read(&path).await.map_err(unreadable)?;
    PlaylistCover::from_picture(bytes).await
}

async fn place<B: Backend>(
    backend: &B,
    playlist: &str,
    uri: &str,
    inside: bool,
    anyway: bool,
) -> Result<Placed> {
    let (playlist, uri) = (playlist.to_owned(), uri.to_owned());
    if !inside {
        let command = Command::RemoveFromPlaylist { playlist, uri };
        return backend.run(command).await.map(|()| Placed::Removed);
    }
    if !anyway && backend.playlist_contains(&playlist, &uri).await? {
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
    use spowify_core::spotify::{PlayRequest, PlaylistMove};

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
    async fn the_setups_steps_report_that_they_ended() {
        let mock = Mock::new(Scenario::Ready);

        let request = Request::Do(Command::SaveClientId("a".repeat(32)));
        let event = handle(&mock, request).await;

        assert!(matches!(
            event,
            Some(Event::SetupEnded(SetupAction::ClientId, Ok(())))
        ));
    }

    #[tokio::test]
    async fn the_extra_features_never_get_an_account_without_premium() {
        let mock = Mock::new(Scenario::Ready);
        mock.make_free();

        let event = handle(&mock, Request::Extras(ExtrasAction::Accept)).await;
        let connected = handle(&mock, Request::Extras(ExtrasAction::Connect)).await;

        assert!(matches!(
            event,
            Some(Event::ExtrasEnded(Err(error))) if error.kind == ErrorKind::PremiumRequired
        ));
        assert!(connected.is_none());
        assert_eq!(mock.extras_account(), None);
        assert_eq!(mock.extras_accepted(), 0);
    }

    #[tokio::test]
    async fn the_extra_features_get_a_premium_account_before_they_start() {
        let mock = Mock::new(Scenario::Ready);

        let event = handle(&mock, Request::Extras(ExtrasAction::Accept)).await;

        assert!(matches!(event, Some(Event::ExtrasEnded(Ok(())))));
        assert_eq!(mock.extras_account().as_deref(), Some("robin"));
        assert_eq!(mock.extras_accepted(), 1);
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
    async fn a_refused_edit_changes_nothing() {
        let mock = Mock::new(Scenario::Ready);
        let songs = async || {
            let page = mock.playlist_tracks("p0", 0).await.expect("songs");
            let uris = page.items.into_iter().map(|row| row.track.uri);
            uris.collect::<Vec<_>>()
        };
        let before = songs().await;
        let edit = || Request::EditSongs {
            playlist: "p0".into(),
            edit: SongEdit::Move(PlaylistMove {
                first: 0,
                count: 1,
                insert_before: 2,
            }),
        };

        mock.refuse_next_edit();
        let event = handle(&mock, edit()).await;
        assert!(matches!(
            event,
            Some(Event::SongsEdited { result: Err(_), .. })
        ));
        assert_eq!(songs().await, before);

        let event = handle(&mock, edit()).await;
        assert!(matches!(
            event,
            Some(Event::SongsEdited { result: Ok(0), .. })
        ));
        assert_eq!(songs().await[..2], [before[1].clone(), before[0].clone()]);
    }

    #[tokio::test]
    async fn a_song_is_only_added_again_if_the_user_wants_it() {
        let mock = Mock::new(Scenario::Ready);
        let place = async |inside, anyway| {
            let request = Request::Place {
                playlist: "p1".into(),
                uri: track_row(200).track.uri,
                inside,
                anyway,
            };
            match handle(&mock, request).await {
                Some(Event::Placed { outcome, .. }) => outcome.expect("works"),
                _ => panic!("an outcome"),
            }
        };

        assert_eq!(place(true, false).await, Placed::Added);
        assert_eq!(place(true, false).await, Placed::AlreadyThere);
        assert_eq!(place(true, true).await, Placed::Added);
        assert_eq!(place(false, false).await, Placed::Removed);
        assert_eq!(place(true, false).await, Placed::Added);
    }
}
