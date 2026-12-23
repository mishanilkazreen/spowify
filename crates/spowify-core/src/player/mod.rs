//! Handles playback. The rest of the app only uses the [`Player`] trait and the model types, not
//! Soloist directly.

mod client;
#[cfg(test)]
mod fake;
mod install;
mod process;
mod protocol;
mod update;

use std::future::Future;

use tokio::sync::watch;

use crate::error::Result;
use crate::model::{PlayerState, Queue, RepeatMode, SoloistStatus};

pub use client::Soloist;
pub use install::{Build, parse_build};
pub use process::Config;

/// A player that can be controlled.
///
/// A successful command only means the player accepted it. The watch channels show what actually
/// happened.
pub trait Player: Send + Sync {
    /// Returns the Spotify Connect name, used to find this device in the Web API.
    fn device_name(&self) -> &str;

    fn state(&self) -> watch::Receiver<PlayerState>;
    fn queue_updates(&self) -> watch::Receiver<Queue>;
    fn status(&self) -> watch::Receiver<SoloistStatus>;

    fn resume(&self) -> impl Future<Output = Result<()>> + Send;
    fn pause(&self) -> impl Future<Output = Result<()>> + Send;
    /// Plays a track, episode, album or playlist on this device.
    fn play_uri(&self, uri: &str) -> impl Future<Output = Result<()>> + Send;
    fn skip_next(&self) -> impl Future<Output = Result<()>> + Send;
    fn skip_previous(&self) -> impl Future<Output = Result<()>> + Send;
    fn seek(&self, position_ms: u64) -> impl Future<Output = Result<()>> + Send;
    /// Sets the volume from 0 to 100.
    fn set_volume(&self, volume: u8) -> impl Future<Output = Result<()>> + Send;
    fn set_shuffle(&self, enabled: bool) -> impl Future<Output = Result<()>> + Send;
    fn set_repeat(&self, mode: RepeatMode) -> impl Future<Output = Result<()>> + Send;
    /// Adds a track to the queue. Other URIs aren't supported.
    fn add_to_queue(&self, uri: &str) -> impl Future<Output = Result<()>> + Send;
    /// Asks the player for its current queue.
    fn queue(&self) -> impl Future<Output = Result<Queue>> + Send;
    /// Makes this the active Spotify Connect device.
    fn activate(&self) -> impl Future<Output = Result<()>> + Send;
}
