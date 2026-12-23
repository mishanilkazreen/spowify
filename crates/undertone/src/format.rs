//! Times and positions as the interface shows them.

use std::time::{SystemTime, UNIX_EPOCH};

use undertone_core::model::{PlaybackStatus, PlayerState};

/// `m:ss`, or `h:mm:ss` from an hour on.
pub fn clock(ms: u64) -> String {
    let total = ms / 1000;
    let (hours, minutes, seconds) = (total / 3600, total / 60 % 60, total % 60);
    if hours == 0 {
        format!("{minutes}:{seconds:02}")
    } else {
        format!("{hours}:{minutes:02}:{seconds:02}")
    }
}

/// Where playback is now. Soloist reports a position and when it was true.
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
}
