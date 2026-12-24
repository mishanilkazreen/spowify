//! Tests the artist page and the lists of all releases.

use std::sync::Arc;

use spowify_core::spotify::ReleaseGroup;

use super::*;
use crate::mock::{artist_extras, artist_facts, releases_by};
use crate::{Page as Showing, ReleaseKind, Releases};

/// The artist in the mock data without a picture and with only a single.
const NEWCOMER: usize = 9;

fn songs_by(n: usize, count: usize) -> Vec<spowify_core::model::Track> {
    let id = artist(n).id;
    let songs = (0..230).map(|n| track_row(n).track);
    let theirs = songs.filter(|song| song.artists.iter().any(|a| a.id.as_ref() == Some(&id)));
    theirs.take(count).collect()
}

fn number(id: &str) -> usize {
    id.trim_start_matches('r').parse().expect("a made-up id")
}

impl Harness {
    /// Answers every request for an artist like Spotify would, and returns the releases asked for.
    fn answer_artist(&self) -> Vec<(ReleaseGroup, u32)> {
        let mut asked = Vec::new();
        loop {
            let sent = self.sent();
            if sent.is_empty() {
                return asked;
            }
            for request in sent {
                if let Request::Releases { group, offset, .. } = request {
                    asked.push((group, offset));
                }
                self.answer_artist_request(request);
            }
            self.settle();
        }
    }

    fn answer_artist_request(&self, request: Request) {
        self.ui.event(match request {
            // The extra features are off unless a test answers for them.
            Request::ArtistExtras(id) => Event::ArtistExtras { id, found: None },
            Request::Artist { id, epoch } => Event::Artist {
                epoch,
                detail: Ok(Box::new(artist_detail(number(&id)))),
            },
            Request::ArtistSongs { id, .. } => Event::ArtistSongs {
                songs: Ok(songs_by(number(&id), 10)),
                id,
            },
            Request::TopSongsBy(id) => Event::TopSongsBy {
                songs: Ok(songs_by(number(&id), 2)),
                id,
            },
            Request::ArtistFacts(id) => Event::ArtistFacts {
                facts: Ok(artist_facts(number(&id))),
                id,
            },
            Request::Releases {
                id,
                group,
                offset,
                epoch,
            } => Event::Releases {
                page: Ok(releases_by(number(&id), group, offset)),
                id,
                group,
                epoch,
            },
            _ => return,
        });
    }

    fn open_artist(&self, n: usize) {
        self.load_library();
        self.open(&artist(n).uri);
        self.answer_artist();
        self.wait(300);
    }

    fn scroll_artist(&self, position: f32) {
        self.window.global::<Artist>().set_scroll(position);
        self.settle();
    }

    fn has(&self, label: &str) -> bool {
        ElementHandle::find_by_accessible_label(&self.window, label)
            .next()
            .is_some()
    }

    fn activate(&self, label: &str) {
        self.element(label).invoke_accessible_default_action();
        self.settle();
    }
}

#[test]
fn an_artist_shows_only_the_parts_that_have_something() {
    let app = harness();
    app.open_artist(0);
    let page = app.window.global::<Artist>();
    assert_eq!(page.get_name(), artist(0).name.as_str());
    let facts = page.get_facts();
    assert!(
        facts.contains("64 singles and EPs \u{b7} Active since"),
        "{facts}"
    );
    let kinds: Vec<_> = page.get_kinds().iter().collect();
    assert_eq!(
        kinds,
        [
            ReleaseKind::Albums,
            ReleaseKind::Singles,
            ReleaseKind::Compilations
        ]
    );
    assert_eq!(page.get_songs().row_count(), 10);
    assert_eq!(page.get_top_songs().row_count(), 2);

    app.open(&artist(NEWCOMER).uri);
    app.answer_artist();
    assert_eq!(page.get_facts(), "1 single or EP \u{b7} Active since 2022");
    let kinds: Vec<_> = page.get_kinds().iter().collect();
    assert_eq!(kinds, [ReleaseKind::Singles]);
    assert_eq!(page.get_kind(), ReleaseKind::Singles);
    assert_eq!(page.get_songs().row_count(), 0);
    assert!(!app.has("See more songs"));
    assert_eq!(page.get_appears_on().row_count(), 0);
}

#[test]
fn see_more_shows_the_other_songs_until_another_artist_opens() {
    let app = harness();
    app.open_artist(0);
    let shown = || app.element_starting("Songs by ").size().height;
    let short = shown();

    app.activate("See more songs");
    app.scroll_artist(-250.0);
    assert_eq!(shown(), short * 2.0);
    app.activate("See fewer songs");
    assert_eq!(shown(), short);
    app.activate("See more songs");
    app.open(&artist(1).uri);
    app.answer_artist();
    assert_eq!(shown(), short);
}

#[test]
fn a_failed_part_leaves_the_others_and_is_loaded_when_the_artist_opens_again() {
    let app = harness();
    app.load_library();
    app.open(&artist(1).uri);
    let failure = || AppError::new(ErrorKind::Network, "No connection.");
    let page = app.window.global::<Artist>();
    let mut held = Vec::new();
    for _ in 0..3 {
        for request in app.sent() {
            match request {
                Request::ArtistSongs { id, .. } => app.ui.event(Event::ArtistSongs {
                    id,
                    songs: Err(failure()),
                }),
                Request::TopSongsBy(id) => app.ui.event(Event::TopSongsBy {
                    id,
                    songs: Err(failure()),
                }),
                Request::Releases {
                    id,
                    group: group @ ReleaseGroup::Singles,
                    epoch,
                    ..
                } => app.ui.event(Event::Releases {
                    id,
                    group,
                    epoch,
                    page: Err(failure()),
                }),
                other => held.push(other),
            }
        }
        for request in held.drain(..) {
            app.answer_artist_request(request);
        }
    }
    assert_eq!(page.get_songs().row_count(), 0);
    assert!(page.get_discography().row_count() > 0);
    assert_eq!(
        page.get_kinds().row_count(),
        2,
        "the failed one can be tried"
    );

    app.activate("Singles and EPs");
    app.activate("Try loading the releases again");
    app.answer_artist();
    assert!(!page.get_discography_failed());
    assert!(page.get_discography().row_count() > 0);

    app.open(&playlist(0).uri);
    app.open(&artist(1).uri);
    app.answer_artist();
    assert!(page.get_songs().row_count() > 0);
    assert_eq!(page.get_top_songs().row_count(), 2);
}

#[test]
fn an_artist_who_does_not_load_can_be_tried_again() {
    let app = harness();
    app.load_library();
    app.open(&artist(1).uri);
    let epoch = app.sent().iter().find_map(|request| match request {
        Request::Artist { epoch, .. } => Some(*epoch),
        _ => None,
    });
    app.ui.event(Event::Artist {
        epoch: epoch.expect("the artist was asked for"),
        detail: Err(AppError::new(ErrorKind::Network, "No connection.")),
    });

    app.activate("Try loading this artist again");
    app.answer_artist();

    let page = app.window.global::<Artist>();
    assert!(!page.get_failed());
    assert_eq!(page.get_name(), artist(1).name.as_str());
}

#[test]
fn a_reopened_artist_shows_everything_at_once_and_finds_new_releases() {
    let app = harness();
    app.open_artist(1);
    let page = app.window.global::<Artist>();
    let albums = page.get_discography().row_count();
    page.set_scroll(-50.0);
    app.open(&artist(2).uri);
    assert_eq!(page.get_discography().row_count(), 0);
    assert_eq!(page.get_scroll(), 0.0);
    app.sent();

    app.open(&artist(1).uri);

    assert_eq!(page.get_name(), artist(1).name.as_str());
    assert_eq!(page.get_discography().row_count(), albums);
    assert_eq!(page.get_scroll(), -50.0);
    let requests = app.sent();
    let epoch = requests.iter().find_map(|request| match request {
        Request::Releases {
            group: ReleaseGroup::Albums,
            epoch,
            ..
        } => Some(*epoch),
        _ => None,
    });
    let mut newest = releases_by(1, ReleaseGroup::Albums, 0);
    newest.items.insert(
        0,
        releases_by(NEWCOMER, ReleaseGroup::Singles, 0).items[0].clone(),
    );
    app.ui.event(Event::Releases {
        id: artist(1).id,
        group: ReleaseGroup::Albums,
        epoch: epoch.expect("a check for new albums"),
        page: Ok(newest),
    });
    assert_eq!(page.get_discography().row_count(), albums + 1);
}

#[test]
fn all_releases_load_while_scrolling_and_can_be_sorted_by_name() {
    let app = harness();
    app.open_artist(0);
    app.scroll_artist(-500.0);
    app.activate("Singles and EPs");
    app.activate("Show all releases");
    assert_eq!(app.page(), Showing::Releases);
    let page = app.window.global::<Releases>();
    app.answer_artist();
    let first = page.get_cards().row_count();
    assert!(first < 64, "only what fits is loaded, not {first}");
    assert_eq!(page.get_kind(), ReleaseKind::Singles);

    app.activate("Sort by name");
    assert!(page.get_sorting());
    let asked = app.answer_artist();
    assert!(!page.get_sorting());
    assert_eq!(page.get_cards().row_count(), 64);
    assert_eq!(asked.last(), Some(&(ReleaseGroup::Singles, 60)));
    let names: Vec<_> = page
        .get_cards()
        .iter()
        .map(|card| card.name.to_lowercase())
        .collect();
    assert!(names.is_sorted());

    app.activate("Sort by newest");
    let years: Vec<_> = page.get_cards().iter().map(|card| card.detail).collect();
    assert!(years.is_sorted_by(|a, b| a >= b));
    app.window.global::<Nav>().invoke_back();
    assert_eq!(app.page(), Showing::Artist);
}

#[test]
fn liked_songs_by_an_artist_open_once_they_are_counted() {
    let app = harness();
    app.open_artist(0);
    let page = app.window.global::<Artist>();
    assert_eq!(page.get_liked(), -1);
    app.wait(21_000);
    let epoch = app.sent().iter().find_map(|request| match request {
        Request::LikedPage { epoch, .. } => Some(*epoch),
        _ => None,
    });
    app.ui.event(Event::LikedPage {
        epoch: epoch.expect("the Liked songs load"),
        page: Ok(liked_page(0..50, None)),
    });
    let count = page.get_liked();
    assert!(count > 0);
    app.scroll_artist(-250.0);

    app.element_starting(&format!("Open the {count} songs you like by"))
        .invoke_accessible_default_action();
    app.settle();
    let songs = app.window.global::<Songs>();
    assert_eq!(app.page(), Showing::Songs);
    assert_eq!(songs.get_title(), artist(0).name.as_str());
    assert_eq!(
        songs.get_rows().row_count(),
        usize::try_from(count).expect("a count")
    );
    assert!(!app.has("Open in Spotify"));
    assert!(
        app.sent()
            .iter()
            .all(|r| !matches!(r, Request::Songs { .. }))
    );

    songs.invoke_activate(1);
    let played = app.commands();
    assert!(matches!(
        &played[..],
        [Command::Play(PlayRequest::Tracks { .. })]
    ));
}

#[test]
fn a_slim_header_replaces_the_heading_after_scrolling() {
    let app = harness();
    app.open_artist(0);
    let play = format!("Play {}", artist(0).name);
    let place = || app.element(&play).absolute_position().y;
    let before = place();
    app.scroll_artist(-900.0);
    assert!(place() < before, "at the top of the page");
    app.scroll_artist(0.0);
    assert_eq!(place(), before);
}

#[test]
fn an_answer_for_another_artist_is_kept_for_them() {
    let app = harness();
    app.load_library();
    app.open(&artist(1).uri);
    let first = app.sent();
    app.open(&artist(2).uri);
    app.answer_artist();
    let page = app.window.global::<Artist>();
    let songs = page.get_songs().row_count();
    for request in first {
        app.answer_artist_request(request);
    }
    assert_eq!(page.get_name(), artist(2).name.as_str());
    assert_eq!(page.get_songs().row_count(), songs);
}

impl Harness {
    fn answer_extras(&self, n: usize) {
        self.ui.event(Event::ArtistExtras {
            id: artist(n).id,
            found: Some(Arc::new(artist_extras(n))),
        });
    }

    /// Opens an artist whom the extra features know, and returns how often songs were searched for.
    fn open_with_extras(&self, n: usize) -> usize {
        self.load_library();
        self.open(&artist(n).uri);
        let mut searches = 0;
        loop {
            let sent = self.sent();
            if sent.is_empty() {
                self.wait(300);
                return searches;
            }
            for request in sent {
                match request {
                    Request::ArtistExtras(_) => self.answer_extras(n),
                    other => {
                        searches += usize::from(matches!(other, Request::ArtistSongs { .. }));
                        self.answer_artist_request(other);
                    }
                }
            }
            self.settle();
        }
    }

    fn song_titles(&self) -> Vec<SharedString> {
        let songs = self.window.global::<Artist>().get_songs();
        songs.iter().map(|song| song.title).collect()
    }
}

fn popular_titles(n: usize) -> Vec<SharedString> {
    let popular = artist_extras(n).popular;
    popular
        .into_iter()
        .map(|song| song.track.name.into())
        .collect()
}

fn searches(requests: &[Request]) -> usize {
    let is_search = |request: &&Request| matches!(request, Request::ArtistSongs { .. });
    requests.iter().filter(is_search).count()
}

#[test]
fn popular_songs_replace_the_search_and_show_their_play_counts() {
    let app = harness();
    assert_eq!(app.open_with_extras(0), 0, "no song search");
    let page = app.window.global::<Artist>();

    assert!(page.get_popular());
    assert_eq!(app.song_titles(), popular_titles(0));
    let plays: Vec<_> = page.get_songs().iter().map(|song| song.plays).collect();
    assert_eq!(plays[..3], ["98,765,432", "49,382,716", ""]);
    let facts = page.get_facts();
    assert!(
        facts.starts_with("12,345,678 monthly listeners \u{b7} "),
        "{facts}"
    );
    let related: Vec<_> = page.get_related().iter().collect();
    assert_eq!(related.len(), 4);
    assert_eq!(related[0].name, artist(1).name.as_str());
    assert_eq!(related[0].detail, "Artist");
    assert!(app.has("See more songs"));

    let first = artist_extras(0).popular.remove(0).track;
    page.invoke_play_song(0);
    let played = app.commands();
    assert!(
        matches!(&played[..], [Command::Play(PlayRequest::Context { offset_uri, .. })]
            if offset_uri.as_ref() == Some(&first.uri)),
        "the song plays in its album"
    );

    app.open(&artist(1).uri);
    app.answer_artist();
    assert!(!page.get_popular());
    assert_eq!(page.get_related().row_count(), 0);
    app.open(&artist(0).uri);
    assert_eq!(app.song_titles(), popular_titles(0));
    assert_eq!(page.get_related().row_count(), 4);
    assert!(
        app.sent()
            .iter()
            .all(|r| !matches!(r, Request::ArtistExtras(_) | Request::ArtistSongs { .. }))
    );
}

#[test]
fn without_the_extra_features_songs_are_searched_for() {
    let app = harness();
    app.open_artist(0);
    let page = app.window.global::<Artist>();

    assert!(!page.get_popular());
    assert_eq!(page.get_songs().row_count(), 10);
    assert!(page.get_songs().iter().all(|song| song.plays.is_empty()));
    assert!(!page.get_facts().contains("monthly"));
    assert_eq!(page.get_related().row_count(), 0);
}

#[test]
fn the_search_waits_for_the_extra_features_to_answer() {
    let app = harness();
    app.load_library();
    app.open(&artist(1).uri);
    for request in app.sent() {
        if !matches!(request, Request::ArtistExtras(_)) {
            app.answer_artist_request(request);
        }
    }
    let page = app.window.global::<Artist>();
    assert_eq!(searches(&app.sent()), 0);
    app.wait(300);
    assert!(page.get_songs_pending());
    assert!(page.get_slow(), "placeholders show while it takes long");

    app.ui.event(Event::ArtistExtras {
        id: artist(1).id,
        found: None,
    });

    assert!(!page.get_songs_pending());
    assert_eq!(searches(&app.sent()), 1);
}

#[test]
fn late_extras_are_kept_for_their_own_artist() {
    let app = harness();
    app.load_library();
    app.open(&artist(1).uri);
    // Everything but the extras arrives, so that the artist is remembered.
    for request in app.sent() {
        if !matches!(request, Request::ArtistExtras(_)) {
            app.answer_artist_request(request);
        }
    }
    app.open(&artist(2).uri);
    app.answer_artist();
    let page = app.window.global::<Artist>();
    let shown = app.song_titles();

    app.answer_extras(1);

    assert!(!page.get_popular());
    assert_eq!(app.song_titles(), shown);
    assert_eq!(page.get_related().row_count(), 0);
    app.open(&artist(1).uri);
    assert_eq!(app.song_titles(), popular_titles(1));
}

#[test]
fn songs_on_show_stay_when_the_extra_features_answer_later() {
    let app = harness();
    app.open_artist(0);
    let shown = app.song_titles();
    app.open(&artist(1).uri);
    app.answer_artist();

    app.open(&artist(0).uri);
    assert!(
        app.sent()
            .iter()
            .any(|r| matches!(r, Request::ArtistExtras(_))),
        "asked again"
    );
    app.answer_extras(0);

    let page = app.window.global::<Artist>();
    assert!(!page.get_popular());
    assert_eq!(app.song_titles(), shown);
    assert_eq!(page.get_related().row_count(), 4);
    assert!(page.get_facts().starts_with("12,345,678"));
}
