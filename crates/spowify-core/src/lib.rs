//! The shared code behind the app.

mod app;
mod dev_env;
pub mod error;
pub mod instance;
pub mod lyrics;
pub mod model;
pub mod paths;
pub mod player;
pub mod releases;
mod settings;
pub mod spotify;

pub use app::{App, PlayerOptions, SetupStatus, saved_preferences};
pub use settings::{
    ExtrasChoice, Normalization, PlayerSetup, PlaylistLayout, Preferences, ThemeMode, ThemeProfile,
    Themes, Zoom, clean_device_name,
};
