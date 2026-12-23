//! Works out where a moving line of artist names can stop.

use slint::{ComponentHandle, Model, ModelExt, ModelRc, VecModel};

use crate::{AppWindow, Gliding};

/// Allows for rounding in the layout.
const SLACK: f32 = 0.5;

pub fn connect(window: &AppWindow) {
    let gliding = window.global::<Gliding>();
    gliding.on_places(|count| {
        let count = usize::try_from(count).unwrap_or(0);
        ModelRc::new(VecModel::from(vec![0.0; count]))
    });
    gliding.on_nearest(|starts, position| nearest(&read(&starts), position));
    gliding.on_last_stop(|starts, total, width| last_stop(&read(&starts), total, width));
}

/// Reads the starts so that Slint asks again when one of them changes.
fn read(starts: &ModelRc<f32>) -> Vec<f32> {
    (0..starts.row_count())
        .filter_map(|row| starts.row_data_tracked(row))
        .collect()
}

fn nearest(starts: &[f32], position: f32) -> f32 {
    let away = |start: f32| (start - position).abs();
    let nearest = starts
        .iter()
        .copied()
        .min_by(|a, b| away(*a).total_cmp(&away(*b)));
    nearest.unwrap_or(0.0)
}

/// Returns the start of the first name from which the rest fits in `width`. Returns the last name
/// if that one alone is too wide.
fn last_stop(starts: &[f32], total: f32, width: f32) -> f32 {
    let fits = |start: &&f32| total - **start <= width + SLACK;
    let stop = starts.iter().find(fits).or(starts.last());
    stop.copied().unwrap_or(0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    const STARTS: [f32; 4] = [0.0, 60.0, 130.0, 200.0];

    #[test]
    fn stops_where_the_last_names_fit() {
        assert_eq!(last_stop(&STARTS, 260.0, 135.0), 130.0);
        assert_eq!(last_stop(&STARTS, 260.0, 300.0), 0.0);
        assert_eq!(last_stop(&STARTS, 500.0, 135.0), 200.0);
        assert_eq!(last_stop(&[], 0.0, 135.0), 0.0);
    }

    #[test]
    fn finds_the_nearest_name() {
        assert_eq!(nearest(&STARTS, 80.0), 60.0);
        assert_eq!(nearest(&STARTS, 100.0), 130.0);
        assert_eq!(nearest(&STARTS, 900.0), 200.0);
    }
}
