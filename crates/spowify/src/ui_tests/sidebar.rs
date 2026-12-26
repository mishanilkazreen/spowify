//! Tests folding the library to only its pictures.

use super::*;

const EDGE: &str = "Width of the library";

fn folded(app: &Harness) -> bool {
    app.window.global::<ColumnWidths>().get_folded()
}

fn width(app: &Harness) -> f32 {
    let edge = app.element(EDGE);
    edge.accessible_value()
        .and_then(|value| value.parse().ok())
        .expect("a width")
}

fn drag_edge_to(app: &Harness, x: f32) {
    let edge = app.element(EDGE);
    let from = centre(&edge);
    let to = LogicalPosition::new(x, from.y);
    app.drag(from, to);
    app.drop_at(to);
}

fn saved_folded(commands: &[Command]) -> Option<bool> {
    commands.iter().rev().find_map(|command| match command {
        Command::SavePreferences(preferences) => Some(preferences.library_collapsed),
        _ => None,
    })
}

#[test]
fn dragging_under_the_least_width_folds_the_library() {
    let app = harness();
    app.load_library();
    app.wait(100);
    app.commands();

    drag_edge_to(&app, 190.0);
    assert!(!folded(&app));
    assert_eq!(width(&app), 216.0);

    drag_edge_to(&app, 150.0);
    assert!(folded(&app));
    assert_eq!(width(&app), 76.0);
    assert_eq!(saved_folded(&app.commands()), Some(true));
    app.element("Your Library");
    app.element("New playlist");
    assert_eq!(
        ElementHandle::find_by_accessible_label(&app.window, "Search your library").count(),
        0
    );

    // A narrow drag leaves it folded.
    drag_edge_to(&app, 150.0);
    assert_eq!(width(&app), 76.0);

    drag_edge_to(&app, 200.0);
    assert!(!folded(&app));
    assert_eq!(width(&app), 216.0);
    assert_eq!(saved_folded(&app.commands()), Some(false));
}

#[test]
fn keys_fold_and_the_saved_state_comes_back() {
    let app = harness();
    app.load_library();
    app.ui.apply_preferences(Preferences {
        library_collapsed: true,
        player_setup: PlayerSetup::Done,
        ..Preferences::default()
    });
    app.wait(100);
    assert_eq!(width(&app), 76.0);
    app.commands();

    app.element(EDGE).invoke_accessible_increment_action();
    app.wait(100);
    assert_eq!(width(&app), 216.0);
    app.element(EDGE).invoke_accessible_decrement_action();
    app.wait(100);
    assert!(folded(&app));
    assert_eq!(saved_folded(&app.commands()), Some(true));

    app.element("Your Library")
        .invoke_accessible_default_action();
    assert!(!folded(&app));
}
