//! Tests the filters of the results page.

use spowify_core::spotify::SearchKind;

use super::*;
use crate::Finding;

fn results(songs: std::ops::Range<u32>, albums: std::ops::Range<u32>) -> SearchResults {
    SearchResults {
        tracks: songs.map(|n| track_row(n).track).collect(),
        albums: albums.map(album).collect(),
        ..SearchResults::default()
    }
}

impl Harness {
    fn asked_for_more(&self) -> Vec<(SearchKind, u32)> {
        let requests = self.sent().into_iter().filter_map(|request| match request {
            Request::SearchMore { kind, offset, .. } => Some((kind, offset)),
            _ => None,
        });
        requests.collect()
    }

    fn more_arrives(&self, kind: SearchKind, results: SearchResults, next: Option<u32>) {
        self.ui.event(Event::FoundMore {
            text: "moss".into(),
            kind,
            epoch: 0,
            page: Ok((results, next)),
        });
        self.settle();
    }

    fn search_moss(&self) {
        self.load_library();
        self.window
            .global::<Search>()
            .invoke_accepted("moss".into());
        self.sent();
        self.found("moss", results(0..10, 0..10));
        self.settle();
        assert!(self.asked_for_more().is_empty());
    }

    fn press_filter(&self, filter: &str) {
        self.element(filter).invoke_accessible_default_action();
        self.settle();
    }
}

#[test]
fn a_filter_shows_what_is_known_and_loads_the_rest() {
    let app = harness();
    app.search_moss();
    let search = app.window.global::<Search>();
    app.press_filter("Show only songs");
    assert_eq!(search.get_finding(), Finding::Songs);
    assert_eq!(search.get_all_songs().row_count(), 10);
    assert_eq!(app.asked_for_more(), [(SearchKind::Songs, 10)]);

    // The second page repeats a song.
    app.more_arrives(SearchKind::Songs, results(9..19, 0..0), Some(20));
    assert_eq!(search.get_all_songs().row_count(), 19);
    app.more_arrives(SearchKind::Songs, results(0..0, 0..0), None);

    app.press_filter("Show only albums");
    assert_eq!(search.get_all_cards().row_count(), 10);
    assert_eq!(app.asked_for_more().last(), Some(&(SearchKind::Albums, 10)));
    app.more_arrives(SearchKind::Albums, results(0..0, 10..12), None);
    app.press_filter("Show all results");
    app.press_filter("Show only songs");
    app.press_filter("Show only albums");
    assert_eq!(search.get_all_cards().row_count(), 12);
    assert!(app.asked_for_more().is_empty(), "nothing loads twice");

    app.press_filter("Show only artists");
    assert_eq!(search.get_note(), "No results of this kind match \"moss\".");
    assert!(app.asked_for_more().is_empty());
}

#[test]
fn a_new_search_keeps_the_filter() {
    let app = harness();
    app.search_moss();
    app.press_filter("Show only albums");
    app.sent();
    let search = app.window.global::<Search>();
    search.invoke_accepted("fern".into());
    app.found("fern", results(0..3, 4..7));

    assert_eq!(search.get_finding(), Finding::Albums);
    assert_eq!(search.get_all_cards().row_count(), 3);
    // An answer for the earlier search doesn't change the page.
    app.more_arrives(SearchKind::Albums, results(0..0, 10..12), None);
    assert_eq!(search.get_all_cards().row_count(), 3);
}

#[test]
fn a_failed_page_of_results_can_be_tried_again() {
    let app = harness();
    app.search_moss();
    app.press_filter("Show only songs");
    app.sent();
    app.ui.event(Event::FoundMore {
        text: "moss".into(),
        kind: SearchKind::Songs,
        epoch: 0,
        page: Err(AppError::new(ErrorKind::Network, "No connection.")),
    });
    app.settle();
    let search = app.window.global::<Search>();
    assert_eq!(search.get_all_songs().row_count(), 10);

    app.press_filter("Try loading more");
    assert_eq!(app.asked_for_more(), [(SearchKind::Songs, 10)]);
    assert!(!search.get_more_failed());
}
