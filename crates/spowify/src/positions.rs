//! Moves and removes loaded songs while keeping their positions in Spotify's list correct.

use std::rc::Rc;

use spowify_core::spotify::{PlaylistMove, TrackRow};

/// Moves the row at `from` in front of row `to`, where the number of rows means the end.
///
/// Returns the same move for Spotify, or `None` if nothing would change.
pub fn move_row(rows: &mut Vec<Rc<TrackRow>>, from: usize, to: usize) -> Option<PlaylistMove> {
    if from >= rows.len() || to > rows.len() || to == from || to == from + 1 {
        return None;
    }
    let change = PlaylistMove {
        first: rows[from].position,
        count: 1,
        insert_before: match rows.get(to) {
            Some(row) => row.position,
            None => rows[to - 1].position + 1,
        },
    };
    let row = rows.remove(from);
    let to = if to > from { to - 1 } else { to };
    rows.insert(to, row);

    let target = if change.insert_before > change.first {
        change.insert_before - 1
    } else {
        change.insert_before
    };
    let (low, high) = (from.min(to), from.max(to));
    for (index, row) in rows.iter_mut().enumerate().take(high + 1).skip(low) {
        let position = if index == to {
            target
        } else if change.first < target {
            row.position - 1
        } else {
            row.position + 1
        };
        set_position(row, position);
    }
    Some(change)
}

/// Takes out one row.
pub fn remove_row(rows: &mut Vec<Rc<TrackRow>>, index: usize) -> Option<Rc<TrackRow>> {
    if index >= rows.len() {
        return None;
    }
    let removed = rows.remove(index);
    for row in &mut rows[index..] {
        let position = row.position.saturating_sub(1);
        set_position(row, position);
    }
    Some(removed)
}

/// Puts a removed row back.
pub fn put_back(rows: &mut Vec<Rc<TrackRow>>, index: usize, row: Rc<TrackRow>) {
    let index = index.min(rows.len());
    for row in &mut rows[index..] {
        let position = row.position + 1;
        set_position(row, position);
    }
    rows.insert(index, row);
}

fn set_position(row: &mut Rc<TrackRow>, position: u32) {
    if row.position != position {
        Rc::make_mut(row).position = position;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mock::track_row;

    /// Makes rows for these positions, where a gap stands for an entry that can't be shown.
    fn rows(positions: &[u32]) -> Vec<Rc<TrackRow>> {
        positions.iter().map(|n| Rc::new(track_row(*n))).collect()
    }

    /// Returns each row's song and position.
    fn listed(rows: &[Rc<TrackRow>]) -> Vec<(String, u32)> {
        rows.iter()
            .map(|row| (row.track.uri.replace("spotify:track:m", ""), row.position))
            .collect()
    }

    fn pairs(expected: &[(u32, u32)]) -> Vec<(String, u32)> {
        expected.iter().map(|(n, p)| (n.to_string(), *p)).collect()
    }

    #[test]
    fn moves_down_and_up_past_entries_that_are_not_shown() {
        // Spotify's list also has entries at 1 and 4.
        let mut songs = rows(&[0, 2, 3, 5]);

        let change = move_row(&mut songs, 0, 3).expect("moves");
        assert_eq!((change.first, change.insert_before), (0, 5));
        assert_eq!(listed(&songs), pairs(&[(2, 1), (3, 2), (0, 4), (5, 5)]));

        let change = move_row(&mut songs, 2, 0).expect("moves back");
        assert_eq!((change.first, change.insert_before), (4, 1));
        assert_eq!(listed(&songs), pairs(&[(0, 1), (2, 2), (3, 3), (5, 5)]));
    }

    #[test]
    fn the_end_of_the_loaded_songs_is_a_place_too() {
        let mut songs = rows(&[0, 1, 2]);

        let change = move_row(&mut songs, 0, 3).expect("moves");

        assert_eq!((change.first, change.insert_before), (0, 3));
        assert_eq!(listed(&songs), pairs(&[(1, 0), (2, 1), (0, 2)]));
    }

    #[test]
    fn staying_in_place_is_no_move() {
        let mut songs = rows(&[0, 1, 2]);
        for to in [1, 2, 4] {
            assert_eq!(move_row(&mut songs, 1, to), None);
        }
        assert_eq!(move_row(&mut songs, 3, 0), None);
    }

    #[test]
    fn a_removed_row_can_be_put_back() {
        let mut songs = rows(&[0, 1, 2, 3]);

        let removed = remove_row(&mut songs, 1).expect("a row");
        assert_eq!(listed(&songs), pairs(&[(0, 0), (2, 1), (3, 2)]));

        put_back(&mut songs, 1, removed);
        assert_eq!(listed(&songs), pairs(&[(0, 0), (1, 1), (2, 2), (3, 3)]));
    }
}
