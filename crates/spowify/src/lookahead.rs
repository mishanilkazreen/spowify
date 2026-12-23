//! Chooses which rows of a scrolling list to prepare before they are visible.

use std::ops::Range;

/// How many screens to prepare in the direction of the scrolling.
const SCREENS: usize = 2;
/// How many rows to prepare on the other side.
const BEHIND: usize = 4;

/// Follows a list as it scrolls. Call [`LookAhead::step`] at a steady pace while it moves.
#[derive(Default)]
pub struct LookAhead {
    first: usize,
    backwards: bool,
}

impl LookAhead {
    /// Returns the rows to prepare, starting with the nearest. Returns `None` if the list moved by
    /// more than half a screen since the last step, because those rows would soon be far away.
    pub fn step(&mut self, visible: &Range<usize>, count: usize) -> Option<Vec<usize>> {
        let moved = visible.start.abs_diff(self.first);
        if moved > 0 {
            self.backwards = visible.start < self.first;
        }
        self.first = visible.start;
        if moved > visible.len() / 2 {
            return None;
        }
        let (after, before) = if self.backwards {
            (BEHIND, SCREENS * visible.len())
        } else {
            (SCREENS * visible.len(), BEHIND)
        };
        let below = visible.end.min(count)..(visible.end + after).min(count);
        let above = (visible.start.saturating_sub(before)..visible.start.min(count)).rev();
        Some(if self.backwards {
            above.chain(below).collect()
        } else {
            below.chain(above).collect()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prepares_two_screens_in_the_direction_of_the_scrolling() {
        let mut ahead = LookAhead::default();

        assert_eq!(ahead.step(&(0..5), 100), Some((5..15).collect()));
        let down = ahead.step(&(2..7), 100).expect("rows");
        assert_eq!(down[..10], (7..17).collect::<Vec<_>>());
        assert_eq!(down[10..], [1, 0]);
        ahead.step(&(50..55), 100);
        let up = ahead.step(&(48..53), 100).expect("rows");
        assert_eq!(up[..3], [47, 46, 45]);
        assert_eq!(up[10..], [53, 54, 55, 56]);
    }

    #[test]
    fn waits_until_a_fast_scroll_slows_down() {
        let mut ahead = LookAhead::default();

        assert_eq!(ahead.step(&(40..50), 500), None);
        assert_eq!(ahead.step(&(80..90), 500), None);
        assert!(ahead.step(&(83..93), 500).is_some());
    }

    #[test]
    fn stays_inside_the_list() {
        let mut ahead = LookAhead::default();

        assert_eq!(ahead.step(&(0..10), 0), Some(Vec::new()));
        assert_eq!(ahead.step(&(0..10), 12), Some(vec![10, 11]));
    }
}
