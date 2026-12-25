use i_slint_backend_testing::AccessibleRole;
use slint::Color;

use super::*;
use crate::Options;
use crate::backend::{HelpPage, SystemOptions};
use spowify_core::ThemeMode;
use spowify_core::player::AudioOutput;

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

/// Activates a control, skipping texts that repeat its label.
fn activate(app: &Harness, label: &str) {
    ElementHandle::find_by_accessible_label(&app.window, label)
        .find(|element| element.accessible_role() != Some(AccessibleRole::Text))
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
        "Account", "Display", "Player", "Library", "Storage", "About",
    ] {
        app.element(&format!("Jump to {section}"));
    }
    for control in [
        "Sign out",
        "Theme: System",
        "New player name",
        "Volume levelling: Auto",
        "Show lyrics",
        "Player cache: 1 GB",
        "Made by Mishanil",
    ] {
        app.element(control);
    }
    // Nothing is offered until the computer says it can.
    let absent = |label| ElementHandle::find_by_accessible_label(&app.window, label).count();
    assert_eq!(absent("Jump to System"), 0);
    assert_eq!(absent("System default"), 0);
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

#[test]
fn a_pasted_theme_applies_until_it_is_removed() {
    let app = open_settings();
    let theme = app.window.global::<Theme>();
    let options = app.window.global::<Options>();
    let usual = theme.get_accent();

    assert!(!options.invoke_apply_theme(r#"{"base": "dark", "colors": {"sky": 1}}"#.into()));
    assert!(options.get_theme_error().contains("\"sky\""));
    assert!(app.commands().is_empty());

    assert!(options.invoke_apply_theme(PLUM.into()));
    app.wait(100);
    let plum = Color::from_rgb_u8(0xc6, 0x78, 0xdd);
    assert_eq!(theme.get_accent(), plum);
    assert_eq!(theme.get_accent_text(), plum);
    assert_eq!(options.get_theme_error(), "");
    let commands = app.commands();
    assert!(
        commands
            .iter()
            .any(|c| matches!(c, Command::SaveTheme(Some(json)) if json == PLUM))
    );
    assert_eq!(saved_theme(&commands), Some(ThemeMode::Custom));
    app.element("Theme: Plum");

    activate(&app, "Remove theme");
    assert_eq!(theme.get_accent(), usual);
    let commands = app.commands();
    assert!(
        commands
            .iter()
            .any(|c| matches!(c, Command::SaveTheme(None)))
    );
    assert_eq!(saved_theme(&commands), Some(ThemeMode::System));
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

    activate(&app, "USB DAC");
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
