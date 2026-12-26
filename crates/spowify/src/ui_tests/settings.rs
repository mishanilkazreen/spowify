use i_slint_backend_testing::AccessibleRole;
use slint::Color;

use super::*;
use crate::Options;
use crate::backend::{HelpPage, SystemOptions};
use crate::updates::UpdateState;
use spowify_core::player::AudioOutput;
use spowify_core::{ThemeMode, Themes};

const PLUM: &str = r##"{"name": "Plum", "base": "dark", "colors": {"accent": "#c678dd"}}"##;

fn open_settings() -> Harness {
    let app = harness();
    // Tall enough to hold every section, because elements out of view can't be found.
    app.window
        .window()
        .set_size(LogicalSize::new(1280.0, 3_000.0));
    app.sign_in();
    app.sent();
    app.window
        .global::<Nav>()
        .invoke_open(crate::Page::Settings);
    app.wait(400);
    app
}

/// Returns the controls with a label, leaving out texts that repeat it.
fn controls(app: &Harness, label: &str) -> Vec<ElementHandle> {
    ElementHandle::find_by_accessible_label(&app.window, label)
        .filter(|element| element.accessible_role() != Some(AccessibleRole::Text))
        .collect()
}

fn activate(app: &Harness, label: &str) {
    controls(app, label)
        .first()
        .unwrap_or_else(|| panic!("nothing is labelled {label:?}"))
        .invoke_accessible_default_action();
}

fn saved_theme(commands: &[Command]) -> Option<ThemeMode> {
    commands.iter().find_map(|command| match command {
        Command::SavePreferences(preferences) => Some(preferences.theme),
        _ => None,
    })
}

#[test]
fn the_sections_are_listed_and_the_computer_is_asked_about_itself() {
    let app = open_settings();

    let asked = app.sent();
    assert!(asked.iter().any(|r| matches!(r, Request::SystemOptions)));
    for section in [
        "Account", "Display", "Player", "Library", "System", "Storage", "About",
    ] {
        app.element(&format!("Jump to {section}"));
    }
    for control in [
        "Sign out",
        "Theme: System",
        "New player name",
        "Volume levelling",
        "Show lyrics",
        "Player cache",
        "Check for updates",
        "Made by Mishanil",
    ] {
        app.element(control);
    }
    // Nothing is offered until the computer says it can.
    let absent = |label| ElementHandle::find_by_accessible_label(&app.window, label).count();
    assert_eq!(absent("Open Spowify when you sign in"), 0);
    assert_eq!(absent("Sound output"), 0);
}

#[test]
fn a_link_in_the_list_scrolls_to_its_section() {
    let app = open_settings();
    app.window
        .window()
        .set_size(LogicalSize::new(1280.0, 820.0));
    app.wait(100);
    let version = format!("Spowify {}", env!("CARGO_PKG_VERSION"));
    let shown = || ElementHandle::find_by_accessible_label(&app.window, &version).count();
    assert_eq!(shown(), 0);

    activate(&app, "Jump to About");
    app.wait(100);

    assert_eq!(shown(), 1);
}

#[test]
fn a_theme_is_picked_and_saved() {
    let app = open_settings();

    activate(&app, "Theme: Light");
    assert!(!app.window.global::<Theme>().get_dark());
    assert_eq!(saved_theme(&app.commands()), Some(ThemeMode::Light));

    activate(&app, "Theme: Dark");
    assert!(app.window.global::<Theme>().get_dark());
    assert_eq!(saved_theme(&app.commands()), Some(ThemeMode::Dark));
}

fn saved_themes(commands: &[Command]) -> Option<&Themes> {
    commands.iter().find_map(|command| match command {
        Command::SaveThemes(themes) => Some(themes),
        _ => None,
    })
}

#[test]
fn the_editor_only_shows_for_custom_themes() {
    let app = open_settings();
    assert_eq!(controls(&app, "New theme").len(), 0);

    activate(&app, "Theme: Custom");
    app.wait(100);

    assert_eq!(controls(&app, "New theme").len(), 1);
    assert_eq!(saved_theme(&app.commands()), Some(ThemeMode::Custom));
}

#[test]
fn themes_are_made_edited_renamed_and_deleted() {
    let app = open_settings();
    let theme = app.window.global::<Theme>();
    let options = app.window.global::<Options>();
    let usual = theme.get_accent();
    activate(&app, "Theme: Custom");
    app.wait(100);
    app.commands();

    activate(&app, "New theme");
    app.wait(100);
    let commands = app.commands();
    let themes = saved_themes(&commands).expect("saved");
    assert_eq!(themes.profiles[0].name, "My theme");
    assert_eq!(themes.profiles[0].json, crate::theme::TEMPLATE);
    let editor = app.element("Theme JSON");
    assert_eq!(
        editor.accessible_value().expect("text"),
        crate::theme::TEMPLATE
    );

    editor.set_accessible_value(r#"{"base": "dark", "colors": {"sky": 1}}"#);
    activate(&app, "Save theme");
    assert!(options.get_theme_error().contains("\"sky\""));
    assert!(app.commands().is_empty());

    app.element("Theme JSON").set_accessible_value(PLUM);
    activate(&app, "Save theme");
    app.wait(100);
    let plum = Color::from_rgb_u8(0xc6, 0x78, 0xdd);
    assert_eq!(theme.get_accent(), plum);
    assert_eq!(options.get_theme_error(), "");

    activate(&app, "New theme");
    app.wait(100);
    assert_eq!(theme.get_accent(), usual, "the new theme is selected");
    activate(&app, "My theme");
    app.wait(100);
    assert_eq!(theme.get_accent(), plum);
    app.commands();

    app.element("Theme name").set_accessible_value("  Plum  ");
    activate(&app, "Rename theme");
    app.wait(100);
    let commands = app.commands();
    let themes = saved_themes(&commands).expect("saved");
    assert_eq!(themes.profiles[0].name, "Plum");
    assert_eq!(themes.profiles.len(), 2);

    activate(&app, "Delete theme");
    app.wait(100);
    activate(&app, "Delete theme");
    app.wait(100);
    let commands = app.commands();
    assert!(
        commands
            .iter()
            .any(|c| matches!(c, Command::SaveThemes(t) if t.profiles.is_empty()))
    );
    assert_eq!(theme.get_accent(), usual);
}

#[test]
fn contrast_compact_and_zoom_apply_at_once() {
    let app = open_settings();
    let theme = app.window.global::<Theme>();
    let row = theme.get_row_height();
    let window = app.window.window();
    let scale = window.scale_factor();

    activate(&app, "Contrast mode");
    assert!(theme.get_contrast());
    assert_ne!(theme.get_outer(), theme.get_background());
    activate(&app, "Compact");
    assert!(theme.get_row_height() < row);
    activate(&app, "Zoom: Large");
    assert!((window.scale_factor() - scale * 1.15).abs() < 0.001);
    activate(&app, "Zoom: Small");
    assert!((window.scale_factor() - scale * 0.9).abs() < 0.001);
    activate(&app, "Zoom: Normal");
    assert!((window.scale_factor() - scale).abs() < 0.001);

    let saved = app.commands();
    assert!(matches!(
        saved.last(),
        Some(Command::SavePreferences(p)) if p.contrast && p.compact
    ));
}

#[test]
fn a_dropdown_is_worked_with_the_keyboard() {
    let app = open_settings();
    app.commands();

    activate(&app, "Volume levelling");
    app.wait(400);
    app.press(Key::UpArrow);
    app.press(Key::UpArrow);
    app.press(Key::Return);
    app.wait(100);

    assert!(matches!(
        &app.commands()[..],
        [Command::SavePreferences(p)] if p.normalization == spowify_core::Normalization::Normal
    ));
}

#[test]
fn the_audio_quality_is_only_shown() {
    let app = open_settings();
    let quality = controls(&app, "Audio quality").remove(0);
    assert_eq!(quality.accessible_enabled(), Some(false));

    quality.invoke_accessible_default_action();
    app.wait(400);

    assert_eq!(
        ElementHandle::find_by_accessible_label(&app.window, "Audio quality: Set in Spotify")
            .count(),
        0
    );
}

#[test]
fn a_newer_version_is_offered_and_installed_on_request() {
    let app = open_settings();
    app.commands();

    activate(&app, "Check for updates");
    app.ui.show_update(&UpdateState::Available("9.0.0".into()));
    app.wait(100);
    activate(&app, "Update to v9.0.0");

    assert!(matches!(
        &app.commands()[..],
        [Command::CheckForUpdate, Command::InstallUpdate]
    ));
}

#[test]
fn updates_are_looked_for_once_a_day_unless_turned_off() {
    let app = harness();
    let checked = |app: &Harness| {
        app.commands()
            .iter()
            .filter(|c| matches!(c, Command::CheckForUpdate))
            .count()
    };
    app.sent();

    app.ui.check_for_update_if_due(1_000_000);
    app.ui.check_for_update_if_due(1_000_100);
    assert_eq!(checked(&app), 1);
    app.ui.check_for_update_if_due(1_000_000 + 86_400);
    assert_eq!(checked(&app), 1);

    app.ui.apply_preferences(Preferences {
        check_updates: false,
        ..Preferences::default()
    });
    app.ui.check_for_update_if_due(9_000_000);
    assert_eq!(checked(&app), 0);
}

#[test]
fn the_player_is_renamed() {
    let app = open_settings();
    let name = app.element("New player name");

    name.set_accessible_value("   ");
    activate(&app, "Rename");
    assert!(app.commands().is_empty());
    assert!(!app.window.global::<Options>().get_name_error().is_empty());

    name.set_accessible_value("  Kitchen  ");
    activate(&app, "Rename");
    let commands = app.commands();
    assert!(matches!(&commands[..], [Command::RenameDevice(name)] if name == "Kitchen"));
    assert_eq!(app.window.global::<Options>().get_name_error(), "");
}

#[test]
fn the_computers_options_are_shown_and_changed() {
    let app = open_settings();
    app.ui.event(Event::SystemOptions(SystemOptions {
        device_name: "Desk".into(),
        outputs: vec![AudioOutput {
            id: "dac".into(),
            name: "USB DAC".into(),
        }],
        audio_device: Some("gone".into()),
        autostart: Some(false),
    }));
    app.wait(100);
    assert!(app.window.global::<Options>().get_output_missing());

    activate(&app, "Sound output");
    app.wait(400);
    activate(&app, "Sound output: USB DAC");
    app.wait(100);
    activate(&app, "Volume levelling");
    app.wait(400);
    activate(&app, "Volume levelling: Quiet");
    activate(&app, "Open Spowify when you sign in");
    activate(&app, "Made by Mishanil");

    let commands = app.commands();
    assert!(matches!(
        &commands[..],
        [
            Command::SetAudioDevice(Some(id)),
            Command::SavePreferences(preferences),
            Command::SetAutostart(true),
            Command::OpenHelp(HelpPage::Author),
        ] if id == "dac" && preferences.normalization == spowify_core::Normalization::Quiet
    ));
}

#[test]
fn the_licences_open_from_about_and_close_again() {
    let app = open_settings();

    activate(&app, "Open-source licences");

    let options = app.window.global::<Options>();
    assert!(options.get_licences_open());
    let lines: Vec<_> = options.get_licence_lines().iter().collect();
    for wanted in ["SLINT", "RUST LIBRARIES", "FIGTREE TYPEFACE", "ISC License"] {
        assert!(
            lines.iter().any(|line| line == wanted),
            "{wanted} is missing"
        );
    }

    activate(&app, "Back to settings");

    assert!(!options.get_licences_open());
    assert_eq!(options.get_licence_lines().row_count(), 0);
}
