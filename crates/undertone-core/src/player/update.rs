//! Installs Soloist and updates it before it expires.

use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use tokio::sync::{oneshot, watch};
use tokio::time::timeout;

use super::client::Soloist;
use super::install::{self, Staged};
use super::process::{Control, is_playing, read_build, stopped};
use crate::error::{AppError, ErrorKind, Result};
use crate::model::PlayerState;

const CHECK_INTERVAL_SECS: u64 = 24 * 60 * 60;
/// A file that records when Spotify was last asked for a newer build.
const CHECK_FILE: &str = "undertone-update-check";
/// How long playback must be stopped before updating. Longer than the gap between two songs.
const QUIET_TIME: Duration = Duration::from_secs(30);
const REQUESTED: &str = "staging";
const BACKGROUND: &str = "update";

impl Soloist {
    /// Downloads the latest Soloist from Spotify and restarts with it.
    pub async fn install(&self) -> Result<()> {
        let Ok(_installing) = self.shared.installing.try_lock() else {
            return Err(AppError::new(
                ErrorKind::PlayerUnavailable,
                "Soloist is already being installed.",
            ));
        };
        let result = self.download_and_swap().await;
        self.shared.set_install_progress(None);
        result
    }

    async fn download_and_swap(&self) -> Result<()> {
        let progress = |received, total| {
            self.shared.set_install_progress(Some((received, total)));
        };
        let staged = install::prepare(&self.config.executable, REQUESTED, progress).await?;
        self.swap(staged, false).await?;
        Ok(())
    }

    /// Updates Soloist if it expires within 14 days and Spotify has a newer build.
    ///
    /// Checks at most once a day. Soloist keeps running during the download, and the update waits
    /// until nothing is playing.
    pub async fn update_if_due(&self) -> Result<()> {
        let executable = &self.config.executable;
        let Some(current) = read_build(executable).await else {
            return Ok(());
        };
        let now = unix_now();
        if !current.expires_soon(now) {
            return Ok(());
        }
        let staged = match install::ready(executable, BACKGROUND).await {
            Some(staged) if staged.build.built_at > current.built_at => staged,
            _ => {
                if !check_due(&self.config.data_dir, now).await {
                    return Ok(());
                }
                let downloaded = install::prepare(executable, BACKGROUND, |_, _| {}).await;
                // Don't count a failed check while offline, so that it runs again soon.
                if !matches!(&downloaded, Err(error) if error.kind == ErrorKind::Network) {
                    record_check(&self.config.data_dir, now).await;
                }
                let staged = downloaded?;
                if staged.build.built_at <= current.built_at {
                    install::discard(&staged).await;
                    return Ok(());
                }
                staged
            }
        };
        self.swap_when_quiet(staged).await
    }

    async fn swap_when_quiet(&self, staged: Staged) -> Result<()> {
        loop {
            wait_until_quiet(self.shared.state.subscribe(), QUIET_TIME).await;
            // The user may have installed a build during the wait.
            let current = read_build(&self.config.executable).await;
            if current.is_some_and(|current| current.built_at >= staged.build.built_at) {
                install::discard(&staged).await;
                return Ok(());
            }
            if self.swap(staged.clone(), true).await? {
                return Ok(());
            }
        }
    }

    pub(super) async fn swap(&self, staged: Staged, only_if_quiet: bool) -> Result<bool> {
        let (reply, result) = oneshot::channel();
        self.tell(Control::Swap {
            staged,
            only_if_quiet,
            reply,
        })
        .await?;
        result.await.map_err(|_| stopped())?
    }
}

/// Waits until nothing has played for `settle`.
async fn wait_until_quiet(mut state: watch::Receiver<PlayerState>, settle: Duration) {
    loop {
        // An error means the player has stopped, so nothing is playing.
        if state
            .wait_for(|state| !is_playing(state.status))
            .await
            .is_err()
        {
            return;
        }
        let resumed = timeout(settle, state.wait_for(|state| is_playing(state.status))).await;
        if !matches!(resumed, Ok(Ok(_))) {
            return;
        }
    }
}

async fn check_due(data_dir: &Path, now: u64) -> bool {
    let last = tokio::fs::read_to_string(data_dir.join(CHECK_FILE))
        .await
        .ok()
        .and_then(|text| text.trim().parse::<u64>().ok());
    // If the saved time is in the future, the clock was wrong, so check again.
    last.is_none_or(|last| last > now || now - last >= CHECK_INTERVAL_SECS)
}

async fn record_check(data_dir: &Path, now: u64) {
    let written = async {
        tokio::fs::create_dir_all(data_dir).await?;
        tokio::fs::write(data_dir.join(CHECK_FILE), now.to_string()).await
    };
    if let Err(error) = written.await {
        tracing::warn!(%error, "could not record the update check");
    }
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::model::PlaybackStatus;
    use crate::player::client::Shared;
    use crate::player::fake::{TempDir, detached};

    #[tokio::test]
    async fn the_update_check_is_remembered_for_a_day() {
        let dir = TempDir::new("check");
        assert!(check_due(dir.path(), 1_000_000).await);

        record_check(dir.path(), 1_000_000).await;

        assert!(!check_due(dir.path(), 1_000_000 + CHECK_INTERVAL_SECS - 1).await);
        assert!(check_due(dir.path(), 1_000_000 + CHECK_INTERVAL_SECS).await);
        assert!(check_due(dir.path(), 999_999).await);
    }

    #[tokio::test]
    async fn nothing_happens_without_a_readable_build() {
        let (player, mut messages) = detached(Arc::new(Shared::new("Test".into())));

        player.update_if_due().await.expect("nothing to do");

        assert!(messages.try_recv().is_err());
    }

    #[tokio::test]
    async fn waits_for_playback_to_stay_stopped() {
        let playing = |status| PlayerState {
            status,
            ..PlayerState::default()
        };
        let state = watch::Sender::new(playing(PlaybackStatus::Playing));
        let waiting = tokio::spawn(wait_until_quiet(
            state.subscribe(),
            Duration::from_millis(200),
        ));

        // A short pause, like the one between two songs.
        state.send_replace(playing(PlaybackStatus::Idle));
        tokio::time::sleep(Duration::from_millis(20)).await;
        state.send_replace(playing(PlaybackStatus::Playing));
        tokio::time::sleep(Duration::from_millis(400)).await;
        assert!(!waiting.is_finished());

        state.send_replace(playing(PlaybackStatus::Paused));
        timeout(Duration::from_secs(5), waiting)
            .await
            .expect("in time")
            .expect("joins");
    }
}
