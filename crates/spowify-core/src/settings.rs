//! Loads and saves settings in a plain file. Never store tokens or keys here.

use std::collections::HashSet;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{AppError, ErrorKind, Result};
use crate::spotify::AccountProblem;

const MAX_COMPUTER_NAME: usize = 32;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    pub client_id: Option<String>,
    pub device_name: Option<String>,
    pub preferences: Preferences,
    pub playlist_layout: PlaylistLayout,
    pub extras: ExtrasChoice,
    /// True if the user typed the device name.
    pub device_name_chosen: bool,
    /// The ID of the sound output, or `None` for the system's default.
    pub audio_device: Option<String>,
    /// The one theme that older versions saved, which `load` moves into `themes`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) custom_theme: Option<String>,
    pub themes: Themes,
}

/// The user's own themes.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Themes {
    pub profiles: Vec<ThemeProfile>,
    /// The index of the profile that is used.
    pub selected: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThemeProfile {
    pub name: String,
    pub json: String,
}

/// The size of everything in the window.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Zoom {
    Small,
    #[default]
    Normal,
    Large,
}

/// Which colours the app uses.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ThemeMode {
    #[default]
    System,
    Light,
    Dark,
    /// The selected theme in [`Settings::themes`].
    Custom,
}

/// How much Soloist evens out the volume of songs.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Normalization {
    Off,
    Quiet,
    Normal,
    Loud,
    #[default]
    Auto,
}

/// Whether the user wants the extra features, as chosen during setup.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ExtrasChoice {
    #[default]
    NotAsked,
    Accepted,
    Declined,
}

/// What the user chose in the interface.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Preferences {
    /// The widths of the columns. `None` lets them follow the window.
    pub library_width: Option<f32>,
    pub panel_width: Option<f32>,
    /// Older versions saved `showLyrics: false` without asking, so that name is ignored.
    #[serde(rename = "lyrics")]
    pub show_lyrics: bool,
    /// True if the library shows playlists in the user's own order.
    pub own_order: bool,
    /// True once the user was told that only Spowify knows this order.
    pub order_explained: bool,
    pub player_setup: PlayerSetup,
    /// Why the signed-in account can't be used, until a check passes or the user signs out.
    pub account_problem: Option<AccountProblem>,
    pub theme: ThemeMode,
    pub normalization: Normalization,
    /// The size limit of Soloist's cache. `None` means no limit.
    pub cache_limit_mb: Option<u32>,
    /// Draws on the GPU, in builds that can.
    pub hardware_acceleration: bool,
    /// True if the library shows only pictures.
    pub library_collapsed: bool,
    /// Shows the main areas as separate panels.
    pub contrast: bool,
    pub zoom: Zoom,
    /// Makes rows and gaps smaller.
    pub compact: bool,
    /// Looks for a new version once a day.
    pub check_updates: bool,
    /// When the app last looked by itself, in seconds since 1970.
    pub last_update_check: Option<u64>,
}

/// How far the user got with setting up the player.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PlayerSetup {
    #[default]
    Pending,
    /// The user chose to set it up later.
    Later,
    /// The player has been paired.
    Done,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            library_width: None,
            panel_width: None,
            show_lyrics: true,
            own_order: false,
            order_explained: false,
            player_setup: PlayerSetup::Pending,
            account_problem: None,
            theme: ThemeMode::System,
            normalization: Normalization::Auto,
            cache_limit_mb: Some(1024),
            hardware_acceleration: true,
            library_collapsed: false,
            contrast: false,
            zoom: Zoom::Normal,
            compact: false,
            check_updates: true,
            last_update_check: None,
        }
    }
}

/// The IDs of the playlists the user arranged.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PlaylistLayout {
    pub pinned: Vec<String>,
    pub order: Vec<String>,
}

impl PlaylistLayout {
    pub const MAX_PINNED: usize = 50;
    pub const MAX_ORDERED: usize = 2000;

    /// Removes invalid and repeated IDs, and those past the limits.
    pub(crate) fn cleaned(self) -> Self {
        Self {
            pinned: clean_ids(self.pinned, Self::MAX_PINNED),
            order: clean_ids(self.order, Self::MAX_ORDERED),
        }
    }
}

fn clean_ids(ids: Vec<String>, limit: usize) -> Vec<String> {
    let mut seen = HashSet::new();
    ids.into_iter()
        .filter(|id| crate::spotify::is_id(id) && seen.insert(id.clone()))
        .take(limit)
        .collect()
}

impl Settings {
    /// Loads the settings, or the defaults if the file is missing or damaged.
    pub fn load(path: &Path) -> Self {
        match std::fs::read(path) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .map(Self::upgraded)
                .unwrap_or_else(|error| {
                    tracing::warn!(%error, "ignoring damaged settings");
                    Self::default()
                }),
            Err(error) => {
                if error.kind() != io::ErrorKind::NotFound {
                    tracing::warn!(%error, "could not read settings");
                }
                Self::default()
            }
        }
    }

    /// Moves a theme saved by an older version into the profiles.
    fn upgraded(mut self) -> Self {
        if let Some(json) = self.custom_theme.take()
            && self.themes.profiles.is_empty()
        {
            let name = serde_json::from_str::<serde_json::Value>(&json)
                .ok()
                .and_then(|theme| Some(theme.get("name")?.as_str()?.trim().to_owned()))
                .filter(|name| !name.is_empty())
                .unwrap_or_else(|| "Custom".to_owned());
            self.themes = Themes {
                profiles: vec![ThemeProfile { name, json }],
                selected: 0,
            };
        }
        self
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        write(self, path).map_err(|error| {
            tracing::warn!(%error, "could not save settings");
            AppError::new(ErrorKind::Internal, "Couldn't save your settings.")
        })
    }
}

fn write(settings: &Settings, path: &Path) -> io::Result<()> {
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)?;
    }
    // Write to a second file and rename it, so that the old settings survive a failure.
    let mut partial = PathBuf::from(path);
    partial.set_extension("tmp");
    std::fs::write(&partial, serde_json::to_vec_pretty(settings)?)?;
    std::fs::rename(partial, path)
}

/// Returns a typed device name, trimmed and cut to the longest allowed.
pub fn clean_device_name(name: &str) -> Result<String> {
    let printable: String = name.chars().filter(|c| !c.is_control()).collect();
    let short: String = printable.trim().chars().take(MAX_COMPUTER_NAME).collect();
    let short = short.trim_end();
    if short.is_empty() {
        return Err(AppError::new(
            ErrorKind::InvalidInput,
            "The player needs a name.",
        ));
    }
    Ok(short.to_owned())
}

/// Returns the saved device name, or a new one if an older version generated it.
pub fn device_name(saved: Option<&str>, chosen: bool, computer: &str) -> String {
    if let Some(name) = saved
        && chosen
    {
        return name.to_owned();
    }
    let computer = clean_computer_name(computer);
    match saved {
        Some(name) if computer.is_empty() || !is_generated(name) => name.to_owned(),
        _ if computer.is_empty() => format!("Spowify ({:04x})", rand::random::<u16>()),
        _ => format!("Spowify ({computer})"),
    }
}

/// Checks for "Spowify (12ab)" or "Undertone (12ab)", which older versions generated.
fn is_generated(name: &str) -> bool {
    ["Spowify (", "Undertone ("]
        .iter()
        .find_map(|start| name.strip_prefix(start))
        .and_then(|rest| rest.strip_suffix(')'))
        .is_some_and(|code| {
            code.len() == 4 && code.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        })
}

fn clean_computer_name(name: &str) -> String {
    // macOS adds ".local" to the name.
    let name = name.split('.').next().unwrap_or_default();
    let allowed = |c: &char| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_' | '\'');
    let kept: String = name.chars().filter(allowed).collect();
    let words: Vec<_> = kept.split_whitespace().collect();
    let short: String = words.join(" ").chars().take(MAX_COMPUTER_NAME).collect();
    short.trim_end().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saves_and_loads_and_survives_damage() {
        let folder = std::env::temp_dir().join(format!("spowify-{:x}", rand::random::<u64>()));
        let path = folder.join("settings.json");
        assert_eq!(Settings::load(&path), Settings::default());

        let settings = Settings {
            client_id: Some("abc".into()),
            device_name: Some("Spowify (Desk)".into()),
            preferences: Preferences {
                library_width: Some(300.5),
                panel_width: None,
                show_lyrics: false,
                own_order: true,
                order_explained: true,
                player_setup: PlayerSetup::Later,
                account_problem: Some(AccountProblem::NoPremium),
                theme: ThemeMode::Custom,
                normalization: Normalization::Quiet,
                cache_limit_mb: None,
                hardware_acceleration: false,
                library_collapsed: true,
                contrast: true,
                zoom: Zoom::Large,
                compact: true,
                check_updates: false,
                last_update_check: Some(1_800_000_000),
            },
            playlist_layout: PlaylistLayout {
                pinned: vec!["a".into()],
                order: vec!["b".into(), "a".into()],
            },
            extras: ExtrasChoice::Declined,
            device_name_chosen: true,
            audio_device: Some("{0.0.0}.{abc}".into()),
            custom_theme: None,
            themes: Themes {
                profiles: vec![ThemeProfile {
                    name: "Plum".into(),
                    json: r#"{"base": "dark"}"#.into(),
                }],
                selected: 0,
            },
        };
        settings.save(&path).unwrap();
        assert_eq!(Settings::load(&path), settings);

        // Settings from before a field was added.
        std::fs::write(&path, r#"{"clientId": "abc"}"#).unwrap();
        let older = Settings::load(&path);
        assert_eq!(older.client_id.as_deref(), Some("abc"));
        assert_eq!(older.preferences, Preferences::default());
        assert_eq!(older.extras, ExtrasChoice::NotAsked);

        std::fs::write(
            &path,
            r#"{"preferences": {"panelWidth": 200, "showLyrics": false}}"#,
        )
        .unwrap();
        let older = Settings::load(&path).preferences;
        assert!(older.show_lyrics);
        assert_eq!(older.panel_width, Some(200.0));

        std::fs::write(&path, "{").unwrap();
        assert_eq!(Settings::load(&path), Settings::default());
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn an_older_saved_theme_becomes_a_profile() {
        let load = |json: &str| {
            serde_json::from_str::<Settings>(json)
                .expect("valid")
                .upgraded()
        };
        let older = load(r#"{"customTheme": "{\"name\": \"Plum\", \"base\": \"dark\"}"}"#);
        assert_eq!(older.themes.profiles[0].name, "Plum");
        assert!(older.themes.profiles[0].json.contains("base"));
        assert_eq!(older.custom_theme, None);
        assert!(!older.preferences.library_collapsed);
        assert!(older.preferences.check_updates);

        let unnamed = load(r#"{"customTheme": "{}"}"#);
        assert_eq!(unnamed.themes.profiles[0].name, "Custom");
        let newer =
            load(r#"{"customTheme": "{}", "themes": {"profiles": [{"name": "A", "json": "{}"}]}}"#);
        assert_eq!(newer.themes.profiles.len(), 1);
        assert_eq!(newer.themes.profiles[0].name, "A");
    }

    #[test]
    fn only_generated_device_names_are_replaced() {
        let named = |saved| device_name(saved, false, "Desk");
        for generated in [None, Some("Undertone (da08)"), Some("Spowify (0f3c)")] {
            assert_eq!(named(generated), "Spowify (Desk)");
        }
        for chosen in [
            "Kitchen",
            "Spowify (Kitchen)",
            "Spowify (DA08)",
            "Spowify (da081)",
        ] {
            assert_eq!(named(Some(chosen)), chosen);
        }
        assert_eq!(
            device_name(Some("Spowify (0f3c)"), false, "."),
            "Spowify (0f3c)"
        );
        assert!(is_generated(&device_name(None, false, "")));
        let typed = device_name(Some("Spowify (0f3c)"), true, "Desk");
        assert_eq!(typed, "Spowify (0f3c)");
    }

    #[test]
    fn typed_device_names_are_trimmed_and_short() {
        let cleaned = |name: &str| clean_device_name(name).ok();
        assert_eq!(
            cleaned("  Kitchen \u{1f3b5}\n").as_deref(),
            Some("Kitchen \u{1f3b5}")
        );
        assert_eq!(
            cleaned(&"é".repeat(80)).map(|n| n.chars().count()),
            Some(32)
        );
        for empty in ["", "   ", "\n\t"] {
            assert_eq!(cleaned(empty), None);
        }
    }

    #[test]
    fn computer_names_are_cleaned_and_short() {
        assert_eq!(clean_computer_name("Ann's-Mac.local"), "Ann's-Mac");
        assert_eq!(clean_computer_name(" a\u{202e}\n  (b)\u{1f600} "), "a b");
        assert_eq!(clean_computer_name(&"é".repeat(80)).chars().count(), 32);
    }

    #[test]
    fn playlist_lists_are_cleaned_and_bounded() {
        let layout = PlaylistLayout {
            pinned: ["a", "a", "b/c", "", "b"].map(str::to_owned).to_vec(),
            order: (0..3000).map(|i| format!("p{i}")).collect(),
        }
        .cleaned();

        assert_eq!(layout.pinned, ["a", "b"]);
        assert_eq!(layout.order.len(), PlaylistLayout::MAX_ORDERED);
    }
}
