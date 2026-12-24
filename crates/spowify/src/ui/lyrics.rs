//! Shows the lyrics of the playing song.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use slint::{ComponentHandle, ModelRc, SharedString, Timer, TimerMode, VecModel};
use spowify_core::error::Result;
use spowify_core::lyrics::{Line, Lyrics as Found, Song};
use spowify_core::model::{PlaybackStatus, Track};

use super::Ui;
use crate::backend::{Command, FoundLyrics};
use crate::controller::Request;
use crate::format::{now_ms, position_ms};
use crate::{AppWindow, Lyrics, LyricsState as Stage, Nav, Side, links};

#[derive(Default)]
pub struct LyricsState {
    /// The song whose lyrics are shown and what was found.
    found: RefCell<Option<(String, Result<Found>)>>,
    /// The song that is being looked up.
    asked: RefCell<Option<String>>,
    /// Runs until the next line starts.
    next_line: Timer,
}

impl LyricsState {
    fn has(&self, uri: &str) -> bool {
        let found = self.found.borrow();
        found.as_ref().is_some_and(|(shown, _)| shown == uri)
    }
}

impl Ui {
    pub(super) fn connect_lyrics(self: &Rc<Self>, window: &AppWindow) {
        let lyrics = window.global::<Lyrics>();
        lyrics.on_refresh(self.on(|ui| ui.show_lyrics()));
        lyrics.on_retry(self.on(|ui| {
            ui.lyrics.found.take();
            ui.show_lyrics();
        }));
        lyrics.on_enable(self.on_value(|ui, enabled: bool| {
            ui.change_preferences(|preferences| preferences.show_lyrics = enabled);
            ui.lyrics.found.take();
            ui.show_lyrics();
        }));
        lyrics.on_seek(self.on_index(|ui, index| ui.seek_to_line(index)));
    }

    /// Shows the lyrics of the playing song and looks them up if needed.
    pub(super) fn show_lyrics(&self) {
        if !self.lyrics_visible() {
            return self.lyrics.next_line.stop();
        }
        let song = {
            let player = self.player.borrow();
            let track = player.track.as_ref();
            track.map(|track| (track.uri.clone(), song(track)))
        };
        let Some((uri, song)) = song else {
            self.lyrics.found.take();
            return self.show_stage(Stage::Hidden, "", Vec::new());
        };
        if self.lyrics.has(&uri) {
            return self.follow_lyrics();
        }
        self.lyrics.next_line.stop();
        if !links::is_song(&uri) {
            return self.show_found(uri, Ok(FoundLyrics::from_lrclib(Found::Missing)));
        }
        self.show_stage(Stage::Loading, "Looking for lyrics...", Vec::new());
        // The answer for the last song starts the next lookup.
        if self.lyrics.asked.borrow().is_none() {
            *self.lyrics.asked.borrow_mut() = Some(uri.clone());
            self.send(Request::Lyrics { uri, song });
        }
    }

    pub(super) fn lyrics_arrived(&self, uri: String, found: Result<FoundLyrics>) {
        self.lyrics.asked.take();
        let is_playing = self.shared.song.borrow().as_deref() == Some(&uri);
        if is_playing && self.preferences.get().show_lyrics {
            self.show_found(uri, found);
        } else {
            self.show_lyrics();
        }
    }

    fn show_found(&self, uri: String, found: Result<FoundLyrics>) {
        let found = found.map(|found| {
            self.with_window(|window| {
                window.global::<Lyrics>().set_credit(found.credit.into());
            });
            found.lyrics
        });
        match &found {
            Ok(Found::Timed(lines)) => {
                let lines = lines.iter().map(|line| (&line.text).into());
                self.show_stage(Stage::Timed, "", lines.collect());
            }
            Ok(Found::Plain(lines)) => {
                self.show_stage(Stage::Plain, "", lines.iter().map(Into::into).collect());
            }
            Ok(Found::Instrumental) => {
                self.show_stage(Stage::Missing, "This song is instrumental.", Vec::new());
            }
            Ok(Found::Missing) => {
                self.show_stage(Stage::Missing, "No lyrics found for this song.", Vec::new());
            }
            Err(error) => self.show_stage(Stage::Failed, &error.message, Vec::new()),
        }
        *self.lyrics.found.borrow_mut() = Some((uri, found));
        self.follow_lyrics();
    }

    fn show_stage(&self, stage: Stage, note: &str, lines: Vec<SharedString>) {
        self.with_window(|window| {
            let lyrics = window.global::<Lyrics>();
            lyrics.set_state(stage);
            lyrics.set_note(note.into());
            lyrics.set_current(-1);
            lyrics.set_lines(ModelRc::new(VecModel::from(lines)));
        });
    }

    /// Marks the line being sung and wakes up again when the next one starts.
    fn follow_lyrics(&self) {
        self.lyrics.next_line.stop();
        let found = self.lyrics.found.borrow();
        let Some((_, Ok(Found::Timed(lines)))) = &*found else {
            return;
        };
        let player = self.player.borrow();
        let position = position_ms(&player, now_ms());
        let started = started(lines, position);
        self.with_window(|window| {
            let current = i32::try_from(started).unwrap_or(0) - 1;
            window.global::<Lyrics>().set_current(current);
        });
        let Some(next) = lines.get(started) else {
            return;
        };
        if player.status != PlaybackStatus::Playing {
            return;
        }
        let window = self.window.clone();
        let wait = Duration::from_millis(next.at_ms - position);
        self.lyrics
            .next_line
            .start(TimerMode::SingleShot, wait, move || {
                if let Some(window) = window.upgrade() {
                    window.global::<Lyrics>().invoke_refresh();
                }
            });
    }

    fn seek_to_line(&self, index: i32) {
        let found = self.lyrics.found.borrow();
        let Some((_, Ok(Found::Timed(lines)))) = &*found else {
            return;
        };
        let line = usize::try_from(index).ok().and_then(|i| lines.get(i));
        if let Some(line) = line {
            self.run(Command::Seek(line.at_ms));
        }
    }

    fn lyrics_visible(&self) -> bool {
        let mut visible = false;
        self.with_window(|window| {
            let panel = window.global::<Nav>().get_side() == Side::NowPlaying;
            visible = panel || window.global::<Lyrics>().get_open();
        });
        visible && self.preferences.get().show_lyrics
    }
}

/// Counts the lines that have started.
fn started(lines: &[Line], position_ms: u64) -> usize {
    lines.partition_point(|line| line.at_ms <= position_ms)
}

fn song(track: &Track) -> Song {
    let artist = track.artists.first().map(|artist| artist.name.clone());
    let album = track.album.as_ref().map(|album| album.name.clone());
    Song {
        title: track.name.clone(),
        artist: artist.unwrap_or_default(),
        album: album.unwrap_or_default(),
        duration_ms: track.duration_ms,
    }
}
