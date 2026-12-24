//! Changes the order and the pins of the playlists in the library.

use std::rc::Rc;

use spowify_core::PlaylistLayout;
use spowify_core::spotify::Card;

use crate::links;

/// Which part of the arrangement a change needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Arranged {
    Pins,
    /// Only shows while the library uses the user's own order.
    Order,
}

pub fn is_pinned(layout: &PlaylistLayout, id: &str) -> bool {
    layout.pinned.iter().any(|pinned| pinned == id)
}

/// Pins a playlist below the other pinned ones, or unpins it.
pub fn set_pinned(layout: &mut PlaylistLayout, id: &str, pinned: bool) {
    layout.pinned.retain(|other| other != id);
    if pinned {
        layout.pinned.push(id.to_owned());
    }
}

/// Moves a playlist in front of row `line` of the library.
///
/// `loose` holds all playlists that aren't pinned, in the order they have now.
pub fn drop_at(
    layout: &mut PlaylistLayout,
    rows: &[Rc<Card>],
    loose: &[Rc<Card>],
    id: &str,
    line: usize,
) -> Arranged {
    let line = line.min(rows.len());
    let on_top = |card: &Rc<Card>| card.uri == links::LIKED || is_pinned(layout, &card.id);
    let above = rows[..line].iter().rfind(|card| card.id != id);
    let below = rows[line..].iter().find(|card| card.id != id);
    let stays_pinned = is_pinned(layout, id) && above.is_none_or(on_top);
    if stays_pinned || below.is_some_and(on_top) {
        let below_liked = below.is_some_and(|card| card.uri == links::LIKED);
        layout.pinned.retain(|other| other != id);
        let place = below.and_then(|below| layout.pinned.iter().position(|p| *p == below.id));
        let end = if below_liked { 0 } else { layout.pinned.len() };
        layout.pinned.insert(place.unwrap_or(end), id.to_owned());
        return Arranged::Pins;
    }

    layout.pinned.retain(|other| other != id);
    let mut order = ids(loose);
    order.retain(|other| other != id);
    let place_of = |card: &Rc<Card>| order.iter().position(|other| *other == card.id);
    let place = rows[line..].iter().find_map(place_of).or_else(|| {
        let above = rows[..line].iter().rev().find_map(place_of);
        above.map(|place| place + 1)
    });
    order.insert(place.unwrap_or(order.len()), id.to_owned());
    keep_order(layout, order);
    Arranged::Order
}

/// Moves a playlist up or down by one. Returns `None` if it is already at the end.
pub fn shift(
    layout: &mut PlaylistLayout,
    loose: &[Rc<Card>],
    id: &str,
    by: i32,
) -> Option<Arranged> {
    if is_pinned(layout, id) {
        swap(&mut layout.pinned, id, by)?;
        return Some(Arranged::Pins);
    }
    let mut order = ids(loose);
    swap(&mut order, id, by)?;
    keep_order(layout, order);
    Some(Arranged::Order)
}

/// Checks whether [`shift`] would move a playlist.
pub fn can_shift(layout: &PlaylistLayout, loose: &[Rc<Card>], id: &str, by: i32) -> bool {
    shift(&mut layout.clone(), loose, id, by).is_some()
}

fn ids(cards: &[Rc<Card>]) -> Vec<String> {
    cards.iter().map(|card| card.id.clone()).collect()
}

fn swap(ids: &mut [String], id: &str, by: i32) -> Option<()> {
    let from = ids.iter().position(|other| other == id)?;
    let to = from.checked_add_signed(by.signum() as isize)?;
    (to < ids.len()).then(|| ids.swap(from, to))
}

/// Saves a new order and keeps the playlists that haven't loaded at the end.
fn keep_order(layout: &mut PlaylistLayout, mut order: Vec<String>) {
    let missing = layout.order.iter().filter(|id| !order.contains(id));
    let missing: Vec<_> = missing.cloned().collect();
    order.extend(missing);
    layout.order = order;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mock::playlist;

    fn cards(numbers: &[u32]) -> Vec<Rc<Card>> {
        numbers.iter().map(|n| Rc::new(playlist(*n))).collect()
    }

    /// Returns the rows of a library whose first playlists are pinned.
    fn rows(numbers: &[u32]) -> Vec<Rc<Card>> {
        let liked = Card {
            uri: links::LIKED.into(),
            id: String::new(),
            ..playlist(99)
        };
        let mut rows = vec![Rc::new(liked)];
        rows.extend(cards(numbers));
        rows
    }

    fn pinned(ids: &[&str]) -> PlaylistLayout {
        PlaylistLayout {
            pinned: ids.iter().map(|id| (*id).to_owned()).collect(),
            order: Vec::new(),
        }
    }

    #[test]
    fn a_dropped_playlist_goes_in_front_of_the_line() {
        let mut layout = PlaylistLayout::default();
        let all = cards(&[0, 1, 2, 3]);

        let change = drop_at(&mut layout, &rows(&[0, 1, 2, 3]), &all, "p3", 2);

        assert_eq!(change, Arranged::Order);
        assert_eq!(layout.order, ["p0", "p3", "p1", "p2"]);
        assert!(layout.pinned.is_empty());

        // Only two of the playlists match a search.
        drop_at(&mut layout, &cards(&[0, 2]), &all, "p0", 2);
        assert_eq!(layout.order, ["p1", "p2", "p0", "p3"]);
    }

    #[test]
    fn a_playlist_dropped_among_the_pinned_ones_is_pinned() {
        let mut layout = pinned(&["p4", "p5"]);
        let (rows, loose) = (rows(&[4, 5, 0, 1]), cards(&[0, 1]));

        assert_eq!(drop_at(&mut layout, &rows, &loose, "p1", 2), Arranged::Pins);
        assert_eq!(layout.pinned, ["p4", "p1", "p5"]);

        layout = pinned(&["p4", "p5"]);
        drop_at(&mut layout, &rows, &loose, "p0", 0);
        assert_eq!(layout.pinned, ["p0", "p4", "p5"]);
    }

    #[test]
    fn the_line_below_the_pinned_ones_keeps_a_playlist_as_it_was() {
        let (rows, loose) = (rows(&[4, 5, 0, 1]), cards(&[0, 1]));
        let mut layout = pinned(&["p4", "p5"]);
        drop_at(&mut layout, &rows, &loose, "p4", 3);
        assert_eq!(layout.pinned, ["p5", "p4"]);

        drop_at(&mut layout, &rows, &loose, "p1", 3);
        assert_eq!(layout.pinned, ["p5", "p4"]);
        assert_eq!(layout.order, ["p1", "p0"]);

        drop_at(&mut layout, &rows, &loose, "p4", 4);
        assert_eq!(layout.pinned, ["p5"]);
        assert_eq!(layout.order, ["p0", "p4", "p1"]);
    }

    #[test]
    fn playlists_move_by_one_and_stop_at_the_ends() {
        let all = cards(&[0, 1, 2]);
        let mut layout = PlaylistLayout {
            pinned: vec!["p7".into(), "p8".into()],
            order: vec!["p2".into(), "p50".into()],
        };

        assert_eq!(shift(&mut layout, &all, "p0", -1), None);
        assert_eq!(shift(&mut layout, &all, "p8", 1), None);
        assert_eq!(shift(&mut layout, &all, "p8", -1), Some(Arranged::Pins));
        assert_eq!(layout.pinned, ["p8", "p7"]);
        assert_eq!(shift(&mut layout, &all, "p0", 1), Some(Arranged::Order));
        assert_eq!(layout.order, ["p1", "p0", "p2", "p50"]);
    }
}
