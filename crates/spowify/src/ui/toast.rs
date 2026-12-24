//! Shows short messages above the player bar.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use slint::{ComponentHandle, SharedString, Timer, TimerMode};
use spowify_core::error::{AppError, ErrorKind};
use spowify_core::spotify::AccountProblem;

use super::Ui;
use crate::{AppWindow, Toast};

const SHOWN_FOR: Duration = Duration::from_secs(3);
/// How long not to repeat a limit's message if Spotify doesn't say when it ends.
const LIMIT: Duration = Duration::from_secs(60);
/// Leaves time to reach the button.
const SHOWN_WITH_BUTTON: Duration = Duration::from_secs(10);

/// A song that is already in a playlist.
pub struct Duplicate {
    pub playlist: String,
    pub uri: String,
}

#[derive(Default)]
pub struct ToastState {
    /// What the button of the message adds.
    duplicate: RefCell<Option<Duplicate>>,
    hide: Timer,
    /// Runs while the user has already been told about a limit.
    limit_told: Timer,
}

impl Ui {
    pub(super) fn connect_toast(self: &Rc<Self>, window: &AppWindow) {
        let toast = window.global::<Toast>();
        toast.on_dismiss(self.on(|ui| ui.hide_toast()));
        toast.on_act(self.on(|ui| {
            let duplicate = ui.toast.duplicate.take();
            ui.hide_toast();
            if let Some(Duplicate { playlist, uri }) = duplicate {
                ui.place_again(playlist, uri);
            }
        }));
    }

    pub(super) fn toast(&self, text: &str) {
        self.toast.duplicate.take();
        self.show_toast(text, "", false, SHOWN_FOR);
    }

    /// Shows an error and adds it to the notifications.
    pub fn show_error(&self, message: &str) {
        self.toast.duplicate.take();
        self.show_toast(message, "", true, SHOWN_FOR);
        self.notify(message);
    }

    /// Shows the error of a failed request. A limit is only mentioned once.
    pub(super) fn report(&self, error: &AppError) {
        if error.kind == ErrorKind::PremiumRequired && self.is_signed_in() {
            return self.block_account(AccountProblem::NoPremium);
        }
        if matches!(
            error.kind,
            ErrorKind::RateLimited | ErrorKind::QuotaExceeded
        ) {
            if self.toast.limit_told.running() {
                return;
            }
            let wait = error.retry_after_secs.map_or(LIMIT, Duration::from_secs);
            self.toast
                .limit_told
                .start(TimerMode::SingleShot, wait, || {});
        }
        self.show_error(&error.message);
    }

    /// Says that a song is already there and offers to add it again.
    pub(super) fn offer_duplicate(&self, text: &str, duplicate: Duplicate) {
        self.toast.duplicate.replace(Some(duplicate));
        self.show_toast(text, "Add anyway", false, SHOWN_WITH_BUTTON);
    }

    fn show_toast(&self, text: &str, action: &str, is_error: bool, time: Duration) {
        self.with_window(|window| {
            let toast = window.global::<Toast>();
            toast.set_is_error(is_error);
            toast.set_action(action.into());
            toast.set_text(text.into());
        });
        let window = self.window.clone();
        self.toast.hide.start(TimerMode::SingleShot, time, move || {
            if let Some(window) = window.upgrade() {
                window.global::<Toast>().set_text(SharedString::default());
            }
        });
    }

    pub(super) fn hide_toast(&self) {
        self.toast.duplicate.take();
        self.toast.hide.stop();
        self.with_window(|window| {
            window.global::<Toast>().set_text(SharedString::default());
        });
    }
}
