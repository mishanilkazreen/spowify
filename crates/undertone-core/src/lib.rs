//! Everything Undertone does apart from drawing its interface.

mod app;
mod dev_env;
pub mod error;
pub mod instance;
pub mod model;
pub mod paths;
pub mod player;
mod settings;
pub mod spotify;

pub use app::{App, SetupStatus};
