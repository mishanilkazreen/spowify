//! Runs what the interface asks for on the tokio runtime and reports back.

use std::sync::Arc;

use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};
use undertone_core::error::Result;
use undertone_core::spotify::{Card, Device, Page, TrackRow};

use crate::backend::{Backend, Command};
use crate::covers::{CoverKey, Pixels};

pub enum Request {
    Do(Command),
    Playlists { offset: u32, epoch: u32 },
    Songs { offset: u32, epoch: u32 },
    CheckSaved(String),
    Devices,
}

pub enum Event {
    Failed(String),
    SignInEnded(Result<()>),
    Playlists {
        epoch: u32,
        page: Result<Page<Card>>,
    },
    Songs {
        epoch: u32,
        page: Result<Page<TrackRow>>,
    },
    Saved {
        uri: String,
        saved: bool,
    },
    Devices(Result<Vec<Device>>),
    Cover {
        key: CoverKey,
        pixels: Option<Pixels>,
    },
}

/// Each request runs on its own, so a slow one doesn't hold up the rest.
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
                // Nobody is left to tell once the window has closed.
                let _ = events.send(event);
            }
        });
    }
}

/// `None` when there is nothing to report, as the player's own updates will show it.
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
        Request::Playlists { offset, epoch } => Event::Playlists {
            epoch,
            page: backend.playlists(offset).await,
        },
        Request::Songs { offset, epoch } => Event::Songs {
            epoch,
            page: backend.saved_tracks(offset).await,
        },
        Request::CheckSaved(uri) => match backend.is_saved(&uri).await {
            Ok(saved) => Event::Saved { uri, saved },
            Err(error) => Event::Failed(error.message),
        },
        Request::Devices => Event::Devices(backend.devices().await),
    })
}

#[cfg(test)]
mod tests {
    use undertone_core::spotify::PlayRequest;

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

        let request = Request::Songs {
            offset: 0,
            epoch: 4,
        };
        let Some(Event::Songs { epoch: 4, page }) = handle(&mock, request).await else {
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
        assert!(!mock.is_saved(&uri).await.expect("answers"));
    }
}
