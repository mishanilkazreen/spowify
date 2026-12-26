//! Tests the parts of Home that load by themselves.

use spowify_core::spotify::{HeardTrack, Release};

use super::*;
use crate::PartState;
use crate::controller::{HomeFound, HomePart};

impl Harness {
    fn home_requests(&self) -> Vec<HomePart> {
        let parts = self.all_sent().into_iter().filter_map(|r| match r {
            Request::Home(part) => Some(part),
            _ => None,
        });
        parts.collect()
    }

    fn answer(&self, part: HomePart, found: HomeFound) {
        self.ui.event(Event::Home {
            part,
            found: Ok(found),
        });
    }

    fn part(&self, index: usize) -> PartState {
        let parts = self.window.global::<Home>().get_parts();
        parts.row_data(index).expect("a part")
    }
}

const MONTH: HomePart = HomePart::TopSongs;

fn songs(range: std::ops::Range<u32>) -> HomeFound {
    HomeFound::Songs(range.map(|n| track_row(n).track).collect())
}

fn heard(n: u32) -> HeardTrack {
    HeardTrack {
        track: track_row(n).track,
        played_at: None,
        context_uri: None,
    }
}

fn artists(count: usize) -> HomeFound {
    HomeFound::Cards((0..count).map(artist).collect())
}

#[test]
fn shift_and_the_wheel_move_a_shelf_by_one_card() {
    let app = harness();
    // Short enough for the page to scroll.
    app.window
        .window()
        .set_size(LogicalSize::new(1280.0, 620.0));
    app.load_library();
    let home = app.window.global::<Home>();
    home.invoke_need(1);
    let part = app.home_requests().pop().expect("a request");
    let numbered = (0..20).map(|n| spowify_core::spotify::Card {
        name: format!("Number {n}"),
        ..artist(n)
    });
    app.answer(part, HomeFound::Cards(numbered.collect()));
    app.wait(100);
    let card = |n: usize| {
        let label = format!("Open Number {n}");
        ElementHandle::find_by_accessible_label(&app.window, &label)
            .find(|card| card.size().height > 100.0)
            .map(|card| card.absolute_position())
    };
    let window = app.window.window();
    let wheel = |position, delta_x, delta_y| {
        window.dispatch_event(WindowEvent::PointerScrolled {
            position,
            delta_x,
            delta_y,
        });
    };
    let page = LogicalPosition::new(600.0, 500.0);
    for _ in 0..20 {
        if card(0).is_some_and(|at| at.y < 500.0) {
            break;
        }
        wheel(page, 0.0, -60.0);
        app.wait(300);
    }
    let start = card(0).expect("the first artist");
    let step = card(1).expect("the second artist").x - start.x;
    let over = LogicalPosition::new(start.x + 20.0, start.y + 20.0);

    let shift = || SharedString::from(Key::Shift);
    window.dispatch_event(WindowEvent::KeyPressed { text: shift() });
    wheel(over, 0.0, -60.0);
    app.wait(100);
    let moving = card(1).expect("the second artist").x - start.x;
    assert!(moving > 0.0 && moving < step, "{moving} of {step}");
    app.wait(300);
    assert_eq!(card(1).expect("the second artist"), start);
    assert!(card(0).is_none(), "cards out of view don't exist");
    wheel(over, 0.0, 60.0);
    app.wait(400);
    assert_eq!(card(0), Some(start));
    window.dispatch_event(WindowEvent::KeyReleased { text: shift() });

    // Small sideways movements of a touchpad add up.
    for _ in 0..4 {
        wheel(over, -20.0, 1.0);
    }
    app.wait(400);
    assert_eq!(card(1), Some(start));

    // The wheel alone scrolls the page.
    wheel(over, 0.0, -20.0);
    app.wait(400);
    let now = card(1).expect("the second artist");
    assert!(now.x == start.x && now.y < start.y, "{now:?}");

    // The last view is full, and can't be passed.
    for _ in 0..20 {
        wheel(over, -60.0, 0.0);
    }
    app.wait(400);
    let last = card(19).expect("the last artist");
    assert!(last.x > start.x + step - 1.0, "{last:?}");
    assert!(
        !app.element("More artists")
            .accessible_enabled()
            .unwrap_or(true)
    );
    app.wait(2_000);
    assert!(app.is_idle());
}

#[test]
fn parts_of_home_load_one_at_a_time() {
    let app = harness();
    app.load_library();
    let home = app.window.global::<Home>();
    app.home_requests();
    app.answer(MONTH, songs(0..0));
    assert_eq!(app.part(0), PartState::Waiting, "nobody asked for this");

    home.invoke_need(0);
    home.invoke_need(0);
    home.invoke_need(2);
    assert_eq!(app.home_requests(), [MONTH]);
    app.answer(MONTH, songs(0..30));
    assert_eq!(app.part(0), PartState::Ready);
    assert_eq!(home.get_top_songs().row_count(), 10);
    assert_eq!(app.home_requests(), [HomePart::Releases]);
    app.answer(HomePart::Releases, HomeFound::Releases(Vec::new()));

    assert_eq!(app.part(2), PartState::Gone);
    home.invoke_need(2);
    assert!(app.home_requests().is_empty());

    home.invoke_play_top(1);
    assert!(matches!(
        &app.commands()[..],
        [Command::Play(PlayRequest::Tracks { start_index: 1, .. })]
    ));
}

#[test]
fn rows_about_an_artist_wait_for_the_top_artists() {
    let app = harness();
    app.load_library();
    let home = app.window.global::<Home>();
    home.invoke_need(5);
    home.invoke_need(6);
    assert_eq!(app.home_requests(), [HomePart::TopArtists]);

    app.answer(HomePart::TopArtists, artists(1));

    let because = HomePart::Because {
        id: artist(0).id,
        name: artist(0).name,
    };
    assert_eq!(app.home_requests(), std::slice::from_ref(&because));
    app.answer(
        because,
        HomeFound::Because {
            albums: vec![album(3)],
            playlists: Vec::new(),
        },
    );
    assert_eq!(app.part(5), PartState::Ready);
    let row = home.get_because().row_data(0).expect("a row");
    assert_eq!(row.name, artist(0).name.as_str());
    assert_eq!(row.albums.row_count(), 1);
    assert_eq!(app.part(6), PartState::Gone, "there is no second artist");
}

#[test]
fn a_failed_part_is_hidden_and_tried_again_later() {
    let app = harness();
    app.load_library();
    let home = app.window.global::<Home>();
    home.invoke_need(3);
    app.home_requests();
    app.ui.event(Event::Home {
        part: HomePart::NewAlbums,
        found: Err(AppError::new(ErrorKind::Network, "Offline.")),
    });
    assert_eq!(app.part(3), PartState::Gone);
    assert_eq!(app.error(), "");

    app.wait(301_000);
    app.open(&playlist(0).uri);
    app.window.global::<Nav>().invoke_back();
    assert_eq!(app.part(3), PartState::Waiting);
}

#[test]
fn home_is_kept_for_an_hour_and_stays_while_it_loads_again() {
    let app = harness();
    app.load_library();
    let home = app.window.global::<Home>();
    home.invoke_need(0);
    app.home_requests();
    app.answer(MONTH, songs(0..3));
    // Returns whether going back to Home loads the top songs, and fails the other parts.
    let go_back = || {
        app.open(&playlist(0).uri);
        app.window.global::<Nav>().invoke_back();
        loop {
            let parts = app.home_requests();
            if parts.is_empty() || parts.contains(&MONTH) {
                return !parts.is_empty();
            }
            for part in parts {
                let found = Err(AppError::new(ErrorKind::Network, "Offline."));
                app.ui.event(Event::Home { part, found });
            }
        }
    };

    app.wait(30_000);
    assert!(!go_back());

    app.wait(3_600_000);
    assert!(go_back());
    assert_eq!(app.part(0), PartState::Ready);
    assert_eq!(home.get_top_songs().row_count(), 3);

    app.ui.event(Event::Home {
        part: MONTH,
        found: Err(AppError::new(ErrorKind::Network, "Offline.")),
    });
    assert_eq!(app.part(0), PartState::Ready);
    assert_eq!(home.get_top_songs().row_count(), 3);
    assert_eq!(app.error(), "");
    assert!(!go_back(), "it waits before trying again");

    app.wait(400_000);
    assert!(go_back());
    app.answer(MONTH, songs(0..5));
    assert_eq!(home.get_top_songs().row_count(), 5);
}

#[test]
fn the_history_is_kept_and_follows_the_player() {
    let app = harness();
    app.load_library();
    app.ui.event(Event::History(Ok(vec![heard(1)])));
    let home = app.window.global::<Home>();
    let asked = || {
        app.open(&playlist(0).uri);
        app.window.global::<Nav>().invoke_back();
        app.sent().iter().any(|r| matches!(r, Request::History))
    };
    assert!(!asked());

    app.ui.player(PlayerState {
        active: true,
        track: Some(track_row(4).track),
        ..playing(PlaybackStatus::Playing)
    });
    let newest = home.get_heard().row_data(0).expect("a song");
    assert_eq!(newest.title, track_row(4).track.name.as_str());

    app.wait(601_000);
    assert!(asked());
}

#[test]
fn a_followed_artist_joins_home_without_loading_it_again() {
    let app = harness();
    app.load_library();
    let home = app.window.global::<Home>();
    home.invoke_need(4);
    app.home_requests();
    app.answer(HomePart::Followed, artists(2));

    app.ui.event(Event::Saved {
        uri: artist(0).uri,
        saved: false,
    });

    assert_eq!(home.get_followed().row_count(), 1);
    assert!(app.home_requests().is_empty());
}

#[test]
fn only_parts_with_content_show_and_new_releases_come_first() {
    let app = harness();
    app.window
        .window()
        .set_size(LogicalSize::new(1280.0, 3_000.0));
    app.load_library();
    app.wait(100);
    let top = |title: &str| {
        ElementHandle::find_by_accessible_label(&app.window, title)
            .next()
            .map(|title| title.absolute_position().y)
    };
    let releases = "New from artists you like";
    for title in ["Your recent top songs", releases, "New albums"] {
        assert_eq!(top(title), None, "{title}");
    }
    assert_eq!(app.home_requests(), [MONTH], "one part is asked for");

    app.answer(MONTH, songs(0..3));
    app.wait(100);
    assert_eq!(app.home_requests(), [HomePart::Releases]);
    assert_eq!(top(releases), None);

    let release = Release {
        album: album(1),
        date: None,
    };
    app.answer(HomePart::Releases, HomeFound::Releases(vec![release]));
    app.wait(100);
    assert_eq!(app.home_requests(), [HomePart::TopArtists]);
    app.answer(HomePart::TopArtists, artists(1));
    app.wait(100);
    app.answer(HomePart::NewAlbums, HomeFound::Cards(vec![album(2)]));
    app.wait(100);

    let (releases, albums) = (top(releases), top("New albums"));
    assert!(
        releases.is_some() && releases < albums,
        "{releases:?} {albums:?}"
    );
}
