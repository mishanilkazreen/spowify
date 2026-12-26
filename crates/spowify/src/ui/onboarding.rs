//! Runs the full-window setup.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use slint::{ComponentHandle, SharedString, Timer, TimerMode};
use spowify_core::ExtrasChoice;
use spowify_core::error::{AppError, ErrorKind, Result};
use spowify_core::spotify::{AccountProblem, REDIRECT_URI};

use super::{Place, Ui};
use crate::backdrop;
use crate::backend::{Command, HelpPage};
use crate::controller::{ExtrasAction, Request, SetupAction};
use crate::onboarding::{self, Facts};
use crate::{AppWindow, Blocked, Clipboard, Setup, SetupStep, SoloistStage, Theme};

/// How long the Copy button says that it copied.
const COPIED_FOR: Duration = Duration::from_secs(2);

#[derive(Default)]
pub struct OnboardingState {
    has_client_id: Cell<bool>,
    /// True until the player's state says whether the setup has to open.
    undecided: Cell<bool>,
    /// True from the start of a sign-in until the account is known to work.
    holding: Cell<bool>,
    /// True if the user stepped back while the browser was open.
    left_sign_in: Cell<bool>,
    /// The saved choice about the extra features, or `None` if they can't run.
    extras: Cell<Option<ExtrasChoice>>,
    /// True if only the extra features were left to set up when the app started.
    extras_alone: Cell<bool>,
    extras_waiting: Cell<u32>,
    copied: Timer,
    /// How long the backdrop has drifted, in seconds.
    drifted: Cell<f32>,
}

impl Ui {
    pub(super) fn connect_onboarding(self: &Rc<Self>, window: &AppWindow) {
        let setup = window.global::<Setup>();
        setup.set_redirect_address(REDIRECT_URI.into());
        setup.on_client_id_problem(|text| onboarding::client_id_problem(&text).into());
        setup.on_is_client_id(|text| onboarding::is_client_id(&text));
        setup.on_start(self.on(|ui| ui.start_setup()));
        setup.on_back(self.on(|ui| ui.step_back()));
        setup.on_extras_continue(self.on(|ui| ui.choose_extras()));
        setup.on_extras_cancel(self.on(|ui| ui.cancel_extras()));
        setup.on_finish(self.on(|ui| {
            ui.show_step(SetupStep::Closed);
            ui.open_page(Place::Home);
        }));
        setup.on_edit_key(self.on(|ui| {
            ui.show_step(SetupStep::Player);
            ui.with_window(|window| window.global::<Setup>().set_editing_key(true));
        }));
        setup.on_drift(self.on_value(|ui, seconds| ui.drift_backdrop(seconds)));
        setup.on_copy_address(self.on(|ui| ui.copy_redirect_address()));
        setup.on_open_dashboard(self.on(|ui| ui.open_web_page(HelpPage::Dashboard)));
        setup.on_open_key_page(self.on(|ui| ui.open_web_page(HelpPage::SoloistKey)));
        setup.on_see_premium(self.on(|ui| ui.open_web_page(HelpPage::Premium)));
        setup.on_check_account(self.on(|ui| ui.check_account()));
        setup.on_other_account(self.on(|ui| ui.use_another_account()));
        setup.on_change_app(self.on(|ui| ui.change_developer_app()));
        setup.on_save_client_id(self.on_value(|ui, id: SharedString| ui.save_client_id(&id)));
        setup.on_install(self.on(|ui| {
            ui.start_action();
            ui.run(Command::InstallSoloist);
        }));
        setup.on_save_key(self.on_value(|ui, key: SharedString| {
            ui.start_action();
            ui.run(Command::SaveSoloistKey(key.into()));
        }));
    }

    pub(super) fn setup_step(&self) -> SetupStep {
        let window = self.window.upgrade();
        window.map_or(SetupStep::Closed, |window| {
            window.global::<Setup>().get_step()
        })
    }

    fn facts(&self) -> Facts {
        Facts {
            has_client_id: self.onboarding.has_client_id.get(),
            signed_in: self.is_signed_in(),
            ask_extras: self.onboarding.extras.get() == Some(ExtrasChoice::NotAsked),
            stage: self.stage.get(),
            player: self.preferences.get().player_setup,
        }
    }

    fn show_step(&self, step: SetupStep) {
        let previous = self.setup_step();
        if step == previous {
            return;
        }
        let alone = step == SetupStep::Extras && self.onboarding.extras_alone.get();
        self.with_window(|window| {
            let setup = window.global::<Setup>();
            let number = onboarding::NUMBERED.iter().position(|other| *other == step);
            // A step shown by itself isn't counted.
            let number = number.filter(|_| !alone);
            setup.set_extras_ticked(true);
            setup.set_step_number(number.map_or(0, |index| index as i32 + 1));
            setup.set_error(SharedString::default());
            setup.set_busy(false);
            setup.set_editing_key(false);
            setup.set_copied(false);
            setup.set_checking_account(false);
            setup.set_pairing_stuck(false);
            window
                .global::<Theme>()
                .set_night(step != SetupStep::Closed);
            setup.set_step(step);
            if step == SetupStep::Closed {
                window.invoke_leave_field();
            }
        });
    }

    /// Opens, moves or closes the setup after the setup status changed.
    pub(super) fn follow_setup(&self, before: Option<bool>, has_client_id: bool) {
        let state = &self.onboarding;
        state.has_client_id.set(has_client_id);
        let signed_in = self.is_signed_in();

        if before == Some(true) && !signed_in {
            state.holding.set(false);
            self.forget_account_problem();
            // The user may be changing the developer app.
            if self.setup_step() != SetupStep::App {
                self.show_step(if has_client_id {
                    SetupStep::SignIn
                } else {
                    SetupStep::App
                });
            }
            return;
        }
        if before.is_none() || state.undecided.get() {
            if !signed_in {
                self.forget_account_problem();
            } else if self.preferences.get().account_problem.is_some() {
                return self.show_step(SetupStep::SignIn);
            }
            let step = onboarding::at_start(self.facts());
            state.extras_alone.set(step == Some(SetupStep::Extras));
            state.undecided.set(step.is_none());
            if let Some(step) = step {
                self.show_step(step);
            }
            return;
        }
        if state.holding.get() || self.preferences.get().account_problem.is_some() {
            return;
        }
        let editing_key = self
            .window
            .upgrade()
            .is_some_and(|window| window.global::<Setup>().get_editing_key());
        if editing_key && self.stage.get() != SoloistStage::Ready {
            return;
        }
        let step = self.setup_step();
        // A sign-in can finish after the user stepped back.
        let signed_in_late = before == Some(false) && signed_in && step == SetupStep::App;
        self.show_step(if signed_in_late {
            onboarding::after_sign_in(self.facts())
        } else {
            onboarding::follow(step, self.facts())
        });
    }

    fn start_setup(&self) {
        let facts = self.facts();
        self.show_step(if !facts.has_client_id {
            SetupStep::App
        } else if facts.signed_in {
            onboarding::after_sign_in(facts)
        } else {
            SetupStep::SignIn
        });
    }

    fn step_back(&self) {
        match self.setup_step() {
            SetupStep::App => self.show_step(SetupStep::Welcome),
            SetupStep::SignIn => {
                self.onboarding.left_sign_in.set(true);
                self.onboarding.holding.set(false);
                self.with_window(|window| window.global::<Setup>().set_signing_in(false));
                self.show_step(SetupStep::App);
            }
            SetupStep::Player => self.show_step(SetupStep::Pairing),
            _ => {}
        }
    }

    pub fn apply_extras_choice(&self, choice: Option<ExtrasChoice>) {
        self.onboarding.extras.set(choice);
    }

    fn choose_extras(&self) {
        let ticked = self
            .window
            .upgrade()
            .is_some_and(|window| window.global::<Setup>().get_extras_ticked());
        if ticked {
            self.start_action();
            let waiting = &self.onboarding.extras_waiting;
            waiting.set(waiting.get() + 1);
            self.send(Request::Extras(ExtrasAction::Accept));
        } else {
            self.onboarding.extras.set(Some(ExtrasChoice::Declined));
            self.send(Request::Extras(ExtrasAction::Decline));
            self.leave_extras();
        }
    }

    fn cancel_extras(&self) {
        self.with_window(|window| window.global::<Setup>().set_busy(false));
        self.send(Request::Extras(ExtrasAction::Forget));
    }

    pub(super) fn extras_ended(&self, result: Result<()>) {
        let waiting = self.onboarding.extras_waiting.get().saturating_sub(1);
        self.onboarding.extras_waiting.set(waiting);
        let shown = self.setup_step() == SetupStep::Extras
            && self
                .window
                .upgrade()
                .is_some_and(|window| window.global::<Setup>().get_busy());
        // A newer attempt replaces this one, and the user can cancel.
        if waiting > 0 || !shown {
            return;
        }
        self.with_window(|window| {
            window.global::<Setup>().set_busy(false);
            window.global::<crate::Frame>().invoke_bring_forward();
        });
        match result {
            Ok(()) => {
                self.onboarding.extras.set(Some(ExtrasChoice::Accepted));
                self.leave_extras();
            }
            Err(error) => self.command_failed(&error),
        }
    }

    fn leave_extras(&self) {
        let facts = self.facts();
        let next = if self.onboarding.extras_alone.get() {
            onboarding::at_start(facts)
        } else {
            Some(onboarding::after_sign_in(facts))
        };
        // The setup opens again if the player turns out to need the user.
        self.onboarding.undecided.set(next.is_none());
        self.show_step(next.unwrap_or(SetupStep::Closed));
    }

    /// Lets the extra features connect, if the user turned them on.
    pub(super) fn connect_extras(&self) {
        let accepted = self.onboarding.extras.get() == Some(ExtrasChoice::Accepted);
        if accepted && self.preferences.get().account_problem.is_none() {
            self.send(Request::Extras(ExtrasAction::Connect));
        }
    }

    /// Stops the extra features and lets the setup ask about them again.
    pub(super) fn forget_extras(&self) {
        if self.onboarding.extras.get().is_some() {
            self.onboarding.extras.set(Some(ExtrasChoice::NotAsked));
            self.send(Request::Extras(ExtrasAction::Forget));
        }
    }

    /// Clears the last error and marks the open step as working.
    fn start_action(&self) {
        if self.setup_step() == SetupStep::Closed {
            return;
        }
        self.with_window(|window| {
            let setup = window.global::<Setup>();
            setup.set_error(SharedString::default());
            setup.set_busy(true);
        });
    }

    fn save_client_id(&self, id: &str) {
        let id = id.trim();
        // An empty field keeps the saved ID.
        let keeps_saved = id.is_empty() && self.onboarding.has_client_id.get();
        if keeps_saved && self.setup_step() == SetupStep::App {
            return self.show_step(SetupStep::SignIn);
        }
        // The setup's field has to show what was saved in the settings too.
        if onboarding::is_client_id(id) {
            self.apply_client_id(Some(id.to_owned()));
        }
        self.start_action();
        self.run(Command::SaveClientId(id.to_owned()));
    }

    /// Fills the setup's field with the saved Client ID.
    pub fn apply_client_id(&self, id: Option<String>) {
        let Some(id) = id else { return };
        self.with_window(|window| window.global::<Setup>().set_client_id(id.into()));
    }

    pub(super) fn setup_ended(&self, action: SetupAction, result: Result<()>) {
        self.with_window(|window| window.global::<Setup>().set_busy(false));
        if let Err(error) = result {
            return self.command_failed(&error);
        }
        match (action, self.setup_step()) {
            (SetupAction::ClientId, SetupStep::App) => {
                self.onboarding.has_client_id.set(true);
                self.show_step(SetupStep::SignIn);
            }
            (SetupAction::Key, SetupStep::Player) => {
                // The status may not have caught up with the saved key yet.
                self.show_step(if self.stage.get() == SoloistStage::Ready {
                    SetupStep::Done
                } else {
                    SetupStep::Pairing
                });
            }
            _ => {}
        }
    }

    /// Shows why something the user asked for failed, inside the setup if it is open.
    pub(super) fn command_failed(&self, error: &AppError) {
        if self.setup_step() == SetupStep::Closed || error.kind == ErrorKind::PremiumRequired {
            return self.report(error);
        }
        self.with_window(|window| {
            let setup = window.global::<Setup>();
            setup.set_busy(false);
            setup.set_error((&error.message).into());
        });
    }

    /// Notes a new sign-in and returns the command that starts it.
    pub(super) fn begin_sign_in(&self) -> Command {
        let mut choosing = false;
        if self.setup_step() != SetupStep::Closed {
            self.onboarding.holding.set(true);
            self.onboarding.left_sign_in.set(false);
        }
        self.with_window(|window| {
            let setup = window.global::<Setup>();
            setup.set_error(SharedString::default());
            choosing = setup.get_choosing_account();
        });
        if choosing {
            Command::SignInAsking
        } else {
            Command::SignIn
        }
    }

    pub(super) fn finish_sign_in(&self, result: Result<()>) {
        let abandoned = self.onboarding.left_sign_in.replace(false);
        match result {
            Ok(()) => {
                self.with_window(|window| window.global::<Setup>().set_choosing_account(false));
                if self.onboarding.holding.get() {
                    self.check_account();
                }
            }
            Err(_) if abandoned => return,
            Err(error) => {
                self.onboarding.holding.set(false);
                self.command_failed(&error);
            }
        }
        self.with_window(|window| {
            window.global::<crate::Frame>().invoke_bring_forward();
        });
    }

    fn check_account(&self) {
        self.onboarding.holding.set(true);
        self.with_window(|window| window.global::<Setup>().set_checking_account(true));
        self.send(Request::CheckAccount);
    }

    pub(super) fn account_checked(&self, problem: Option<AccountProblem>) {
        let waiting = self
            .window
            .upgrade()
            .is_some_and(|window| window.global::<Setup>().get_checking_account());
        // The user can sign out before the answer arrives.
        if !waiting {
            return;
        }
        self.with_window(|window| window.global::<Setup>().set_checking_account(false));
        if let Some(problem) = problem {
            return self.block_account(problem);
        }
        self.onboarding.holding.set(false);
        self.forget_account_problem();
        if self.is_signed_in() {
            self.connect_extras();
            self.onboarding.extras_alone.set(false);
            self.show_step(onboarding::after_sign_in(self.facts()));
        }
    }

    /// Opens the setup with a popup that says why the account can't be used.
    pub(super) fn block_account(&self, problem: AccountProblem) {
        self.change_preferences(|preferences| preferences.account_problem = Some(problem));
        if self.onboarding.extras.get().is_some() {
            self.send(Request::Extras(ExtrasAction::Disconnect));
        }
        self.show_step(SetupStep::SignIn);
    }

    fn forget_account_problem(&self) {
        self.change_preferences(|preferences| preferences.account_problem = None);
    }

    fn use_another_account(&self) {
        self.onboarding.holding.set(true);
        self.with_window(|window| window.global::<Setup>().set_choosing_account(true));
        self.forget_account_problem();
        self.run(Command::SignOut);
    }

    fn change_developer_app(&self) {
        self.onboarding.holding.set(false);
        self.forget_account_problem();
        self.show_step(SetupStep::App);
        self.run(Command::SignOut);
    }

    fn drift_backdrop(&self, seconds: f32) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        let drifted = self.onboarding.drifted.get() + seconds;
        self.onboarding.drifted.set(drifted);
        let size = window.window().size();
        let frame = backdrop::frame(size.width, size.height, drifted);
        window.global::<Setup>().set_backdrop(frame);
    }

    fn open_web_page(&self, page: HelpPage) {
        self.run(Command::OpenHelp(page));
    }

    fn copy_redirect_address(&self) {
        self.with_window(|window| {
            let clipboard = window.global::<Clipboard>();
            clipboard.set_text(REDIRECT_URI.into());
            clipboard.set_copied(clipboard.get_copied() + 1);
            window.global::<Setup>().set_copied(true);
        });
        let window = self.window.clone();
        self.onboarding
            .copied
            .start(TimerMode::SingleShot, COPIED_FOR, move || {
                if let Some(window) = window.upgrade() {
                    window.global::<Setup>().set_copied(false);
                }
            });
    }
}

/// Returns what the popup says for a problem with the account.
pub(super) fn blocked(problem: Option<AccountProblem>) -> Blocked {
    match problem {
        None => Blocked::None,
        Some(AccountProblem::NoPremium) => Blocked::Free,
        Some(AccountProblem::Refused) => Blocked::Refused,
    }
}
