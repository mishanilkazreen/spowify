//! Tests the media buttons of headphones and keyboards.

use super::*;
use crate::media::{Button, MediaSession, NowPlaying, press};

#[derive(Default, Clone)]
struct Fake(Rc<RefCell<Vec<Option<NowPlaying>>>>);

impl MediaSession for Fake {
    fn show(&mut self, now: Option<&NowPlaying>) {
        self.0.borrow_mut().push(now.cloned());
    }
}

#[test]
fn the_system_is_told_what_plays_and_when_it_pauses() {
    let app = harness();
    app.sign_in();
    let fake = Fake::default();
    app.ui.use_media_session(Some(Box::new(fake.clone())));

    app.ui.player(playing(PlaybackStatus::Playing));
    app.ui.player(playing(PlaybackStatus::Playing));
    app.ui.player(playing(PlaybackStatus::Paused));
    app.ui.player(PlayerState::default());

    let told = fake.0.borrow();
    let states: Vec<_> = told
        .iter()
        .map(|now| now.as_ref().map(|n| n.playing))
        .collect();
    assert_eq!(states, [Some(true), Some(false), None]);
}

#[test]
fn play_and_pause_each_do_only_what_they_say() {
    let app = harness();
    app.sign_in();
    app.ui.player(playing(PlaybackStatus::Playing));
    app.commands();

    press(&app.window, Button::Play);
    assert!(app.commands().is_empty());
    press(&app.window, Button::Pause);
    assert!(matches!(&app.commands()[..], [Command::Pause]));

    app.ui.player(playing(PlaybackStatus::Paused));
    press(&app.window, Button::Pause);
    assert!(app.commands().is_empty());
    press(&app.window, Button::Play);
    press(&app.window, Button::Next);
    press(&app.window, Button::Previous);
    assert!(matches!(
        &app.commands()[..],
        [Command::Resume, Command::Next, Command::Previous]
    ));
}
