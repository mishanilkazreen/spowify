//! Filters and sorts the library and the songs in a playlist.

use std::collections::HashMap;
use std::rc::Rc;

use spowify_core::PlaylistLayout;
use spowify_core::spotify::{Card, TrackRow};

use crate::arranging::is_pinned;
use crate::{Kind, Order, Sort};

/// Checks whether `haystack` contains every word of `text`, ignoring case.
pub fn matches(haystack: &str, text: &str) -> bool {
    let haystack = haystack.to_lowercase();
    text.to_lowercase()
        .split_whitespace()
        .all(|word| haystack.contains(word))
}

/// The filter and sort order of the library.
pub struct LibraryFilter {
    pub kind: Kind,
    pub sort: Sort,
    pub text: String,
}

impl Default for LibraryFilter {
    fn default() -> Self {
        Self {
            kind: Kind::All,
            sort: Sort::Spotify,
            text: String::new(),
        }
    }
}

impl LibraryFilter {
    pub fn wants_playlists(&self) -> bool {
        matches!(self.kind, Kind::All | Kind::Playlists | Kind::Mine)
    }

    pub fn wants_albums(&self) -> bool {
        matches!(self.kind, Kind::All | Kind::Albums)
    }

    pub fn wants_artists(&self) -> bool {
        matches!(self.kind, Kind::All | Kind::Artists)
    }

    /// Returns true if every card must be loaded before the filter gives correct results.
    pub fn needs_everything(&self) -> bool {
        self.sort != Sort::Spotify || !self.text.trim().is_empty()
    }

    pub fn shows(&self, name: &str) -> bool {
        matches(name, &self.text)
    }

    /// Returns the matching cards, with the pinned playlists first.
    pub fn apply(
        &self,
        layout: &PlaylistLayout,
        playlists: &[Rc<Card>],
        albums: &[Rc<Card>],
        artists: &[Rc<Card>],
    ) -> Vec<Rc<Card>> {
        let part = |wanted: bool, cards| -> &[Rc<Card>] { if wanted { cards } else { &[] } };
        let playlists = part(self.wants_playlists(), playlists);
        let mut shown = pinned(layout, playlists);
        let on_top = shown.len();
        shown.extend(self.loose(layout, playlists));
        shown.extend_from_slice(part(self.wants_albums(), albums));
        shown.extend_from_slice(part(self.wants_artists(), artists));
        if self.sort == Sort::Name {
            shown[on_top..].sort_by_cached_key(|card| card.name.to_lowercase());
        }
        shown.retain(|card| (self.kind != Kind::Mine || card.owned) && self.shows(&card.name));
        shown
    }

    /// Returns the playlists that aren't pinned, sorted but not filtered.
    pub fn loose(&self, layout: &PlaylistLayout, playlists: &[Rc<Card>]) -> Vec<Rc<Card>> {
        let mut loose: Vec<_> = playlists
            .iter()
            .filter(|card| !is_pinned(layout, &card.id))
            .cloned()
            .collect();
        match self.sort {
            Sort::Spotify => {}
            Sort::Name => loose.sort_by_cached_key(|card| card.name.to_lowercase()),
            Sort::Own => {
                let places: HashMap<_, _> = layout.order.iter().zip(1..).collect();
                // Playlists without a place are new, so they come first.
                loose.sort_by_key(|card| places.get(&card.id).copied().unwrap_or(0));
            }
        }
        loose
    }
}

fn pinned(layout: &PlaylistLayout, playlists: &[Rc<Card>]) -> Vec<Rc<Card>> {
    let find = |id: &String| playlists.iter().find(|card| card.id == *id).cloned();
    layout.pinned.iter().filter_map(find).collect()
}

/// The search text and sort order of a playlist page.
pub struct SongFilter {
    pub order: Order,
    pub text: String,
}

impl Default for SongFilter {
    fn default() -> Self {
        Self {
            order: Order::Playlist,
            text: String::new(),
        }
    }
}

impl SongFilter {
    pub fn needs_everything(&self) -> bool {
        self.order != Order::Playlist || !self.text.trim().is_empty()
    }

    pub fn apply(&self, songs: &[Rc<TrackRow>]) -> Vec<Rc<TrackRow>> {
        let mut shown: Vec<_> = songs
            .iter()
            .filter(|row| self.text.trim().is_empty() || self.shows(row))
            .cloned()
            .collect();
        let album = |row: &TrackRow| row.track.album.as_ref().map(|a| a.name.to_lowercase());
        let artist = |row: &TrackRow| row.track.artists.first().map(|a| a.name.to_lowercase());
        match self.order {
            Order::Playlist => {}
            Order::Title => shown.sort_by_cached_key(|row| row.track.name.to_lowercase()),
            Order::Artist => shown.sort_by_cached_key(|row| artist(row)),
            Order::Album => shown.sort_by_cached_key(|row| album(row)),
            // Spotify's times are all in UTC, so sorting them as text works.
            Order::Added => shown.sort_by(|a, b| b.added_at.cmp(&a.added_at)),
            Order::Length => shown.sort_by_key(|row| row.track.duration_ms),
        }
        shown
    }

    fn shows(&self, row: &TrackRow) -> bool {
        let mut words = row.track.name.clone();
        let artists = row.track.artists.iter().map(|artist| &artist.name);
        for name in artists.chain(row.track.album.as_ref().map(|album| &album.name)) {
            words.push('\n');
            words.push_str(name);
        }
        matches(&words, &self.text)
    }
}

#[cfg(test)]
mod tests {
    use spowify_core::spotify::CardKind;

    use super::*;
    use crate::mock::track_row;

    fn card(kind: CardKind, name: &str, owned: bool) -> Rc<Card> {
        Rc::new(Card {
            kind,
            id: name.into(),
            uri: format!("spotify:x:{name}"),
            name: name.into(),
            subtitle: String::new(),
            image_url: None,
            image_sizes: Vec::new(),
            editable: owned,
            owned,
            song_count: None,
            album_kind: None,
            release_year: None,
            artists: Vec::new(),
            playlist: None,
        })
    }

    fn names(filter: &LibraryFilter) -> Vec<String> {
        names_in(filter, &PlaylistLayout::default())
    }

    fn names_in(filter: &LibraryFilter, layout: &PlaylistLayout) -> Vec<String> {
        let playlists = [
            card(CardKind::Playlist, "Moss", true),
            card(CardKind::Playlist, "birch road", false),
        ];
        let albums = [card(CardKind::Album, "Amber Road", false)];
        let artists = [card(CardKind::Artist, "Cole", false)];
        let shown = filter.apply(layout, &playlists, &albums, &artists);
        shown.iter().map(|card| card.name.clone()).collect()
    }

    #[test]
    fn the_library_shows_one_kind_or_everything() {
        let of = |kind| {
            names(&LibraryFilter {
                kind,
                ..LibraryFilter::default()
            })
        };
        assert_eq!(of(Kind::All), ["Moss", "birch road", "Amber Road", "Cole"]);
        assert_eq!(of(Kind::Playlists), ["Moss", "birch road"]);
        assert_eq!(of(Kind::Mine), ["Moss"]);
        assert_eq!(of(Kind::Albums), ["Amber Road"]);
        assert_eq!(of(Kind::Artists), ["Cole"]);
    }

    #[test]
    fn the_library_sorts_and_searches_whatever_the_case() {
        let mut filter = LibraryFilter {
            sort: Sort::Name,
            ..LibraryFilter::default()
        };
        assert_eq!(names(&filter), ["Amber Road", "birch road", "Cole", "Moss"]);
        assert!(filter.needs_everything());

        filter.text = " ROAD b".into();
        assert_eq!(names(&filter), ["Amber Road", "birch road"]);
        filter.text = "road bir".into();
        assert_eq!(names(&filter), ["birch road"]);
    }

    #[test]
    fn pinned_playlists_stay_on_top_and_new_ones_lead_the_own_order() {
        let mut layout = PlaylistLayout {
            pinned: vec!["gone".into(), "birch road".into()],
            order: Vec::new(),
        };
        let mut filter = LibraryFilter {
            sort: Sort::Name,
            ..LibraryFilter::default()
        };
        assert_eq!(
            names_in(&filter, &layout),
            ["birch road", "Amber Road", "Cole", "Moss"]
        );

        layout.pinned.clear();
        layout.order.push("Moss".into());
        filter.sort = Sort::Own;
        assert_eq!(
            names_in(&filter, &layout),
            ["birch road", "Moss", "Amber Road", "Cole"]
        );
    }

    #[test]
    fn songs_are_found_by_title_artist_or_album() {
        let mut rows: Vec<_> = (0..3).map(track_row).collect();
        rows[1].track.artists[0].name = "Quill".into();
        if let Some(album) = &mut rows[2].track.album {
            album.name = "Quillwort".into();
        }
        let rows: Vec<_> = rows.into_iter().map(Rc::new).collect();
        let filter = SongFilter {
            text: "quill".into(),
            ..SongFilter::default()
        };

        let shown = filter.apply(&rows);

        let positions: Vec<_> = shown.iter().map(|row| row.position).collect();
        assert_eq!(positions, [1, 2]);
    }

    #[test]
    fn songs_can_be_put_in_order() {
        let mut rows: Vec<_> = (0..3).map(track_row).collect();
        for (row, (title, length, added)) in rows.iter_mut().zip([
            ("beta", 3, "2026-01-01T00:00:00Z"),
            ("Alpha", 2, "2026-03-01T00:00:00Z"),
            ("gamma", 1, "2026-02-01T00:00:00Z"),
        ]) {
            row.track.name = title.into();
            row.track.duration_ms = length;
            row.added_at = Some(added.into());
        }
        let rows: Vec<_> = rows.into_iter().map(Rc::new).collect();
        let by = |order| -> Vec<u32> {
            let filter = SongFilter {
                order,
                text: String::new(),
            };
            filter.apply(&rows).iter().map(|row| row.position).collect()
        };

        assert_eq!(by(Order::Playlist), [0, 1, 2]);
        assert_eq!(by(Order::Title), [1, 0, 2]);
        assert_eq!(by(Order::Length), [2, 1, 0]);
        assert_eq!(by(Order::Added), [1, 2, 0]);
    }
}
