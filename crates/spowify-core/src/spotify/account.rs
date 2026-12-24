//! Checks whether the signed-in account can use the app.

use reqwest::Method;
use serde::{Deserialize, Serialize};

use crate::error::ErrorKind;

use super::SpotifyClient;

/// No device has this ID, so a playback request for it can't start or stop anything.
const NO_DEVICE: &str = "spowify-premium-check";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AccountProblem {
    /// The account that signed in doesn't have Premium.
    NoPremium,
    /// Spotify won't let the developer app read the account. The app's owner may lack Premium, or
    /// the account isn't listed in the app's user management.
    Refused,
}

impl SpotifyClient {
    /// Returns why the account can't be used, or `None` if nothing shows that it can't.
    pub async fn account_problem(&self) -> Option<AccountProblem> {
        match self.send(Method::GET, "/me", &[], None).await {
            Err(error) if error.kind == ErrorKind::PremiumRequired => {
                return Some(AccountProblem::NoPremium);
            }
            Err(error) if error.kind == ErrorKind::Forbidden => {
                return Some(AccountProblem::Refused);
            }
            _ => {}
        }
        // `/me` doesn't say what the account pays for, but the player refuses free accounts.
        let query = [("device_id", NO_DEVICE)];
        match self
            .send(Method::PUT, "/me/player/play", &query, None)
            .await
        {
            Err(error) if error.kind == ErrorKind::PremiumRequired => {
                Some(AccountProblem::NoPremium)
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::testing::{Reply, Server, signed_in};
    use super::*;

    const PREMIUM: &str = r#"{"error":{"status":403,"reason":"PREMIUM_REQUIRED"}}"#;

    /// Answers `/me` with `me` and everything else with `play`.
    async fn server(me: Reply, play: Reply) -> Server {
        Server::api(move |request| {
            if request.path == "/me" {
                me.clone()
            } else {
                play.clone()
            }
        })
        .await
    }

    async fn check(me: Reply, play: Reply) -> (Option<AccountProblem>, Vec<String>) {
        let server = server(me, play).await;
        let found = signed_in(&server).account_problem().await;
        let paths = server.api_requests().into_iter().map(|r| r.path);
        (found, paths.collect())
    }

    #[tokio::test]
    async fn a_free_account_is_refused_by_the_player() {
        let (found, paths) = check(Reply::json("{}"), Reply::new(403, PREMIUM)).await;

        assert_eq!(found, Some(AccountProblem::NoPremium));
        assert_eq!(paths, ["/me", "/me/player/play"]);
    }

    #[tokio::test]
    async fn only_a_sure_sign_blocks_an_account() {
        let other = r#"{"error":{"status":403,"reason":"UNKNOWN"}}"#;
        for play in [
            Reply::new(
                404,
                r#"{"error":{"status":404,"reason":"NO_ACTIVE_DEVICE"}}"#,
            ),
            Reply::new(204, ""),
            Reply::new(403, other),
            Reply::new(403, "Forbidden"),
            Reply::new(429, "").retry_after(120),
            Reply::new(502, ""),
        ] {
            let (found, _) = check(Reply::json("{}"), play).await;

            assert_eq!(found, None);
        }
    }

    #[tokio::test]
    async fn an_account_spotify_will_not_read_is_refused() {
        let (found, paths) = check(Reply::new(403, "Forbidden"), Reply::json("{}")).await;

        assert_eq!(found, Some(AccountProblem::Refused));
        assert_eq!(paths, ["/me"]);
    }

    #[tokio::test]
    async fn no_network_passes_as_fine() {
        let client = signed_in(&Server::offline());

        assert_eq!(client.account_problem().await, None);
    }
}
