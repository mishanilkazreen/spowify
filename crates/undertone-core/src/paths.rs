//! Where the app keeps its files.

use std::path::PathBuf;

/// The folder name under the system's config and data folders. Changing it would
/// lose users' settings and pairing.
const IDENTIFIER: &str = "app.undertone.desktop";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Paths {
    pub config_dir: PathBuf,
    pub local_data_dir: PathBuf,
}

impl Paths {
    /// The same folders Tauri's `app_config_dir` and `app_local_data_dir` give.
    /// `None` if the system reports no home folder.
    #[must_use]
    pub fn standard() -> Option<Self> {
        Some(Self {
            config_dir: dirs::config_dir()?.join(IDENTIFIER),
            local_data_dir: dirs::data_local_dir()?.join(IDENTIFIER),
        })
    }

    pub(crate) fn settings_file(&self) -> PathBuf {
        self.config_dir.join("settings.json")
    }

    pub(crate) fn soloist_folder(&self) -> PathBuf {
        self.local_data_dir.join("soloist")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn standard_folders_stay_where_earlier_versions_put_them() {
        let paths = Paths::standard().expect("home folder");

        assert!(paths.config_dir.ends_with("app.undertone.desktop"));
        assert!(paths.local_data_dir.ends_with("app.undertone.desktop"));
        #[cfg(windows)]
        {
            assert!(paths.config_dir.to_string_lossy().contains("Roaming"));
            assert!(paths.local_data_dir.to_string_lossy().contains("Local"));
        }
        assert!(
            paths
                .settings_file()
                .ends_with("app.undertone.desktop/settings.json")
        );
        assert!(
            paths
                .soloist_folder()
                .ends_with("app.undertone.desktop/soloist")
        );
    }
}
