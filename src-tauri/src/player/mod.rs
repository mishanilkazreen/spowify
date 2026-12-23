//! Playback. The rest of the app sees the [`Player`] trait and the model types;
//! Soloist's process and wire format stay in here.

mod client;
#[cfg(test)]
mod fake;
mod install;
mod process;
mod protocol;

use std::future::Future;

use tokio::sync::watch;

use crate::error::Result;
use crate::model::{PlayerState, Queue, RepeatMode, SoloistStatus};

pub use client::Soloist;
pub use install::{Build, parse_build};
pub use process::{Config, read_build};

/// A playback backend.
///
/// A command succeeding only means the player accepted it. The watch channels
/// change when the player reports what actually happened.
pub trait Player: Send + Sync {
    /// The Connect name, for finding this device in the Web API.
    fn device_name(&self) -> &str;

    fn state(&self) -> watch::Receiver<PlayerState>;
    fn queue_updates(&self) -> watch::Receiver<Queue>;
    fn status(&self) -> watch::Receiver<SoloistStatus>;

    fn resume(&self) -> impl Future<Output = Result<()>> + Send;
    fn pause(&self) -> impl Future<Output = Result<()>> + Send;
    /// Plays a track, episode, album or playlist, taking over as the active device.
    fn play_uri(&self, uri: &str) -> impl Future<Output = Result<()>> + Send;
    fn skip_next(&self) -> impl Future<Output = Result<()>> + Send;
    fn skip_previous(&self) -> impl Future<Output = Result<()>> + Send;
    fn seek(&self, position_ms: u64) -> impl Future<Output = Result<()>> + Send;
    /// `volume` is 0 to 100.
    fn set_volume(&self, volume: u8) -> impl Future<Output = Result<()>> + Send;
    fn set_shuffle(&self, enabled: bool) -> impl Future<Output = Result<()>> + Send;
    fn set_repeat(&self, mode: RepeatMode) -> impl Future<Output = Result<()>> + Send;
    /// Only track URIs can be queued.
    fn add_to_queue(&self, uri: &str) -> impl Future<Output = Result<()>> + Send;
    /// Asks the player for its queue.
    fn queue(&self) -> impl Future<Output = Result<Queue>> + Send;
    /// Makes this the active Connect device.
    fn activate(&self) -> impl Future<Output = Result<()>> + Send;
}
