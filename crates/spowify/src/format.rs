//! Formats times and counts as text.

use std::time::{SystemTime, UNIX_EPOCH};

use chrono::{DateTime, Local, TimeZone, Utc};
use spowify_core::model::{PlaybackStatus, PlayerState, RepeatMode};

/// Formats a time as minutes and seconds, with hours if needed.
pub fn clock(ms: u64) -> String {
    let total = ms / 1000;
    let (hours, minutes, seconds) = (total / 3600, total / 60 % 60, total % 60);
    if hours == 0 {
        format!("{minutes}:{seconds:02}")
    } else {
        format!("{hours}:{minutes:02}:{seconds:02}")
    }
}

/// Formats a time as hours and minutes.
pub fn hours_and_minutes(ms: u64) -> String {
    let minutes = (ms / 60_000).max(1);
    match (minutes / 60, minutes % 60) {
        (0, minutes) => format!("{minutes} min"),
        (hours, 0) => format!("{hours} hr"),
        (hours, minutes) => format!("{hours} hr {minutes} min"),
    }
}

pub fn albums(count: u32) -> String {
    match count {
        1 => "1 album".into(),
        count => format!("{count} albums"),
    }
}

/// Formats a number of singles and EPs, which Spotify counts together.
pub fn singles_and_eps(count: u32) -> String {
    match count {
        1 => "1 single or EP".into(),
        count => format!("{count} singles and EPs"),
    }
}

/// Formats a number of songs.
pub fn songs(count: u32) -> String {
    if count == 1 {
        return "1 song".into();
    }
    grouped(count.into()) + " songs"
}

/// Formats a number with commas between the thousands.
pub fn grouped(number: u64) -> String {
    let digits = number.to_string();
    let mut text = String::with_capacity(digits.len() * 4 / 3);
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            text.push(',');
        }
        text.push(digit);
    }
    text
}

pub fn monthly_listeners(count: u64) -> String {
    match count {
        1 => "1 monthly listener".into(),
        count => format!("{} monthly listeners", grouped(count)),
    }
}

/// Formats how long ago a song was played.
pub fn ago<Tz: TimeZone>(played_at: &str, now: &DateTime<Tz>) -> Option<String> {
    let played = DateTime::parse_from_rfc3339(played_at)
        .ok()?
        .with_timezone(&now.timezone());
    let minutes = now.clone().signed_duration_since(&played).num_minutes();
    let days = (now.date_naive() - played.date_naive()).num_days();
    Some(match (days, minutes) {
        (_, ..1) => "Just now".into(),
        (_, 1..60) => format!("{minutes} min"),
        (..=0, _) => format!("{} hr", minutes / 60),
        (1, _) => "Yesterday".into(),
        _ => format!("{days} days"),
    })
}

/// Calculates when each upcoming song starts, in unix ms. Returns `None` if nothing is playing or
/// one song is on repeat.
pub fn start_times(state: &PlayerState, upcoming_ms: &[u64], now_ms: u64) -> Option<Vec<u64>> {
    let track = state.track.as_ref()?;
    if state.status != PlaybackStatus::Playing || state.repeat == RepeatMode::Track {
        return None;
    }
    let mut start = now_ms + (track.duration_ms - position_ms(state, now_ms));
    let times = upcoming_ms.iter().map(|duration| {
        let this = start;
        start += duration;
        this
    });
    Some(times.collect())
}

/// Formats a unix time as hours and minutes in the local time zone.
pub fn wall_clock(unix_ms: u64) -> String {
    i64::try_from(unix_ms)
        .ok()
        .and_then(DateTime::<Utc>::from_timestamp_millis)
        .map(|time| time.with_timezone(&Local).format("%H:%M").to_string())
        .unwrap_or_default()
}

/// Replaces the HTML entities that Spotify puts in playlist descriptions.
pub fn plain_text(html: &str) -> String {
    [
        ("&lt;", "<"),
        ("&gt;", ">"),
        ("&quot;", "\""),
        ("&#x27;", "'"),
        ("&#39;", "'"),
        ("&#x2F;", "/"),
        // Must come last. Otherwise "&amp;lt;" would turn into "<".
        ("&amp;", "&"),
    ]
    .iter()
    .fold(html.to_owned(), |text, (entity, plain)| {
        text.replace(entity, plain)
    })
}

/// Calculates the current position from the last one Soloist reported.
pub fn position_ms(state: &PlayerState, now_ms: u64) -> u64 {
    let elapsed = match state.status {
        PlaybackStatus::Playing => now_ms.saturating_sub(state.position_at),
        _ => 0,
    };
    let position = state.position_ms.saturating_add(elapsed);
    match &state.track {
        Some(track) => position.min(track.duration_ms),
        None => 0,
    }
}

pub fn now_ms() -> u64 {
    let since_epoch = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    u64::try_from(since_epoch.as_millis()).unwrap_or(u64::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mock::track_row;

    #[test]
    fn formats_minutes_and_hours() {
        assert_eq!(clock(0), "0:00");
        assert_eq!(clock(65_999), "1:05");
        assert_eq!(clock(3_661_000), "1:01:01");
    }

    #[test]
    fn the_position_moves_only_while_playing_and_stops_at_the_end() {
        let mut track = track_row(0).track;
        track.duration_ms = 10_000;
        let mut state = PlayerState {
            status: PlaybackStatus::Playing,
            track: Some(track),
            position_ms: 2_000,
            position_at: 100_000,
            ..PlayerState::default()
        };

        assert_eq!(position_ms(&state, 103_000), 5_000);
        assert_eq!(position_ms(&state, 200_000), 10_000);
        state.status = PlaybackStatus::Paused;
        assert_eq!(position_ms(&state, 103_000), 2_000);
        state.track = None;
        assert_eq!(position_ms(&state, 103_000), 0);
    }

    #[test]
    fn writes_counts_and_lengths_in_words() {
        assert_eq!(songs(0), "0 songs");
        assert_eq!(songs(1), "1 song");
        assert_eq!(songs(1_208), "1,208 songs");
        assert_eq!(songs(1_234_567), "1,234,567 songs");
        assert_eq!(hours_and_minutes(20_000), "1 min");
        assert_eq!(hours_and_minutes(185 * 60_000), "3 hr 5 min");
        assert_eq!(hours_and_minutes(120 * 60_000), "2 hr");
    }

    #[test]
    fn says_how_long_ago_by_the_local_calendar() {
        // A time zone two hours ahead of UTC.
        let zone = chrono::FixedOffset::east_opt(2 * 3600).expect("zone");
        let now = zone
            .with_ymd_and_hms(2026, 3, 5, 1, 30, 0)
            .single()
            .expect("time");
        let at = |time: &str| ago(time, &now).expect("a time");

        assert_eq!(at("2026-03-04T23:29:40Z"), "Just now");
        assert_eq!(at("2026-03-04T23:17:59.123Z"), "12 min");
        assert_eq!(at("2026-03-04T22:10:00Z"), "1 hr");
        assert_eq!(at("2026-03-04T21:00:00Z"), "Yesterday");
        assert_eq!(at("2026-03-01T12:00:00Z"), "4 days");
        // A time slightly in the future, because the two clocks can differ.
        assert_eq!(at("2026-03-04T23:31:00Z"), "Just now");
        assert!(ago("soon", &now).is_none());
    }

    #[test]
    fn upcoming_songs_start_when_the_ones_before_them_end() {
        let mut track = track_row(0).track;
        track.duration_ms = 10_000;
        let mut state = PlayerState {
            status: PlaybackStatus::Playing,
            track: Some(track),
            position_ms: 4_000,
            position_at: 100_000,
            ..PlayerState::default()
        };

        let times = start_times(&state, &[3_000, 5_000, 1_000], 101_000);
        assert_eq!(times, Some(vec![106_000, 109_000, 114_000]));
        state.repeat = RepeatMode::Track;
        assert_eq!(start_times(&state, &[3_000], 101_000), None);
        state.repeat = RepeatMode::Off;
        state.status = PlaybackStatus::Paused;
        assert_eq!(start_times(&state, &[3_000], 101_000), None);
    }

    #[test]
    fn unescapes_descriptions_once() {
        assert_eq!(plain_text("Rock &amp; roll &#x27;66"), "Rock & roll '66");
        assert_eq!(plain_text("&amp;lt;"), "&lt;");
    }
}
