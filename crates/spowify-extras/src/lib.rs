//! Reads Spotify data that the Web API doesn't give, over a librespot session.
//!
//! The session only reads.

mod approval;
mod cache;
mod error;
mod extras;
mod librespot;
mod link;
mod pathfinder;
mod reads;
mod storage;

#[cfg(test)]
mod testing;

pub use error::{Error, Result};
pub use extras::{ChoiceStore, Extras, Failure, Status};
pub use librespot::Librespot;
pub use reads::{Artist, City, Friend, Home, PopularSong, Source, SpotifyLyrics};
