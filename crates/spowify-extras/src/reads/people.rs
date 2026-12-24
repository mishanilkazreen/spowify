//! Profiles and friend activity.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use futures_util::StreamExt;
use futures_util::stream;
use serde_json::Value;
use spowify_core::model::NamedRef;
use spowify_core::spotify::Profile;

use super::json::{named, number, parse, text};
use crate::error::{Error, Result};
use crate::extras::Connected;
use crate::link::{Call, Link};

/// How many profiles to load at once.
const AT_ONCE: usize = 4;
/// Spotify doesn't say who is listening now, so activity this recent counts as now.
const NOW: Duration = Duration::from_secs(10 * 60);

/// What a friend is listening to, or listened to last.
#[derive(Debug, Clone, PartialEq)]
pub struct Friend {
    pub user: Profile,
    pub track_uri: String,
    pub track_name: String,
    pub artist: Option<NamedRef>,
    pub album: Option<NamedRef>,
    pub image_url: Option<String>,
    /// The playlist, album or artist the song plays from.
    pub context: Option<NamedRef>,
    /// Unix time in ms.
    pub at_ms: u64,
    pub playing_now: bool,
}

/// Runs the loads a few at a time and keeps their order.
pub async fn in_turns<F: Future>(loads: Vec<F>) -> Vec<F::Output> {
    stream::iter(loads).buffered(AT_ONCE).collect().await
}

pub async fn profile(live: &Connected<impl Link>, user: &str) -> Result<Profile> {
    let bytes = live.call(Call::Profile(path_segment(user)?)).await?;
    let found = parse(&bytes)?;
    if !found.is_object() {
        return Err(Error::BadAnswer);
    }
    Ok(Profile {
        id: user.to_owned(),
        name: text(&found, "/name").unwrap_or_else(|| user.to_owned()),
        image_url: text(&found, "/image_url"),
    })
}

/// Escapes a user ID for a request's path. Old accounts have IDs with other characters than
/// letters and digits.
fn path_segment(user: &str) -> Result<String> {
    if user.is_empty() || user.len() > 128 || matches!(user, "." | "..") {
        return Err(Error::InvalidId);
    }
    let escaped: String = url::form_urlencoded::byte_serialize(user.as_bytes()).collect();
    Ok(escaped.replace('+', "%20"))
}

pub async fn friends(live: &Connected<impl Link>) -> Result<Vec<Friend>> {
    let bytes = live.call(Call::Friends).await?;
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let answer = parse(&bytes)?;
    let entries = match answer.get("friends") {
        Some(Value::Array(entries)) => entries.as_slice(),
        // Spotify leaves the list out when there is nobody to show.
        None if answer.is_object() => &[],
        _ => return Err(Error::BadAnswer),
    };
    let mut friends: Vec<Friend> = entries
        .iter()
        .filter_map(|entry| friend(entry, now))
        .collect();
    friends.sort_by_key(|friend| std::cmp::Reverse(friend.at_ms));
    Ok(friends)
}

fn friend(entry: &Value, now: Duration) -> Option<Friend> {
    let user = text(entry, "/user/uri")?;
    let id = user.rsplit(':').next()?.to_owned();
    let at_ms = number(entry, "/timestamp")?;
    let part = |pointer: &str| {
        let name = text(entry, &format!("{pointer}/name"))?;
        Some(named(text(entry, &format!("{pointer}/uri")), name))
    };
    Some(Friend {
        user: Profile {
            name: text(entry, "/user/name").unwrap_or_else(|| id.clone()),
            image_url: text(entry, "/user/imageUrl"),
            id,
        },
        track_uri: text(entry, "/track/uri")?,
        track_name: text(entry, "/track/name")?,
        artist: part("/track/artist"),
        album: part("/track/album"),
        image_url: text(entry, "/track/imageUrl"),
        context: part("/track/context"),
        playing_now: now.saturating_sub(Duration::from_millis(at_ms)) < NOW,
        at_ms,
    })
}
