//! Runs the settings page.

use std::rc::Rc;

use slint::platform::WindowEvent;
use slint::winit_030::WinitWindowAccessor;
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};
use spowify_core::model::AudioQuality;
use spowify_core::{Normalization, ThemeMode, ThemeProfile, Themes, Zoom, clean_device_name};

use super::Ui;
use crate::Sort;
use crate::backend::{Command, HelpPage, SystemOptions};
use crate::controller::Request;
use crate::theme::{self, CustomTheme};
use crate::updates::UpdateState;
use crate::{AppWindow, Options, OutputRow, Theme};

const THEMES: [ThemeMode; 4] = [
    ThemeMode::System,
    ThemeMode::Light,
    ThemeMode::Dark,
    ThemeMode::Custom,
];
const ZOOMS: [Zoom; 3] = [Zoom::Small, Zoom::Normal, Zoom::Large];
const LEVELS: [Normalization; 5] = [
    Normalization::Off,
    Normalization::Quiet,
    Normalization::Normal,
    Normalization::Loud,
    Normalization::Auto,
];
const CACHE_LIMITS: [Option<u32>; 4] = [Some(200), Some(1024), Some(4096), None];
const MAX_THEME_NAME: usize = 32;
const DAY_SECS: u64 = 24 * 60 * 60;
const LICENCES: [&str; 5] = [
    include_str!("../../assets/THIRD-PARTY-NOTICES.txt"),
    "\nFIGTREE TYPEFACE\n",
    include_str!("../../ui/fonts/OFL.txt"),
    "\nLUCIDE ICONS\n",
    include_str!("../../ui/icons/LICENSE"),
];

impl Ui {
    pub(super) fn connect_settings(self: &Rc<Self>, window: &AppWindow) {
        let options = window.global::<Options>();
        options.set_gpu_supported(cfg!(feature = "femtovg"));
        options.set_version(env!("CARGO_PKG_VERSION").into());
        options.on_opened(self.on(|ui| ui.send(Request::SystemOptions)));
        options.on_show_licences(self.on(|ui| ui.show_licences()));
        options.on_set_theme(self.on_index(|ui, index| {
            if let Some(theme) = chosen(&THEMES, index) {
                ui.change_preferences(|preferences| preferences.theme = theme);
            }
        }));
        options.on_select_theme(self.on_index(|ui, index| ui.select_theme(index)));
        options.on_new_theme(self.on(|ui| ui.new_theme()));
        options.on_delete_theme(self.on(|ui| ui.delete_theme()));
        let ui = Rc::clone(self);
        options.on_save_theme(move |json| ui.save_theme(&json));
        let ui = Rc::clone(self);
        options.on_rename_theme(move |name| ui.rename_theme(&name));
        options.on_set_contrast(self.on_value(|ui, contrast: bool| {
            ui.change_preferences(|preferences| preferences.contrast = contrast);
        }));
        options.on_set_compact(self.on_value(|ui, compact: bool| {
            ui.change_preferences(|preferences| preferences.compact = compact);
        }));
        options.on_set_zoom(self.on_index(|ui, index| {
            if let Some(zoom) = chosen(&ZOOMS, index) {
                ui.change_preferences(|preferences| preferences.zoom = zoom);
            }
        }));
        let ui = Rc::clone(self);
        options.on_rename(move |name| ui.rename_device(&name));
        options.on_set_output(self.on_value(|ui, id: SharedString| {
            ui.with_window(|window| show_output(&window.global::<Options>(), &id, false));
            let id = (!id.is_empty()).then(|| id.into());
            ui.run(Command::SetAudioDevice(id));
        }));
        options.on_set_normalization(self.on_index(|ui, index| {
            if let Some(level) = chosen(&LEVELS, index) {
                ui.change_preferences(|preferences| preferences.normalization = level);
            }
        }));
        options.on_set_cache(self.on_index(|ui, index| {
            if let Some(limit) = chosen(&CACHE_LIMITS, index) {
                ui.change_preferences(|preferences| preferences.cache_limit_mb = limit);
            }
        }));
        options.on_set_own_order(self.on_value(|ui, own: bool| {
            let sort = if own { Sort::Own } else { Sort::Spotify };
            ui.change_filter(|filter| filter.sort = sort);
            ui.change_preferences(|preferences| preferences.own_order = own);
        }));
        options.on_set_autostart(self.on_value(|ui, enabled: bool| {
            ui.with_window(|window| window.global::<Options>().set_autostart(enabled));
            ui.run(Command::SetAutostart(enabled));
        }));
        options.on_set_gpu(self.on_value(|ui, enabled: bool| {
            ui.change_preferences(|preferences| preferences.hardware_acceleration = enabled);
        }));
        options.on_set_check_updates(self.on_value(|ui, enabled: bool| {
            ui.change_preferences(|preferences| preferences.check_updates = enabled);
        }));
        options.on_check_update(self.on(|ui| ui.run(Command::CheckForUpdate)));
        options.on_install_update(self.on(|ui| ui.run(Command::InstallUpdate)));
        options.on_open_author(self.on(|ui| ui.run(Command::OpenHelp(HelpPage::Author))));
        options
            .on_open_contributors(self.on(|ui| ui.run(Command::OpenHelp(HelpPage::Contributors))));
    }

    /// Shows the choices that are kept in the preferences.
    pub(super) fn show_options(&self, window: &AppWindow) {
        let preferences = self.preferences.get();
        let options = window.global::<Options>();
        options.set_theme_mode(position(&THEMES, preferences.theme));
        options.set_contrast(preferences.contrast);
        options.set_compact(preferences.compact);
        options.set_zoom(position(&ZOOMS, preferences.zoom));
        options.set_normalization(position(&LEVELS, preferences.normalization));
        options.set_cache(position(&CACHE_LIMITS, preferences.cache_limit_mb));
        options.set_own_order(preferences.own_order);
        options.set_gpu(preferences.hardware_acceleration);
        options.set_check_updates(preferences.check_updates);
    }

    pub(super) fn show_system_options(&self, found: SystemOptions) {
        let chosen = found.audio_device.unwrap_or_default();
        let missing = !chosen.is_empty() && !found.outputs.iter().any(|o| o.id == chosen);
        let outputs: Vec<_> = found
            .outputs
            .into_iter()
            .map(|output| OutputRow {
                id: output.id.into(),
                name: output.name.into(),
            })
            .collect();
        self.with_window(|window| {
            let options = window.global::<Options>();
            options.set_device_name(found.device_name.into());
            options.set_outputs(ModelRc::new(VecModel::from(outputs)));
            show_output(&options, &chosen, missing);
            options.set_autostart_supported(found.autostart.is_some());
            options.set_autostart(found.autostart == Some(true));
        });
    }

    pub(super) fn show_quality(&self, quality: Option<AudioQuality>) {
        let name = match quality {
            Some(AudioQuality::Low) => "Low",
            Some(AudioQuality::Normal) => "Normal",
            Some(AudioQuality::High) => "High",
            Some(AudioQuality::VeryHigh) => "Very high",
            Some(AudioQuality::Lossless) => "Lossless",
            None => "",
        };
        self.with_window(|window| window.global::<Options>().set_quality(name.into()));
    }

    /// Looks for a new version, if that is wanted and wasn't done within a day.
    pub fn check_for_update_if_due(&self, now_secs: u64) {
        let preferences = self.preferences.get();
        let recently = preferences
            .last_update_check
            .is_some_and(|last| now_secs.saturating_sub(last) < DAY_SECS);
        if preferences.check_updates && !recently {
            self.change_preferences(|preferences| preferences.last_update_check = Some(now_secs));
            self.run(Command::CheckForUpdate);
        }
    }

    pub fn show_update(&self, state: &UpdateState) {
        let (status, available, progress) = match state {
            UpdateState::Idle => (String::new(), "", false),
            UpdateState::Checking => ("Checking...".into(), "", true),
            UpdateState::Current => ("You're up to date.".into(), "", false),
            UpdateState::Available(version) => {
                (format!("v{version} is available."), version.as_str(), false)
            }
            UpdateState::Downloading(share) => {
                (format!("Downloading: {:.0}%", share * 100.0), "", true)
            }
            UpdateState::Installing => ("Starting the installer...".into(), "", true),
            UpdateState::Failed(message) => (message.clone(), "", false),
        };
        self.with_window(|window| {
            let options = window.global::<Options>();
            options.set_update_status(status.into());
            options.set_update_version(available.into());
            options.set_update_busy(progress);
        });
        // The installer can't replace the app while it runs.
        if *state == UpdateState::Installing
            && let Err(error) = slint::quit_event_loop()
        {
            tracing::warn!(%error, "could not close the window");
        }
    }

    fn show_licences(&self) {
        let lines: Vec<SharedString> = LICENCES
            .iter()
            .flat_map(|part| part.lines())
            .map(Into::into)
            .collect();
        self.with_window(|window| {
            let options = window.global::<Options>();
            options.set_licence_lines(ModelRc::new(VecModel::from(lines)));
            options.set_licences_open(true);
        });
    }

    /// Takes over the saved themes.
    pub fn apply_themes(&self, themes: Themes) {
        self.themes.replace(themes);
        self.show_themes();
    }

    fn change_themes(&self, change: impl FnOnce(&mut Themes)) {
        let mut themes = self.themes.borrow().clone();
        change(&mut themes);
        self.run(Command::SaveThemes(themes.clone()));
        self.apply_themes(themes);
    }

    /// Lists the themes, loads the selected one into the editor and paints it.
    fn show_themes(&self) {
        let themes = self.themes.borrow();
        let names: Vec<SharedString> = themes
            .profiles
            .iter()
            .map(|profile| (&profile.name).into())
            .collect();
        let selected = selected_theme(&themes);
        self.with_window(|window| {
            let options = window.global::<Options>();
            let index = selected.map(|_| themes.selected);
            options.set_theme_selected(index.and_then(|i| i32::try_from(i).ok()).unwrap_or(-1));
            options.set_theme_names(ModelRc::new(VecModel::from(names)));
            options.set_theme_name(selected.map_or_else(Default::default, |p| (&p.name).into()));
            options.set_theme_json(selected.map_or_else(Default::default, |p| (&p.json).into()));
            options.set_theme_error(Default::default());
            options.set_theme_revision(options.get_theme_revision().wrapping_add(1));
        });
        drop(themes);
        self.paint_theme();
    }

    fn select_theme(&self, index: i32) {
        let Ok(index) = usize::try_from(index) else {
            return;
        };
        self.change_themes(|themes| themes.selected = index);
    }

    fn new_theme(&self) {
        self.change_themes(|themes| {
            let taken = |name: &str| themes.profiles.iter().any(|p| p.name == name);
            let mut name = "My theme".to_owned();
            let mut number = 1;
            while taken(&name) {
                number += 1;
                name = format!("My theme {number}");
            }
            themes.profiles.push(ThemeProfile {
                name,
                json: theme::TEMPLATE.to_owned(),
            });
            themes.selected = themes.profiles.len() - 1;
        });
    }

    /// Returns false if the name is blank.
    fn rename_theme(&self, name: &str) -> bool {
        let name: String = name.trim().chars().take(MAX_THEME_NAME).collect();
        if name.is_empty() {
            self.show_theme_error("Give the theme a name.");
            return false;
        }
        self.change_themes(|themes| {
            if let Some(profile) = themes.profiles.get_mut(themes.selected) {
                profile.name = name;
            }
        });
        true
    }

    fn delete_theme(&self) {
        self.change_themes(|themes| {
            if themes.selected < themes.profiles.len() {
                themes.profiles.remove(themes.selected);
                themes.selected = themes.selected.min(themes.profiles.len().saturating_sub(1));
            }
        });
    }

    /// Saves the editor's text into the selected theme. Returns false if it can't be read.
    fn save_theme(&self, json: &str) -> bool {
        if let Err(error) = theme::parse(json) {
            self.show_theme_error(&error);
            return false;
        }
        self.change_themes(|themes| {
            if let Some(profile) = themes.profiles.get_mut(themes.selected) {
                json.clone_into(&mut profile.json);
            }
        });
        true
    }

    fn show_theme_error(&self, error: &str) {
        self.with_window(|window| window.global::<Options>().set_theme_error(error.into()));
    }

    /// Sets the app's colours from the chosen theme.
    pub(super) fn paint_theme(&self) {
        let mode = self.preferences.get().theme;
        let custom = (mode == ThemeMode::Custom)
            .then(|| self.custom_theme())
            .flatten();
        self.with_window(|window| {
            let theme = window.global::<Theme>();
            theme.set_mode(match mode {
                ThemeMode::Light => 1,
                ThemeMode::Dark => 2,
                ThemeMode::System | ThemeMode::Custom => 0,
            });
            let custom = custom.as_ref();
            theme.set_custom(custom.map_or(0, |custom| if custom.dark { 2 } else { 1 }));
            theme.set_own(custom.map_or_else(Default::default, |custom| custom.colors.clone()));
        });
    }

    /// Reads the selected theme. One that can't be read is ignored.
    fn custom_theme(&self) -> Option<CustomTheme> {
        let themes = self.themes.borrow();
        let profile = selected_theme(&themes)?;
        theme::parse(&profile.json)
            .inspect_err(|error| tracing::warn!(%error, "ignoring the saved theme"))
            .ok()
    }

    /// Scales the window by the chosen zoom, on top of the screen's own scale.
    pub(super) fn keep_zoom(&self) {
        let wanted = zoom_factor(self.preferences.get().zoom);
        self.with_window(|window| {
            let window = window.window();
            let shown = window.scale_factor();
            let screen = window
                .with_winit_window(|window| window.scale_factor() as f32)
                .unwrap_or_else(|| shown / self.zoomed.get());
            self.zoomed.set(wanted);
            let scale = screen * wanted;
            if (scale - shown).abs() < 0.001 {
                return;
            }
            let size = window.size().to_logical(scale);
            window.dispatch_event(WindowEvent::ScaleFactorChanged {
                scale_factor: scale,
            });
            window.dispatch_event(WindowEvent::Resized { size });
        });
    }

    /// Renames the player. Returns false if the name can't be used.
    fn rename_device(&self, name: &str) -> bool {
        let cleaned = clean_device_name(name);
        self.with_window(|window| {
            let options = window.global::<Options>();
            match &cleaned {
                Ok(name) => {
                    options.set_name_error(Default::default());
                    options.set_device_name(name.into());
                }
                Err(error) => options.set_name_error((&error.message).into()),
            }
        });
        let Ok(name) = cleaned else { return false };
        self.run(Command::RenameDevice(name));
        true
    }
}

/// Shows which output is chosen. The first place in the list is the system's default.
fn show_output(options: &Options, id: &str, missing: bool) {
    let mut names = vec![SharedString::from("System default")];
    let mut current = if id.is_empty() { 0 } else { -1 };
    for (index, output) in (1..).zip(slint::Model::iter(&options.get_outputs())) {
        if output.id == id {
            current = index;
        }
        names.push(output.name);
    }
    options.set_output(id.into());
    options.set_output_missing(missing);
    options.set_output_names(ModelRc::new(VecModel::from(names)));
    options.set_output_current(current);
}

fn selected_theme(themes: &Themes) -> Option<&ThemeProfile> {
    themes.profiles.get(themes.selected)
}

fn zoom_factor(zoom: Zoom) -> f32 {
    match zoom {
        Zoom::Small => 0.9,
        Zoom::Normal => 1.0,
        Zoom::Large => 1.15,
    }
}

fn chosen<T: Copy>(choices: &[T], index: i32) -> Option<T> {
    usize::try_from(index)
        .ok()
        .and_then(|index| choices.get(index))
        .copied()
}

/// Returns where a value is among the choices, or -1.
fn position<T: PartialEq>(choices: &[T], value: T) -> i32 {
    let found = choices.iter().position(|choice| *choice == value);
    found
        .and_then(|index| i32::try_from(index).ok())
        .unwrap_or(-1)
}
