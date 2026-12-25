//! Decides which step of the setup to show.

use spowify_core::PlayerSetup;
use spowify_core::spotify::SpotifyClient;

use crate::{SetupStep, SoloistStage};

/// The steps that are counted on screen, in order.
pub const NUMBERED: [SetupStep; 5] = [
    SetupStep::App,
    SetupStep::SignIn,
    SetupStep::Extras,
    SetupStep::Player,
    SetupStep::Pairing,
];

/// What is known about how far the user got.
#[derive(Debug, Clone, Copy)]
pub struct Facts {
    pub has_client_id: bool,
    pub signed_in: bool,
    /// True if the user still has to choose about the extra features.
    pub ask_extras: bool,
    pub stage: SoloistStage,
    pub player: PlayerSetup,
}

/// Returns the step to open when the app starts, or `None` while the player is still starting and
/// it isn't known whether it needs the user.
pub fn at_start(facts: Facts) -> Option<SetupStep> {
    if !facts.signed_in {
        return Some(if facts.has_client_id {
            SetupStep::SignIn
        } else {
            SetupStep::Welcome
        });
    }
    if !facts.has_client_id {
        return Some(SetupStep::App);
    }
    if facts.ask_extras {
        return Some(SetupStep::Extras);
    }
    if facts.player == PlayerSetup::Done {
        return Some(SetupStep::Closed);
    }
    // `Later` was saved by users who skipped the player, so none of them has paired one.
    let never_paired = facts.player == PlayerSetup::Later;
    match facts.stage {
        SoloistStage::Checking | SoloistStage::Starting => None,
        SoloistStage::NotInstalled | SoloistStage::Installing | SoloistStage::NeedsKey => {
            Some(SetupStep::Player)
        }
        SoloistStage::NeedsPairing => Some(SetupStep::Pairing),
        SoloistStage::Expired if never_paired => Some(SetupStep::Player),
        SoloistStage::Failed if never_paired => Some(SetupStep::Pairing),
        // Settings handles a player that stopped working.
        SoloistStage::Ready | SoloistStage::Expired | SoloistStage::Failed => {
            Some(SetupStep::Closed)
        }
    }
}

/// Returns the step that follows signing in.
pub fn after_sign_in(facts: Facts) -> SetupStep {
    if facts.ask_extras {
        return SetupStep::Extras;
    }
    match facts.player {
        PlayerSetup::Done => SetupStep::Done,
        PlayerSetup::Pending | PlayerSetup::Later => player_step(facts.stage, SetupStep::Pairing),
    }
}

/// Returns the step for the player. `unsure` is the answer while the stage doesn't say.
pub fn player_step(stage: SoloistStage, unsure: SetupStep) -> SetupStep {
    match stage {
        SoloistStage::NotInstalled
        | SoloistStage::Installing
        | SoloistStage::NeedsKey
        | SoloistStage::Expired => SetupStep::Player,
        SoloistStage::NeedsPairing => SetupStep::Pairing,
        SoloistStage::Ready => SetupStep::Done,
        SoloistStage::Checking | SoloistStage::Starting | SoloistStage::Failed => unsure,
    }
}

/// Returns the step to show after something changed while `step` was open.
pub fn follow(step: SetupStep, facts: Facts) -> SetupStep {
    let ready_to_go_on = facts.has_client_id && facts.signed_in;
    match step {
        SetupStep::Welcome | SetupStep::SignIn if ready_to_go_on => after_sign_in(facts),
        SetupStep::SignIn if !facts.has_client_id => SetupStep::App,
        SetupStep::Player | SetupStep::Pairing => player_step(facts.stage, step),
        _ => step,
    }
}

/// Explains why a text isn't a Client ID. Returns an empty string if it is one or is empty.
pub fn client_id_problem(text: &str) -> String {
    let text = text.trim();
    if text.is_empty() || is_client_id(text) {
        return String::new();
    }
    if text.contains("127.0.0.1") {
        return "That's the redirect address. Paste the Client ID from your app's page.".into();
    }
    if text.contains("://") || text.contains(".com") {
        return "That looks like a web address. Paste the Client ID from your app's page.".into();
    }
    if text.len() != 32 {
        return "Invalid Character Length".into();
    }
    "That isn't a Client ID. It only has the digits 0 to 9 and the letters a to f.".into()
}

pub fn is_client_id(text: &str) -> bool {
    SpotifyClient::check_client_id(text).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    const NEW: Facts = Facts {
        has_client_id: false,
        signed_in: false,
        ask_extras: false,
        stage: SoloistStage::NotInstalled,
        player: PlayerSetup::Pending,
    };
    const SIGNED_IN: Facts = Facts {
        has_client_id: true,
        signed_in: true,
        ..NEW
    };

    #[test]
    fn starts_at_the_first_step_that_is_not_done() {
        assert_eq!(at_start(NEW), Some(SetupStep::Welcome));
        let with_id = Facts {
            has_client_id: true,
            ..NEW
        };
        assert_eq!(at_start(with_id), Some(SetupStep::SignIn));
        for (stage, step) in [
            (SoloistStage::NotInstalled, Some(SetupStep::Player)),
            (SoloistStage::NeedsKey, Some(SetupStep::Player)),
            (SoloistStage::NeedsPairing, Some(SetupStep::Pairing)),
            (SoloistStage::Ready, Some(SetupStep::Closed)),
            (SoloistStage::Expired, Some(SetupStep::Closed)),
            (SoloistStage::Failed, Some(SetupStep::Closed)),
            (SoloistStage::Starting, None),
        ] {
            assert_eq!(at_start(Facts { stage, ..SIGNED_IN }), step, "{stage:?}");
        }
    }

    #[test]
    fn a_paired_player_never_opens_the_setup() {
        for stage in [
            SoloistStage::Starting,
            SoloistStage::NeedsPairing,
            SoloistStage::NotInstalled,
        ] {
            let facts = Facts {
                stage,
                player: PlayerSetup::Done,
                ..SIGNED_IN
            };
            assert_eq!(at_start(facts), Some(SetupStep::Closed), "{facts:?}");
        }
    }

    #[test]
    fn a_skipped_player_goes_back_to_the_player_steps() {
        for (stage, step) in [
            (SoloistStage::NotInstalled, Some(SetupStep::Player)),
            (SoloistStage::NeedsKey, Some(SetupStep::Player)),
            (SoloistStage::Expired, Some(SetupStep::Player)),
            (SoloistStage::NeedsPairing, Some(SetupStep::Pairing)),
            (SoloistStage::Failed, Some(SetupStep::Pairing)),
            (SoloistStage::Ready, Some(SetupStep::Closed)),
            (SoloistStage::Starting, None),
        ] {
            let facts = Facts {
                stage,
                player: PlayerSetup::Later,
                ..SIGNED_IN
            };
            assert_eq!(at_start(facts), step, "{stage:?}");
        }
    }

    #[test]
    fn signing_in_skips_what_is_done() {
        let after = |stage, player| {
            after_sign_in(Facts {
                stage,
                player,
                ..SIGNED_IN
            })
        };
        let pending = PlayerSetup::Pending;
        assert_eq!(
            after(SoloistStage::NotInstalled, pending),
            SetupStep::Player
        );
        assert_eq!(after(SoloistStage::Starting, pending), SetupStep::Pairing);
        assert_eq!(after(SoloistStage::Ready, pending), SetupStep::Done);
        assert_eq!(
            after(SoloistStage::NotInstalled, PlayerSetup::Later),
            SetupStep::Player
        );
    }

    #[test]
    fn the_extra_features_are_asked_about_right_after_signing_in() {
        let unasked = Facts {
            ask_extras: true,
            ..SIGNED_IN
        };
        assert_eq!(after_sign_in(unasked), SetupStep::Extras);
        for player in [PlayerSetup::Pending, PlayerSetup::Later, PlayerSetup::Done] {
            let facts = Facts { player, ..unasked };
            assert_eq!(at_start(facts), Some(SetupStep::Extras), "{player:?}");
        }
        let signed_out = Facts {
            signed_in: false,
            ..unasked
        };
        assert_eq!(at_start(signed_out), Some(SetupStep::SignIn));
    }

    #[test]
    fn the_player_steps_follow_the_player() {
        let next = |step, stage| follow(step, Facts { stage, ..SIGNED_IN });
        // Soloist says it is starting for a moment after an install.
        assert_eq!(
            next(SetupStep::Player, SoloistStage::Starting),
            SetupStep::Player
        );
        assert_eq!(
            next(SetupStep::Player, SoloistStage::NeedsPairing),
            SetupStep::Pairing
        );
        assert_eq!(
            next(SetupStep::Pairing, SoloistStage::Ready),
            SetupStep::Done
        );
        assert_eq!(
            next(SetupStep::Pairing, SoloistStage::Failed),
            SetupStep::Pairing
        );
        assert_eq!(
            next(SetupStep::Pairing, SoloistStage::Expired),
            SetupStep::Player
        );
    }

    #[test]
    fn client_ids_are_checked_and_explained() {
        let id = "0123456789abcdef0123456789ABCDEF";
        assert!(is_client_id(&format!("  {id}\n")));
        assert_eq!(client_id_problem(id), "");
        assert_eq!(client_id_problem("   "), "");
        for (text, explained) in [
            ("abc123", "Invalid Character Length"),
            (&*format!("{id}0"), "Invalid Character Length"),
            ("my secret", "Invalid Character Length"),
            (&*"g".repeat(32), "isn't a Client ID"),
            ("https://developer.spotify.com/dashboard", "web address"),
            ("http://127.0.0.1:8989/login", "redirect address"),
        ] {
            assert!(!is_client_id(text), "{text}");
            assert!(client_id_problem(text).contains(explained), "{text}");
        }
    }
}
