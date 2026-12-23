//! Loads and saves settings in a plain file. Never store tokens or keys here.

use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{AppError, ErrorKind, Result};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    pub client_id: Option<String>,
    pub device_name: Option<String>,
    pub preferences: Preferences,
}

/// What the user chose in the interface.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Preferences {
    /// The widths of the columns. `None` lets them follow the window.
    pub library_width: Option<f32>,
    pub panel_width: Option<f32>,
    pub show_lyrics: bool,
}

impl Settings {
    /// Loads the settings. Uses empty ones if the file is missing or damaged, so that the app can
    /// always start.
    pub fn load(path: &Path) -> Self {
        match std::fs::read(path) {
            Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_else(|error| {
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

/// Creates a unique device name, so that two computers can be told apart in Spotify.
pub fn new_device_name() -> String {
    format!("Spowify ({:04x})", rand::random::<u16>())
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
            device_name: Some(new_device_name()),
            preferences: Preferences {
                library_width: Some(300.5),
                panel_width: None,
                show_lyrics: true,
            },
        };
        settings.save(&path).unwrap();
        assert_eq!(Settings::load(&path), settings);

        // Settings from before a field was added.
        std::fs::write(&path, r#"{"clientId": "abc"}"#).unwrap();
        let older = Settings::load(&path);
        assert_eq!(older.client_id.as_deref(), Some("abc"));
        assert_eq!(older.preferences, Preferences::default());

        std::fs::write(&path, "{").unwrap();
        assert_eq!(Settings::load(&path), Settings::default());
        std::fs::remove_dir_all(folder).unwrap();
    }
}
