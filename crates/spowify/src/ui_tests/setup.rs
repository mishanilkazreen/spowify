use i_slint_backend_testing::AccessibleRole;
use spowify_core::spotify::AccountProblem;
use spowify_core::{ExtrasChoice, PlayerSetup};

use super::*;
use crate::controller::{ExtrasAction, SetupAction};
use crate::{Blocked, Clipboard, Setup, SetupStep};

const ID: &str = "0123456789abcdef0123456789abcdef";

fn status(has_client_id: bool, signed_in: bool, soloist: SoloistStatus) -> SetupStatus {
    SetupStatus {
        has_client_id,
        signed_in,
        soloist,
    }
}

fn pairing() -> SoloistStatus {
    SoloistStatus::NeedsPairing {
        device_name: "Spowify (test)".into(),
    }
}

fn ready() -> SoloistStatus {
    SoloistStatus::Ready {
        device_name: "Spowify (test)".into(),
    }
}

/// Returns a window of a user who hasn't set anything up.
fn new_user() -> Harness {
    let app = harness();
    app.ui.apply_preferences(Preferences::default());
    app.window.show().expect("shows");
    app
}

/// Returns a window of a user who hasn't chosen about the extra features.
fn unasked_user(player_setup: PlayerSetup) -> Harness {
    let app = new_user();
    app.ui.apply_preferences(Preferences {
        player_setup,
        ..Preferences::default()
    });
    app.ui.apply_extras_choice(Some(ExtrasChoice::NotAsked));
    app
}

impl Harness {
    /// Returns what was asked of the extra features.
    fn extras_actions(&self) -> Vec<ExtrasAction> {
        let actions = self.sent().into_iter().filter_map(|request| match request {
            Request::Extras(action) => Some(action),
            _ => None,
        });
        actions.collect()
    }

    fn step_number(&self) -> i32 {
        self.window.global::<Setup>().get_step_number()
    }

    fn step(&self) -> SetupStep {
        self.window.global::<Setup>().get_step()
    }

    fn card_error(&self) -> String {
        self.window.global::<Setup>().get_error().into()
    }

    fn update(&self, has_client_id: bool, signed_in: bool, soloist: SoloistStatus) {
        self.ui.setup(&status(has_client_id, signed_in, soloist));
    }

    /// Returns the last button with a label, because the hidden bars come first.
    fn button(&self, label: &str) -> Option<ElementHandle> {
        ElementHandle::find_by_accessible_label(&self.window, label)
            .filter(|found| found.accessible_role() == Some(AccessibleRole::Button))
            .last()
    }

    fn activate_button(&self, label: &str) {
        let button = self.button(label);
        let button = button.unwrap_or_else(|| panic!("no button {label:?}"));
        button.invoke_accessible_default_action();
    }

    fn can_activate(&self, label: &str) -> bool {
        let button = self.button(label).expect("a button");
        button.accessible_enabled() != Some(false)
    }

    fn key_field(&self) -> ElementHandle {
        ElementHandle::find_by_accessible_label(&self.window, "Soloist API key")
            .find(|found| found.accessible_role() == Some(AccessibleRole::TextInput))
            .expect("the key field")
    }

    fn type_client_id(&self, text: &str) {
        self.element("Spotify Client ID")
            .set_accessible_value(text.to_owned());
    }

    /// Goes to the sign-in step, signs in, and lets the account check start.
    fn sign_in_from_setup(&self, soloist: SoloistStatus) {
        self.update(true, false, soloist.clone());
        self.activate_button("Sign in with Spotify");
        self.update(true, true, soloist);
        self.ui.event(Event::SignInEnded(Ok(())));
    }
}

#[test]
fn the_saved_client_id_is_filled_in() {
    let app = unasked_user(PlayerSetup::Pending);
    app.ui.apply_client_id(Some(ID.into()));
    app.update(false, false, SoloistStatus::NotInstalled);
    app.press(Key::Return);
    assert_eq!(app.step(), SetupStep::App);

    let field = app.element("Spotify Client ID");
    assert_eq!(field.accessible_value().expect("text"), ID);
    assert!(app.can_activate("Next"));
}

#[test]
fn a_new_user_walks_through_every_step() {
    let app = unasked_user(PlayerSetup::Pending);
    app.update(false, false, SoloistStatus::NotInstalled);
    assert_eq!(app.step(), SetupStep::Welcome);

    // The main button has the focus.
    app.press(Key::Return);
    assert_eq!(app.step(), SetupStep::App);
    assert_eq!(app.window.global::<Setup>().get_step_number(), 1);

    assert!(!app.can_activate("Next"));
    app.type_client_id(&format!("  {ID} "));
    assert!(app.can_activate("Next"));
    app.activate_button("Next");
    assert!(matches!(
        &app.commands()[..],
        [Command::SaveClientId(saved)] if saved == ID
    ));
    app.ui
        .event(Event::SetupEnded(SetupAction::ClientId, Ok(())));
    assert_eq!(app.step(), SetupStep::SignIn);

    app.sign_in_from_setup(SoloistStatus::NotInstalled);
    assert_eq!(
        app.step(),
        SetupStep::SignIn,
        "the account is being checked"
    );
    assert!(
        app.sent()
            .iter()
            .any(|request| matches!(request, Request::CheckAccount))
    );
    app.ui.event(Event::Account(None));
    assert_eq!(app.step(), SetupStep::Extras);
    assert_eq!(app.step_number(), 3);
    app.activate_button("Continue");
    assert_eq!(app.extras_actions(), [ExtrasAction::Accept]);
    assert!(app.button("Open the browser again").is_some());
    app.ui.event(Event::ExtrasEnded(Ok(())));
    assert_eq!(app.step(), SetupStep::Player);
    assert_eq!(app.step_number(), 4);

    app.activate_button("Download the player");
    assert!(matches!(app.commands()[..], [Command::InstallSoloist]));
    let downloading = SoloistStatus::Installing {
        received_bytes: 5,
        total_bytes: Some(10),
    };
    app.update(true, true, downloading);
    assert_eq!(app.window.global::<Setup>().get_progress(), 0.5);
    app.key_field().set_accessible_value("a-key");
    assert!(!app.can_activate("Waiting for the download..."));
    // Soloist says it is starting for a moment after an install.
    app.update(true, true, SoloistStatus::Starting);
    assert_eq!(app.step(), SetupStep::Player);
    app.ui
        .event(Event::SetupEnded(SetupAction::Install, Ok(())));
    app.update(true, true, SoloistStatus::NeedsKey);
    app.activate_button("Continue");
    assert!(matches!(
        &app.commands()[..],
        [Command::SaveSoloistKey(key)] if key == "a-key"
    ));
    assert_eq!(app.key_field().accessible_value().unwrap_or_default(), "");

    app.ui.event(Event::SetupEnded(SetupAction::Key, Ok(())));
    assert_eq!(app.step(), SetupStep::Pairing);
    app.update(true, true, pairing());
    assert_eq!(app.step(), SetupStep::Pairing);
    app.update(true, true, ready());
    assert_eq!(app.step(), SetupStep::Done);

    app.activate_button("Go to Home");
    assert_eq!(app.step(), SetupStep::Closed);
    assert_eq!(app.page(), crate::Page::Home);
}

/// Starts a set-up user's app and checks that no state of the player opens the setup.
fn stays_closed(player_setup: PlayerSetup) {
    let app = new_user();
    app.ui.apply_preferences(Preferences {
        player_setup,
        ..Preferences::default()
    });
    for soloist in [SoloistStatus::Starting, ready()] {
        app.update(true, true, soloist);
        assert_eq!(app.step(), SetupStep::Closed);
    }
    // A crash, an old build or a lost connection leave it closed.
    for soloist in [
        SoloistStatus::Expired,
        SoloistStatus::Failed {
            message: "stopped".into(),
        },
        pairing(),
    ] {
        app.update(true, true, soloist);
        assert_eq!(app.step(), SetupStep::Closed);
    }
}

#[test]
fn a_paired_user_never_sees_the_setup() {
    stays_closed(PlayerSetup::Done);
}

#[test]
fn a_user_paired_before_it_was_saved_never_sees_the_setup() {
    stays_closed(PlayerSetup::Pending);
}

#[test]
fn a_saved_client_id_skips_to_the_sign_in() {
    let app = new_user();
    app.update(true, false, SoloistStatus::Starting);
    assert_eq!(app.step(), SetupStep::SignIn);
}

#[test]
fn the_setup_waits_to_learn_what_the_player_needs() {
    let app = new_user();
    app.update(true, true, SoloistStatus::Starting);
    assert_eq!(app.step(), SetupStep::Closed);
    app.update(true, true, pairing());
    assert_eq!(app.step(), SetupStep::Pairing);
}

#[test]
fn a_signed_in_user_without_a_key_starts_at_the_player() {
    let app = new_user();
    app.update(true, true, SoloistStatus::NeedsKey);
    assert_eq!(app.step(), SetupStep::Player);
}

#[test]
fn a_wrong_client_id_is_explained() {
    let app = new_user();
    app.update(false, false, SoloistStatus::NotInstalled);
    app.activate_button("Get started");

    app.type_client_id("https://developer.spotify.com/dashboard");

    assert!(!app.can_activate("Next"));
    let explained = ElementHandle::find_by_accessible_label(
        &app.window,
        "That looks like a web address. Paste the Client ID from your app's page.",
    );
    assert_eq!(explained.count(), 1);
}

#[test]
fn the_redirect_address_can_be_copied() {
    let app = new_user();
    app.update(false, false, SoloistStatus::NotInstalled);
    app.activate_button("Get started");

    app.activate_button("Copy");

    let clipboard = app.window.global::<Clipboard>();
    assert_eq!(clipboard.get_text(), "http://127.0.0.1:8989/login");
    assert!(app.button("Copied").is_some());
    app.wait(2_100);
    assert!(app.button("Copied").is_none());
}

#[test]
fn waiting_for_the_browser_keeps_a_way_back() {
    let app = new_user();
    app.update(true, false, SoloistStatus::NotInstalled);
    app.activate_button("Sign in with Spotify");

    assert!(matches!(app.commands()[..], [Command::SignIn]));
    assert!(app.button("Open the browser again").is_some());
    app.activate_button("Back");
    assert_eq!(app.step(), SetupStep::App);
    // The old sign-in is cancelled, which isn't an error.
    app.ui.event(Event::SignInEnded(Err(AppError::new(
        ErrorKind::NotSignedIn,
        "Sign-in was cancelled.",
    ))));
    assert_eq!(app.card_error(), "");
    // The saved ID can be kept.
    app.activate_button("Next");
    assert_eq!(app.step(), SetupStep::SignIn);
}

#[test]
fn errors_show_in_the_card() {
    let app = new_user();
    app.update(true, false, SoloistStatus::NotInstalled);
    app.activate_button("Sign in with Spotify");

    app.ui.event(Event::SignInEnded(Err(AppError::new(
        ErrorKind::Internal,
        "Port busy.",
    ))));
    assert_eq!(app.card_error(), "Port busy.");
    assert_eq!(app.error(), "", "no floating message");

    app.update(true, true, SoloistStatus::NotInstalled);
    assert_eq!(app.step(), SetupStep::Player);
    assert_eq!(app.card_error(), "");
    for action in [SetupAction::Install, SetupAction::Key] {
        let failed = AppError::new(ErrorKind::Network, "It failed.");
        app.ui.event(Event::SetupEnded(action, Err(failed)));
        assert_eq!(app.card_error(), "It failed.");
        assert_eq!(app.step(), SetupStep::Player);
    }
    assert!(app.button("Download the player").is_some(), "to try again");
}

fn skipped_user() -> Harness {
    let app = new_user();
    app.ui.apply_preferences(Preferences {
        player_setup: PlayerSetup::Later,
        ..Preferences::default()
    });
    app
}

#[test]
fn a_skipped_player_without_a_key_goes_back_to_the_player_step() {
    let app = skipped_user();

    app.update(true, true, SoloistStatus::NeedsKey);

    assert_eq!(app.step(), SetupStep::Player);
    assert!(app.button("Do this later").is_none());
    app.press(Key::Escape);
    assert_eq!(app.step(), SetupStep::Player);
}

#[test]
fn a_skipped_player_that_is_not_paired_goes_back_to_the_pairing() {
    let app = skipped_user();

    app.update(true, true, pairing());

    assert_eq!(app.step(), SetupStep::Pairing);
    app.wait(46_000);
    assert!(app.button("Do this later").is_none());
}

#[test]
fn the_extra_features_cannot_be_put_off() {
    let app = unasked_user(PlayerSetup::Pending);

    app.update(true, true, SoloistStatus::NotInstalled);

    assert_eq!(app.step(), SetupStep::Extras);
    assert!(app.button("Do this later").is_none());
    app.press(Key::Escape);
    assert_eq!(app.step(), SetupStep::Extras);
}

#[test]
fn back_leads_to_the_step_before() {
    let app = new_user();
    app.update(false, false, SoloistStatus::NotInstalled);
    app.activate_button("Get started");
    app.activate_button("Back");
    assert_eq!(app.step(), SetupStep::Welcome);

    app.update(true, false, SoloistStatus::NotInstalled);
    app.activate_button("Get started");
    assert_eq!(app.step(), SetupStep::SignIn);
    app.activate_button("Back");
    assert_eq!(app.step(), SetupStep::App);
}

#[test]
fn the_progress_says_which_step_is_open() {
    let app = new_user();
    app.update(true, false, SoloistStatus::NotInstalled);

    let progress = ElementHandle::find_by_accessible_label(&app.window, "Step 2 of 5");

    assert_eq!(progress.count(), 1);
}

#[test]
fn the_backdrop_drifts_only_while_the_window_is_in_use() {
    let app = new_user();
    app.update(true, false, SoloistStatus::NotInstalled);
    let frame = || {
        let image = app.window.global::<Setup>().get_backdrop();
        let pixels = image.to_rgb8().expect("a frame");
        pixels.as_slice().to_vec()
    };
    app.wait(100);
    let still = frame();
    app.wait(1_000);
    assert_eq!(frame(), still, "the window isn't active");

    app.window.global::<Frame>().set_active(true);
    app.wait(1_000);
    let moved = frame();
    assert_ne!(moved, still);

    app.window.global::<Frame>().set_minimized(true);
    // The timer stops at the next update.
    app.wait(100);
    let stopped = frame();
    app.wait(1_000);
    assert_eq!(frame(), stopped);
}

#[test]
fn signing_out_returns_to_the_sign_in() {
    let app = new_user();
    app.update(true, true, ready());

    app.update(true, false, ready());

    assert_eq!(app.step(), SetupStep::SignIn);
}

#[test]
fn a_free_account_is_stopped_until_another_is_used() {
    let app = new_user();
    app.sign_in_from_setup(ready());
    app.sent();

    app.ui
        .event(Event::Account(Some(AccountProblem::NoPremium)));

    let setup = app.window.global::<Setup>();
    assert_eq!(setup.get_blocked(), Blocked::Free);
    assert!(matches!(
        &app.commands()[..],
        [Command::SavePreferences(saved)]
            if saved.account_problem == Some(AccountProblem::NoPremium)
    ));
    // Nothing leads past the popup.
    app.update(true, true, ready());
    app.press(Key::Escape);
    assert_eq!(app.step(), SetupStep::SignIn);
    app.activate_button("See Spotify Premium");
    assert!(matches!(
        app.commands()[..],
        [Command::OpenHelp(crate::backend::HelpPage::Premium)]
    ));
    app.activate_button("Check again");
    assert!(matches!(app.sent()[..], [Request::CheckAccount]));
    app.ui
        .event(Event::Account(Some(AccountProblem::NoPremium)));

    app.activate_button("Use another account");
    assert!(
        app.commands()
            .iter()
            .any(|command| matches!(command, Command::SignOut))
    );
    app.update(true, false, ready());
    assert_eq!(app.step(), SetupStep::SignIn);
    assert_eq!(setup.get_blocked(), Blocked::None);
    app.activate_button("Sign in with Spotify");
    assert!(
        app.commands()
            .iter()
            .any(|command| matches!(command, Command::SignInAsking))
    );
}

#[test]
fn a_refused_account_goes_back_to_the_app_step() {
    let app = new_user();
    app.sign_in_from_setup(ready());
    app.ui.event(Event::Account(Some(AccountProblem::Refused)));
    assert_eq!(app.window.global::<Setup>().get_blocked(), Blocked::Refused);
    app.sent();

    app.activate_button("Check the app");

    assert_eq!(app.step(), SetupStep::App);
    assert!(
        app.commands()
            .iter()
            .any(|command| matches!(command, Command::SignOut))
    );
    app.update(true, false, ready());
    assert_eq!(app.step(), SetupStep::App);
}

#[test]
fn a_premium_account_goes_straight_on() {
    let app = new_user();
    app.sign_in_from_setup(ready());

    app.ui.event(Event::Account(None));

    assert_eq!(app.step(), SetupStep::Done);
    assert_eq!(app.window.global::<Setup>().get_blocked(), Blocked::None);
}

#[test]
fn a_known_free_account_is_stopped_at_the_next_start() {
    let app = new_user();
    app.ui.apply_preferences(Preferences {
        player_setup: PlayerSetup::Done,
        account_problem: Some(AccountProblem::NoPremium),
        ..Preferences::default()
    });

    app.update(true, true, ready());

    assert_eq!(app.step(), SetupStep::SignIn);
    assert!(app.button("Use another account").is_some());
}

#[test]
fn a_premium_refusal_later_on_opens_the_popup() {
    let app = new_user();
    app.update(true, true, ready());

    app.ui.event(Event::Failed(AppError::new(
        ErrorKind::PremiumRequired,
        "Spotify Premium is needed for this.",
    )));

    assert_eq!(app.step(), SetupStep::SignIn);
    assert_eq!(app.window.global::<Setup>().get_blocked(), Blocked::Free);
}

#[test]
fn slow_pairing_offers_help_and_the_key_again() {
    let app = new_user();
    app.update(true, true, pairing());
    assert!(app.button("New Key").is_none());

    app.wait(46_000);

    app.activate_button("New Key");
    assert_eq!(app.step(), SetupStep::Player);
    // The player still needs pairing, which mustn't close the key field.
    app.update(true, true, pairing());
    assert_eq!(app.step(), SetupStep::Player);
    app.activate_button("Back");
    assert_eq!(app.step(), SetupStep::Pairing);
}

#[test]
fn the_window_comes_forward_only_after_a_sign_in() {
    let app = new_user();
    let asked = Rc::new(std::cell::Cell::new(0));
    let seen = Rc::clone(&asked);
    app.window
        .global::<Frame>()
        .on_bring_forward(move || seen.set(seen.get() + 1));
    app.update(true, false, ready());
    app.activate_button("Sign in with Spotify");
    assert_eq!(asked.get(), 0);

    app.update(true, true, ready());
    app.ui.event(Event::SignInEnded(Ok(())));

    assert_eq!(asked.get(), 1);
}

#[test]
fn the_keyboard_stays_inside_the_setup() {
    let app = new_user();
    app.update(false, false, SoloistStatus::NotInstalled);

    for _ in 0..12 {
        app.press(Key::Tab);
    }
    app.type_text("abc");

    assert_eq!(app.window.global::<Search>().get_text(), "");
    assert_eq!(app.step(), SetupStep::Welcome);
    assert!(app.searched().is_empty());
}

/// Starts the app of a user from before the extra features and turns them on.
fn sees_only_the_extra_features(player_setup: PlayerSetup) {
    let app = unasked_user(player_setup);
    app.update(true, true, SoloistStatus::Starting);
    assert_eq!(app.step(), SetupStep::Extras);
    assert_eq!(app.step_number(), 0, "it isn't one of several");
    app.update(true, true, ready());
    assert_eq!(app.step(), SetupStep::Extras);

    app.activate_button("Continue");
    app.ui.event(Event::ExtrasEnded(Ok(())));

    assert_eq!(app.step(), SetupStep::Closed);
}

#[test]
fn a_paired_user_sees_only_the_extra_features_step() {
    sees_only_the_extra_features(PlayerSetup::Done);
}

#[test]
fn a_user_who_skipped_the_player_goes_on_to_it_after_the_extra_features() {
    let app = unasked_user(PlayerSetup::Later);
    app.update(true, true, SoloistStatus::NeedsKey);
    assert_eq!(app.step(), SetupStep::Extras);

    app.activate_button("Continue");
    app.ui.event(Event::ExtrasEnded(Ok(())));

    assert_eq!(app.step(), SetupStep::Player);
}

#[test]
fn a_user_paired_before_it_was_saved_sees_only_the_extra_features_step() {
    sees_only_the_extra_features(PlayerSetup::Pending);
}

#[test]
fn an_unfinished_player_setup_goes_on_after_the_extra_features() {
    let app = unasked_user(PlayerSetup::Pending);
    app.update(true, true, SoloistStatus::Starting);
    app.activate_button("Turn on extra features");
    app.activate_button("Continue");
    assert_eq!(app.step(), SetupStep::Closed);

    app.update(true, true, SoloistStatus::NeedsKey);

    assert_eq!(app.step(), SetupStep::Player);
}

#[test]
fn unticking_the_box_turns_the_extra_features_down() {
    let app = unasked_user(PlayerSetup::Done);
    app.update(true, true, ready());
    app.sent();

    app.activate_button("Turn on extra features");
    assert!(!app.window.global::<Setup>().get_extras_ticked());
    app.activate_button("Continue");

    assert_eq!(app.step(), SetupStep::Closed);
    assert_eq!(app.extras_actions(), [ExtrasAction::Decline]);
    app.update(true, true, ready());
    assert_eq!(app.step(), SetupStep::Closed);
}

#[test]
fn a_failed_approval_can_be_retried_or_left() {
    let app = unasked_user(PlayerSetup::Done);
    app.update(true, true, ready());
    app.activate_button("Continue");
    let failed = AppError::new(ErrorKind::Network, "No answer.");
    app.ui.event(Event::ExtrasEnded(Err(failed)));
    assert_eq!(app.step(), SetupStep::Extras);
    assert_eq!(app.card_error(), "No answer.");
    app.sent();

    app.activate_button("Try again");
    assert_eq!(app.extras_actions(), [ExtrasAction::Accept]);
    assert_eq!(app.card_error(), "");
    let failed = AppError::new(ErrorKind::Network, "Still none.");
    app.ui.event(Event::ExtrasEnded(Err(failed)));
    app.activate_button("Turn on extra features");
    app.activate_button("Continue");

    assert_eq!(app.step(), SetupStep::Closed);
    assert_eq!(app.extras_actions(), [ExtrasAction::Decline]);
}

#[test]
fn cancelling_the_approval_stays_on_the_step() {
    let app = unasked_user(PlayerSetup::Done);
    app.update(true, true, ready());
    app.activate_button("Continue");
    app.sent();

    app.activate_button("Cancel");
    assert_eq!(app.extras_actions(), [ExtrasAction::Forget]);
    let cancelled = AppError::new(ErrorKind::NotSignedIn, "The approval was cancelled.");
    app.ui.event(Event::ExtrasEnded(Err(cancelled)));

    assert_eq!(app.step(), SetupStep::Extras);
    assert_eq!(app.card_error(), "");
    assert!(app.button("Continue").is_some());
}

#[test]
fn signing_out_asks_about_the_extra_features_again() {
    let app = unasked_user(PlayerSetup::Done);
    app.ui.apply_extras_choice(Some(ExtrasChoice::Declined));
    app.update(true, true, ready());
    assert_eq!(app.step(), SetupStep::Closed);
    app.sent();

    app.update(true, false, ready());
    assert_eq!(app.extras_actions(), [ExtrasAction::Forget]);
    app.sign_in_from_setup(ready());
    app.ui.event(Event::Account(None));

    assert_eq!(app.step(), SetupStep::Extras);
}

#[test]
fn accepted_extra_features_connect_at_the_start() {
    let app = unasked_user(PlayerSetup::Done);
    app.ui.apply_extras_choice(Some(ExtrasChoice::Accepted));

    app.update(true, true, ready());

    assert_eq!(app.step(), SetupStep::Closed);
    assert_eq!(app.extras_actions(), [ExtrasAction::Connect]);
}

#[test]
fn an_account_known_to_be_free_gets_no_extra_features() {
    let app = unasked_user(PlayerSetup::Done);
    app.ui.apply_preferences(Preferences {
        player_setup: PlayerSetup::Done,
        account_problem: Some(AccountProblem::NoPremium),
        ..Preferences::default()
    });
    app.ui.apply_extras_choice(Some(ExtrasChoice::Accepted));

    app.update(true, true, ready());

    assert_eq!(app.step(), SetupStep::SignIn);
    assert!(app.extras_actions().is_empty());
}

#[test]
fn a_premium_refusal_disconnects_the_extra_features() {
    let app = unasked_user(PlayerSetup::Done);
    app.ui.apply_extras_choice(Some(ExtrasChoice::Accepted));
    app.update(true, true, ready());
    app.sent();

    app.ui.event(Event::Failed(AppError::new(
        ErrorKind::PremiumRequired,
        "Spotify Premium is needed for this.",
    )));

    assert_eq!(app.extras_actions(), [ExtrasAction::Disconnect]);
}
