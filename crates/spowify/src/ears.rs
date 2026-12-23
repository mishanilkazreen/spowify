//! Draws the ears of the rabbit in the logo, which fold over when the music stops.

use std::fmt::Write;

const STEPS: usize = 48;
const LENGTH: f32 = 124.0;
const HALF_WIDTH: f32 = 25.0;
/// Where the right ear joins the disc.
const BASE: (f32, f32) = (151.0, 133.0);
const LEAN: f32 = 12.0;
/// How far the tip turns when the ear is folded, in degrees.
const FOLD: f32 = 176.0;
const OUTLINE: usize = 24;

type Point = (f32, f32);

/// Returns an ear as an SVG path in a 256 by 256 box. A `bend` of 0 is up and 1 is folded.
pub fn ear_path(bend: f32, left: bool) -> String {
    let outline = outline(bend).map(|(x, y)| if left { (256.0 - x, y) } else { (x, y) });
    let at = |index: usize| outline[index % OUTLINE];
    let mut path = String::with_capacity(1_200);
    let _ = write!(path, "M{:.1} {:.1}", outline[0].0, outline[0].1);
    // Smooth curves through every point of the outline.
    for index in 0..OUTLINE {
        let (before, from, to, after) = (
            at(index + OUTLINE - 1),
            at(index),
            at(index + 1),
            at(index + 2),
        );
        let first = (
            from.0 + (to.0 - before.0) / 6.0,
            from.1 + (to.1 - before.1) / 6.0,
        );
        let second = (
            to.0 - (after.0 - from.0) / 6.0,
            to.1 - (after.1 - from.1) / 6.0,
        );
        // Writing to a string can't fail.
        let _ = write!(
            path,
            "C{:.1} {:.1} {:.1} {:.1} {:.1} {:.1}",
            first.0, first.1, second.0, second.1, to.0, to.1
        );
    }
    path.push('Z');
    path
}

/// Returns the outline of the right ear, starting at its base.
fn outline(bend: f32) -> [Point; OUTLINE] {
    let (middle, turns) = middle_line(bend);
    std::array::from_fn(|index| {
        let angle = index as f32 * std::f32::consts::PI / 12.0;
        let along = (1.0 - angle.cos()) / 2.0 * STEPS as f32;
        let step = (along as usize).min(STEPS - 1);
        let part = along - step as f32;
        let turn = turns[step] + (turns[step + 1] - turns[step]) * part;
        let width = HALF_WIDTH * angle.sin();
        let (from, to) = (middle[step], middle[step + 1]);
        (
            from.0 + (to.0 - from.0) * part + turn.cos() * width,
            from.1 + (to.1 - from.1) * part + turn.sin() * width,
        )
    })
}

/// Returns the line through the middle of the ear and its direction at each point.
fn middle_line(bend: f32) -> ([Point; STEPS + 1], [f32; STEPS + 1]) {
    let turns: [f32; STEPS + 1] = std::array::from_fn(|index| {
        // The lowest fifth never bends, so that the ear stays joined to the disc.
        let along = ((index as f32 / STEPS as f32 - 0.2) / 0.8).max(0.0);
        let share = if along < 0.3 {
            along * along / 0.51
        } else {
            (0.6 * along - 0.09) / 0.51
        };
        (LEAN + bend * FOLD * share).to_radians()
    });
    let mut middle = [BASE; STEPS + 1];
    let step = LENGTH / STEPS as f32;
    for index in 1..=STEPS {
        let (x, y) = middle[index - 1];
        middle[index] = (x + turns[index].sin() * step, y - turns[index].cos() * step);
    }
    (middle, turns)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_raised_ear_is_the_ellipse_in_the_logo() {
        let icon = include_str!("../../../assets/icon.svg");
        assert!(icon.contains("M 176.89 11.35 A 25 62 12 1 1 151.11 132.65"));
        let centre = ((176.89 + 151.11) / 2.0, (11.35 + 132.65) / 2.0);
        let (sin, cos) = 12_f32.to_radians().sin_cos();

        for (x, y) in outline(0.0) {
            let (x, y) = (x - centre.0, y - centre.1);
            let (across, along) = ((x * cos + y * sin) / 25.0, (y * cos - x * sin) / 62.0);
            let distance = across.hypot(along);
            assert!((distance - 1.0).abs() < 0.03, "{distance}");
        }
    }

    #[test]
    fn the_base_stays_where_it_is_while_the_tip_folds() {
        let (up, folded) = (outline(0.0), outline(1.0));

        // The first and last points of the outline surround the base.
        for index in [0, 1, 2, 3, 21, 22, 23] {
            let (a, b) = (up[index], folded[index]);
            assert!((a.0 - b.0).hypot(a.1 - b.1) < 0.01, "point {index} moved");
        }
        let tip = OUTLINE / 2;
        assert!(folded[tip].1 > up[tip].1 + 50.0);
    }

    #[test]
    fn the_left_ear_mirrors_the_right_one() {
        assert!(ear_path(0.4, false).starts_with("M151.0 133.0C"));
        assert!(ear_path(0.4, true).starts_with("M105.0 133.0C"));
    }
}
