//! Prints how many requests the interface sends:
//! `cargo test -p spowify print_request_counts -- --ignored --nocapture`

use std::collections::BTreeMap;

use slint::platform::WindowEvent;
use slint::{ComponentHandle, LogicalPosition};
use spowify_core::model::PlayerState;
use spowify_core::spotify::Playback;

use super::{Harness, harness};
use crate::backend::Backend;
use crate::controller::{self, Event, HomePart, Request};
use crate::mock::{self, Mock, Scenario};
use crate::{Devices, Nav, Page};

type Counts = BTreeMap<&'static str, u32>;

struct Measured {
    app: Harness,
    mock: Mock,
    elsewhere: bool,
    counts: Counts,
}

impl Measured {
    /// Answers requests while the given time passes.
    fn pass(&mut self, milliseconds: u64) {
        for _ in 0..milliseconds / 100 {
            self.app.wait(100);
            for request in self.app.all_sent() {
                self.answer(request);
            }
        }
    }

    fn answer(&mut self, request: Request) {
        *self.counts.entry(name(&request)).or_default() += 1;
        if self.elsewhere && matches!(request, Request::Playback) {
            let playback = Playback {
                device: mock::devices().remove(1),
                state: self.mock.player_state().borrow().clone(),
            };
            let event = Event::Playback(Ok(Some(Box::new(playback))));
            return self.app.ui.event(event);
        }
        let handled = controller::handle(&self.mock, request);
        if let Some(event) = self.app._runtime.block_on(handled) {
            self.app.ui.event(event);
        }
    }

    fn scroll_to_the_end(&mut self) {
        for _ in 0..30 {
            let position = LogicalPosition::new(640.0, 400.0);
            let scroll = WindowEvent::PointerScrolled {
                position,
                delta_x: 0.0,
                delta_y: -400.0,
            };
            self.app.window.window().dispatch_event(scroll);
            self.pass(1_000);
        }
    }

    fn print(&mut self, what: &str) {
        let total: u32 = self.counts.values().sum();
        println!("{what}: {total} requests {:?}", self.counts);
        self.counts.clear();
    }
}

/// Returns the name of the request, without what it asks about.
fn name(request: &Request) -> &'static str {
    match request {
        Request::Profile => "Profile",
        Request::History => "History",
        Request::CountLiked => "CountLiked",
        Request::TopArtists => "TopArtists",
        Request::CheckAccount => "CheckAccount",
        Request::Devices => "Devices",
        Request::SystemOptions => "SystemOptions",
        Request::Playback => "Playback",
        Request::Do(_) => "Do",
        Request::NowArtist(_) => "NowArtist",
        Request::AlbumPlays(_) => "AlbumPlays",
        Request::ArtistExtras(_) => "ArtistExtras",
        Request::UserProfile(_) => "UserProfile",
        Request::ArtistFacts(_) => "ArtistFacts",
        Request::TopSongsBy(_) => "TopSongsBy",
        Request::CheckSaved(_) => "CheckSaved",
        Request::RemovePlaylist(_) => "RemovePlaylist",
        Request::ReadPicture(_) => "ReadPicture",
        Request::Library { .. } => "Library",
        Request::Songs { .. } => "Songs",
        Request::Playlist { .. } => "Playlist",
        Request::Album { .. } => "Album",
        Request::Artist { .. } => "Artist",
        Request::LikedPage { .. } => "LikedPage",
        Request::Lyrics { .. } => "Lyrics",
        Request::ArtistSongs { .. } => "ArtistSongs",
        Request::Releases { .. } => "Releases",
        Request::Search { .. } => "Search",
        Request::SearchMore { .. } => "SearchMore",
        Request::Place { .. } => "Place",
        Request::EditSongs { .. } => "EditSongs",
        Request::EditPlaylist { .. } => "EditPlaylist",
        Request::UploadPicture { .. } => "UploadPicture",
        Request::Fill { .. } => "Fill",
        Request::CreatePlaylist { .. } => "CreatePlaylist",
        Request::UpdatePlaylist { .. } => "UpdatePlaylist",
        Request::FindSongs { .. } => "FindSongs",
        Request::CanUploadCovers => "CanUploadCovers",
        Request::Home(HomePart::TopArtists) => "Home TopArtists",
        Request::Home(HomePart::TopSongs) => "Home TopSongs",
        Request::Home(HomePart::Releases) => "Home Releases",
        Request::Home(HomePart::NewAlbums) => "Home NewAlbums",
        Request::Home(HomePart::Followed) => "Home Followed",
        Request::Home(HomePart::Because { .. }) => "Home Because",
        Request::Extras(_) => "Extras",
    }
}

#[test]
#[ignore = "prints request counts"]
fn print_request_counts() {
    let mock = Mock::new(Scenario::Ready);
    let app = harness();
    let status = mock.setup_updates().borrow().clone().expect("a status");
    let player = mock.player_state().borrow().clone();
    let mut measured = Measured {
        app,
        mock,
        elsewhere: false,
        counts: Counts::new(),
    };

    measured.app.ui.setup(&status);
    measured.app.ui.player(player.clone());
    measured.pass(5_000);
    measured.scroll_to_the_end();
    measured.print("start-up with Home scrolled to the end");

    for _ in 0..5 {
        measured
            .app
            .window
            .global::<Nav>()
            .invoke_open(Page::Settings);
        measured.pass(72_000);
        measured.app.window.global::<Nav>().invoke_open(Page::Home);
        measured
            .app
            .window
            .global::<Devices>()
            .invoke_back_in_window();
        measured.pass(1_000);
    }
    measured.print("five returns over six minutes");

    measured.pass(600_000);
    measured.print("ten idle minutes, playing here");

    measured.elsewhere = true;
    measured.app.ui.player(PlayerState::default());
    measured.pass(600_000);
    measured.print("ten idle minutes, playing elsewhere");

    measured.elsewhere = false;
    measured.app.ui.player(PlayerState::default());
    measured.pass(600_000);
    measured.print("ten idle minutes, nothing playing");

    for _ in 0..300 {
        measured.app.ui.player(PlayerState::default());
        measured.pass(2_000);
    }
    measured.print("ten idle minutes, an idle player reporting every two seconds");
}
