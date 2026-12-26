//! Checks for a newer version, and downloads and starts its installer.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use spowify_core::error::{AppError, ErrorKind, Result};
use spowify_core::releases::{self, Http, Release};
use tokio::sync::watch;

/// How long to leave GitHub alone if it limits requests and doesn't say for how long.
const BUSY_WAIT: Duration = Duration::from_secs(10 * 60);

const NOT_CHECKED: &str = "Couldn't check for updates.";

#[derive(Debug, Clone, Default, PartialEq)]
pub enum UpdateState {
    #[default]
    Idle,
    Checking,
    Current,
    Available(String),
    /// The share that has arrived, from 0 to 1.
    Downloading(f32),
    /// The installer has started, so the app has to close.
    Installing,
    Failed(String),
}

pub struct Updates<H> {
    http: H,
    /// Where the installer is saved.
    folder: PathBuf,
    state: watch::Sender<UpdateState>,
    found: Mutex<Option<Release>>,
    limited_until: Mutex<Option<Instant>>,
}

impl<H: Http> Updates<H> {
    pub fn new(http: H, folder: PathBuf) -> Self {
        Self {
            http,
            folder,
            state: watch::Sender::new(UpdateState::Idle),
            found: Mutex::default(),
            limited_until: Mutex::default(),
        }
    }

    pub fn watch(&self) -> watch::Receiver<UpdateState> {
        self.state.subscribe()
    }

    /// Marks a check or download as running. Returns false if one already is.
    fn start(&self, state: UpdateState) -> bool {
        self.state.send_if_modified(|current| {
            let busy = matches!(
                current,
                UpdateState::Checking | UpdateState::Downloading(_) | UpdateState::Installing
            );
            if !busy {
                *current = state;
            }
            !busy
        })
    }

    pub async fn check(&self) {
        if lock(&self.limited_until).is_some_and(|until| Instant::now() < until) {
            self.state
                .send_replace(UpdateState::Failed(NOT_CHECKED.into()));
            return;
        }
        if !self.start(UpdateState::Checking) {
            return;
        }
        let current = env!("CARGO_PKG_VERSION");
        let state = match releases::newer(&self.http, current, cfg!(windows)).await {
            Ok(Some(release)) => {
                let version = release.version.clone();
                *lock(&self.found) = Some(release);
                UpdateState::Available(version)
            }
            Ok(None) => UpdateState::Current,
            Err(error) => {
                tracing::debug!(%error, "could not check for updates");
                if error.kind == ErrorKind::RateLimited {
                    let wait = error
                        .retry_after_secs
                        .map_or(BUSY_WAIT, Duration::from_secs);
                    *lock(&self.limited_until) = Instant::now().checked_add(wait);
                }
                UpdateState::Failed(NOT_CHECKED.into())
            }
        };
        self.state.send_replace(state);
    }

    /// Downloads the found version and runs its installer. Where the app can't install it, `open`
    /// shows the release's page.
    pub async fn install(
        &self,
        open: impl FnOnce(&str) -> Result<()>,
        run: impl FnOnce(&Path) -> Result<()>,
    ) -> Result<()> {
        let Some(release) = lock(&self.found).clone() else {
            return Ok(());
        };
        if !release.can_install() {
            return open(&release.page);
        }
        if !self.start(UpdateState::Downloading(0.0)) {
            return Ok(());
        }
        let progress = |received: u64, total: Option<u64>| {
            if let Some(total) = total.filter(|total| *total > 0) {
                // Whole percents keep the number of redraws low.
                let share = (received * 100 / total) as f32 / 100.0;
                self.state.send_if_modified(|state| {
                    let next = UpdateState::Downloading(share);
                    let changed = *state != next;
                    *state = next;
                    changed
                });
            }
        };
        let started = releases::download(&self.http, &release, &self.folder, progress)
            .await
            .and_then(|path| run(&path));
        match started {
            Ok(()) => {
                self.state.send_replace(UpdateState::Installing);
            }
            Err(error) => {
                self.state.send_replace(UpdateState::Failed(error.message));
            }
        }
        Ok(())
    }
}

/// Starts the installer, which keeps running after the app closes.
pub fn run_installer(path: &Path) -> Result<()> {
    std::process::Command::new(path)
        .spawn()
        .map(drop)
        .map_err(|error| {
            tracing::warn!(%error, "could not start the installer");
            AppError::new(ErrorKind::Internal, "Couldn't start the installer.")
        })
}

fn lock<T>(value: &Mutex<T>) -> MutexGuard<'_, T> {
    value.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU32, Ordering};

    use spowify_core::releases::Reply;

    use super::*;

    /// Gives the same answer to everything.
    struct Fake {
        status: u16,
        asked: AtomicU32,
    }

    impl Http for Fake {
        async fn get(&self, _: &str, _: impl FnMut(u64, Option<u64>) + Send) -> Result<Reply> {
            self.asked.fetch_add(1, Ordering::Relaxed);
            Ok(Reply {
                status: self.status,
                retry_after_secs: None,
                body: br#"{"tag_name": "v999.0.0"}"#.to_vec(),
            })
        }
    }

    fn updates(status: u16) -> Updates<Fake> {
        let fake = Fake {
            status,
            asked: AtomicU32::new(0),
        };
        Updates::new(fake, std::env::temp_dir())
    }

    #[tokio::test]
    async fn a_private_repository_fails_quietly() {
        let updates = updates(404);

        updates.check().await;

        assert_eq!(
            *updates.watch().borrow(),
            UpdateState::Failed(NOT_CHECKED.into())
        );
    }

    #[tokio::test]
    async fn a_limit_is_respected() {
        let updates = updates(429);

        updates.check().await;
        updates.check().await;

        assert_eq!(updates.http.asked.load(Ordering::Relaxed), 1);
    }

    #[tokio::test]
    async fn without_an_installer_the_page_is_opened() {
        let updates = updates(200);
        updates.check().await;
        assert_eq!(
            *updates.watch().borrow(),
            UpdateState::Available("999.0.0".into())
        );

        let mut opened = String::new();
        updates
            .install(
                |page| {
                    opened = page.to_owned();
                    Ok(())
                },
                |_| panic!("there is nothing to run"),
            )
            .await
            .unwrap();

        assert!(opened.ends_with("/releases/tag/v999.0.0"), "{opened}");
    }
}
