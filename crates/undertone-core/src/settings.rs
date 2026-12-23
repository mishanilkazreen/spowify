//! Preferences kept in a plain file. Tokens and keys never go here.

use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{AppError, ErrorKind, Result};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    pub client_id: Option<String>,
    pub device_name: Option<String>,
}

impl Settings {
    /// Missing or unreadable settings count as empty, so the app can always start.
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
    // Writing beside the file and renaming keeps the old one intact if this fails.
    let mut partial = PathBuf::from(path);
    partial.set_extension("tmp");
    std::fs::write(&partial, serde_json::to_vec_pretty(settings)?)?;
    std::fs::rename(partial, path)
}

/// Telling two computers apart in Spotify's device list needs a distinct name.
pub fn new_device_name() -> String {
    format!("Undertone ({:04x})", rand::random::<u16>())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saves_and_loads_and_survives_damage() {
        let folder = std::env::temp_dir().join(format!("undertone-{:x}", rand::random::<u64>()));
        let path = folder.join("settings.json");
        assert_eq!(Settings::load(&path), Settings::default());

        let settings = Settings {
            client_id: Some("abc".into()),
            device_name: Some(new_device_name()),
        };
        settings.save(&path).unwrap();
        assert_eq!(Settings::load(&path), settings);

        std::fs::write(&path, "{").unwrap();
        assert_eq!(Settings::load(&path), Settings::default());
        std::fs::remove_dir_all(folder).unwrap();
    }
}
