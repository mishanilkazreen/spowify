//! The shared code behind the app.

mod app;
mod dev_env;
pub mod error;
pub mod instance;
pub mod lyrics;
pub mod model;
pub mod paths;
pub mod player;
mod settings;
pub mod spotify;

pub use app::{App, SetupStatus};
pub use settings::{ExtrasChoice, PlayerSetup, PlaylistLayout, Preferences};
