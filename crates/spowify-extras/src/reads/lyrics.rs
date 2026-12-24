//! Spotify's lyrics.

use serde_json::Value;
use spowify_core::lyrics::{Line, Lyrics};

use super::json::{data, list, number, text};
use crate::error::{Error, Result};
use crate::extras::Connected;
use crate::link::{Call, Link};

#[derive(Debug, Clone, PartialEq)]
pub struct SpotifyLyrics {
    pub lyrics: Lyrics,
    /// Who supplied the words, to be shown with them.
    pub provider: Option<String>,
}

pub async fn lyrics(live: &Connected<impl Link>, track: &str) -> Result<SpotifyLyrics> {
    match live.call(Call::Lyrics(track.to_owned())).await {
        Ok(bytes) => parse(&bytes),
        Err(Error::NotFound) => Ok(SpotifyLyrics {
            lyrics: Lyrics::Missing,
            provider: None,
        }),
        Err(error) => Err(error),
    }
}

fn parse(bytes: &[u8]) -> Result<SpotifyLyrics> {
    let found = data(bytes, "/lyrics")?;
    let lines = found["lines"].as_array().ok_or(Error::BadAnswer)?;
    let words = |line: &Value| {
        let words = line["words"].as_str().unwrap_or_default().trim();
        // Spotify marks a break in the singing with a note.
        if words == "\u{266a}" {
            String::new()
        } else {
            words.to_owned()
        }
    };
    let timed: Option<Vec<Line>> = match found["syncType"].as_str() {
        Some("LINE_SYNCED" | "SYLLABLE_SYNCED") => lines
            .iter()
            .map(|line| {
                Some(Line {
                    at_ms: number(line, "/startTimeMs")?,
                    text: words(line),
                })
            })
            .collect(),
        _ => None,
    };
    let lyrics = if list(&found, "/lines").is_empty() {
        Lyrics::Missing
    } else if let Some(timed) = timed {
        Lyrics::Timed(timed)
    } else {
        Lyrics::Plain(lines.iter().map(words).collect())
    };
    let provider = text(&found, "/providerDisplayName").or_else(|| text(&found, "/provider"));
    Ok(SpotifyLyrics { lyrics, provider })
}
