//! Runs the settings page.

use std::rc::Rc;

use slint::{ComponentHandle, ModelRc, VecModel};
use spowify_core::model::AudioQuality;
use spowify_core::{Normalization, ThemeMode, clean_device_name};

use super::Ui;
use crate::Sort;
use crate::backend::{Command, HelpPage, SystemOptions};
use crate::controller::Request;
use crate::theme::{self, CustomTheme};
use crate::{AppWindow, Options, OutputRow, Theme};

const THEMES: [ThemeMode; 4] = [
    ThemeMode::System,
    ThemeMode::Light,
    ThemeMode::Dark,
    ThemeMode::Custom,
];
const LEVELS: [Normalization; 5] = [
    Normalization::Off,
    Normalization::Quiet,
    Normalization::Normal,
    Normalization::Loud,
    Normalization::Auto,
];
const CACHE_LIMITS: [Option<u32>; 4] = [Some(200), Some(1024), Some(4096), None];

impl Ui {
    pub(super) fn connect_settings(self: &Rc<Self>, window: &AppWindow) {
        let options = window.global::<Options>();
        options.set_gpu_supported(cfg!(feature = "femtovg"));
        options.on_opened(self.on(|ui| ui.send(Request::SystemOptions)));
        options.on_set_theme(self.on_index(|ui, index| {
            if let Some(theme) = chosen(&THEMES, index) {
                ui.change_preferences(|preferences| preferences.theme = theme);
            }
        }));
        let ui = Rc::clone(self);
        options.on_apply_theme(move |json| ui.use_theme(&json));
        options.on_remove_theme(self.on(|ui| ui.remove_theme()));
        let ui = Rc::clone(self);
        options.on_rename(move |name| ui.rename_device(&name));
        options.on_set_output(self.on_value(|ui, id: slint::SharedString| {
            ui.with_window(|window| {
                let options = window.global::<Options>();
                options.set_output(id.clone());
                options.set_output_missing(false);
            });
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
        options.on_open_author(self.on(|ui| ui.run(Command::OpenHelp(HelpPage::Author))));
        options
            .on_open_contributors(self.on(|ui| ui.run(Command::OpenHelp(HelpPage::Contributors))));
    }

    /// Shows the choices that are kept in the preferences.
    pub(super) fn show_options(&self, window: &AppWindow) {
        let preferences = self.preferences.get();
        let options = window.global::<Options>();
        options.set_theme_mode(position(&THEMES, preferences.theme));
        options.set_normalization(position(&LEVELS, preferences.normalization));
        options.set_cache(position(&CACHE_LIMITS, preferences.cache_limit_mb));
        options.set_own_order(preferences.own_order);
        options.set_gpu(preferences.hardware_acceleration);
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
            options.set_output(chosen.into());
            options.set_output_missing(missing);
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

    /// Takes over the saved theme. A theme that can't be read is ignored.
    pub fn apply_custom_theme(&self, json: Option<String>) {
        let Some(json) = json else { return };
        match theme::parse(&json) {
            Ok(theme) => self.keep_theme(json, Some(theme)),
            Err(error) => tracing::warn!(%error, "ignoring the saved theme"),
        }
    }

    /// Saves and applies a pasted theme. Returns false if it can't be read.
    fn use_theme(&self, json: &str) -> bool {
        let theme = match theme::parse(json) {
            Ok(theme) => theme,
            Err(error) => {
                self.with_window(|window| {
                    window.global::<Options>().set_theme_error(error.into());
                });
                return false;
            }
        };
        self.keep_theme(json.to_owned(), Some(theme));
        self.run(Command::SaveTheme(Some(json.to_owned())));
        self.change_preferences(|preferences| preferences.theme = ThemeMode::Custom);
        true
    }

    fn remove_theme(&self) {
        self.change_preferences(|preferences| {
            if preferences.theme == ThemeMode::Custom {
                preferences.theme = ThemeMode::System;
            }
        });
        self.keep_theme(String::new(), None);
        self.run(Command::SaveTheme(None));
    }

    fn keep_theme(&self, json: String, theme: Option<CustomTheme>) {
        self.with_window(|window| {
            let options = window.global::<Options>();
            let name = theme.as_ref().map(|theme| theme.name.as_str());
            options.set_theme_name(name.unwrap_or_default().into());
            options.set_theme_json(json.into());
            options.set_theme_error(Default::default());
        });
        self.custom_theme.replace(theme);
        self.paint_theme();
    }

    /// Sets the app's colours from the chosen theme.
    pub(super) fn paint_theme(&self) {
        let mode = self.preferences.get().theme;
        let custom = self.custom_theme.borrow();
        let custom = custom.as_ref().filter(|_| mode == ThemeMode::Custom);
        self.with_window(|window| {
            let theme = window.global::<Theme>();
            theme.set_mode(match mode {
                ThemeMode::Light => 1,
                ThemeMode::Dark => 2,
                ThemeMode::System | ThemeMode::Custom => 0,
            });
            theme.set_custom(custom.map_or(0, |custom| if custom.dark { 2 } else { 1 }));
            theme.set_own(custom.map_or_else(Default::default, |custom| custom.colors.clone()));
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
