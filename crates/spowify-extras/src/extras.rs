//! Keeps the session connected while the user wants it.

use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime};

use spowify_core::error::{AppError, ErrorKind, Result};
use spowify_core::paths::Paths;
use spowify_core::spotify::SecretStore;
use spowify_core::{App, ExtrasChoice};
use tokio::sync::watch;
use tokio::task::JoinHandle;
use tokio::time::Instant;

use crate::approval::Approval;
use crate::librespot::Librespot;
use crate::link::{ConnectError, Connector, Link, Login};
use crate::reads::Memory;
use crate::storage::{Mark, SessionSecret, Vault};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(30);
const FIRST_WAIT: Duration = Duration::from_secs(2);
const LONGEST_WAIT: Duration = Duration::from_secs(5 * 60);
/// A connection that lasted this long starts the waits from the beginning.
const STEADY: Duration = Duration::from_secs(60);
const CHECK_EVERY: Duration = Duration::from_secs(2);
/// How long to keep the mark if Spotify never says what kind of account it is.
const MARK_LIMIT: Duration = Duration::from_secs(30);
/// A gap this much longer than planned means the computer slept.
const SLEPT: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    /// The user turned the extra features down.
    Declined,
    /// Waiting for the Web API sign-in.
    SignedOut,
    NeedsApproval,
    /// Waiting for the user to approve in the browser.
    Approving,
    Connecting,
    Ready,
    Failed(Failure),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Failure {
    #[error("This account may not have Premium.")]
    NotPremium,
    /// The app stopped while connecting, perhaps because the account has no Premium.
    #[error("The last connection didn't finish.")]
    Unfinished,
    #[error("That is a different Spotify account from the one you signed in with.")]
    WrongAccount,
    #[error("Couldn't reach Spotify. Trying again soon.")]
    Network,
    #[error("Couldn't save the files that the extra features need.")]
    Storage,
}

/// Saves what the user chose.
pub trait ChoiceStore: Send + Sync + 'static {
    fn save(&self, choice: ExtrasChoice) -> Pin<Box<dyn Future<Output = Result<()>> + Send + '_>>;
}

impl ChoiceStore for App {
    fn save(&self, choice: ExtrasChoice) -> Pin<Box<dyn Future<Output = Result<()>> + Send + '_>> {
        Box::pin(self.save_extras_choice(choice))
    }
}

/// The extra features. Call `shutdown` before exiting.
pub struct Extras<C: Connector = Librespot> {
    shared: Arc<Shared<C>>,
    task: Mutex<Option<JoinHandle<()>>>,
}

/// What decides whether to connect. A change restarts the connection.
#[derive(Clone)]
struct Wanted {
    choice: ExtrasChoice,
    account: Option<String>,
    /// The number of the newest approval. A change cancels the older ones.
    approval: u64,
    approving: bool,
    /// The token of a new approval, until the session has used it.
    token: Option<String>,
    attempt: u64,
}

pub(crate) struct Connected<L> {
    pub link: L,
    pub memory: Arc<Memory>,
}

struct Shared<C: Connector> {
    connector: C,
    vault: Vault,
    choices: Arc<dyn ChoiceStore>,
    /// Locked while saving the choice.
    saving: tokio::sync::Mutex<()>,
    mark: PathBuf,
    approval: Approval,
    wanted: watch::Sender<Wanted>,
    status: watch::Sender<Status>,
    current: Mutex<Option<Arc<Connected<C::Link>>>>,
    approval_port: tokio::sync::Mutex<()>,
}

impl Extras {
    /// Starts in the background. Nothing connects until `set_account` is called.
    pub fn start(
        paths: &Paths,
        choice: ExtrasChoice,
        choices: Arc<dyn ChoiceStore>,
    ) -> Result<Self> {
        Ok(Self::with_parts(
            Librespot::new()?,
            Arc::new(SessionSecret),
            choices,
            &paths.config_dir,
            choice,
            Approval::new()?,
        ))
    }
}

impl<C: Connector> Extras<C> {
    pub(crate) fn with_parts(
        connector: C,
        secrets: Arc<dyn SecretStore>,
        choices: Arc<dyn ChoiceStore>,
        config_dir: &Path,
        choice: ExtrasChoice,
        approval: Approval,
    ) -> Self {
        let wanted = Wanted {
            choice,
            account: None,
            approval: 0,
            approving: false,
            token: None,
            attempt: 0,
        };
        let shared = Arc::new(Shared {
            connector,
            vault: Vault::new(secrets),
            choices,
            saving: tokio::sync::Mutex::default(),
            mark: Mark::path(config_dir),
            approval,
            status: watch::Sender::new(idle_status(&wanted).unwrap_or(Status::SignedOut)),
            wanted: watch::Sender::new(wanted),
            current: Mutex::default(),
            approval_port: tokio::sync::Mutex::default(),
        });
        let task = tokio::spawn(Arc::clone(&shared).supervise());
        Self {
            shared,
            task: Mutex::new(Some(task)),
        }
    }

    #[must_use]
    pub fn status(&self) -> watch::Receiver<Status> {
        self.shared.status.subscribe()
    }

    /// Sets the user ID of the Web API sign-in. `None` closes the session.
    pub fn set_account(&self, account: Option<&str>) {
        self.shared.wanted.send_if_modified(|wanted| {
            let changed = wanted.account.as_deref() != account;
            if changed {
                wanted.account = account.map(str::to_owned);
            }
            changed
        });
    }

    /// Turns the extra features on and asks the user to approve in the browser. Don't drop it
    /// unfinished.
    pub async fn accept(&self, open_url: impl FnOnce(&str) -> Result<()>) -> Result<()> {
        let shared = &self.shared;
        let mine = shared.begin_approval();
        if let Err(error) = shared.save_choice().await {
            shared.finish_approval(mine, None);
            return Err(error);
        }
        Mark::clear(&shared.mark);
        let approval = async {
            let _port = shared.approval_port.lock().await;
            shared.approval.run(open_url).await
        };
        let token = tokio::select! {
            biased;
            () = shared.superseded(mine) => return Err(cancelled()),
            token = approval => token,
        };
        if !shared.finish_approval(mine, token.as_ref().ok().cloned()) {
            return Err(cancelled());
        }
        token.map(drop)
    }

    /// Cancels the approval in progress, if there is one.
    pub fn cancel(&self) {
        self.shared.wanted.send_if_modified(|wanted| {
            if !wanted.approving {
                return false;
            }
            wanted.approval += 1;
            wanted.approving = false;
            true
        });
    }

    /// Turns the extra features down and forgets the approval.
    pub async fn decline(&self) -> Result<()> {
        self.forget(ExtrasChoice::Declined).await
    }

    /// Closes the session, forgets the approval and clears the choice, so that setup asks again.
    pub async fn sign_out(&self) -> Result<()> {
        self.set_account(None);
        self.forget(ExtrasChoice::NotAsked).await
    }

    async fn forget(&self, choice: ExtrasChoice) -> Result<()> {
        let shared = &self.shared;
        let mut mine = 0;
        shared.wanted.send_modify(|wanted| {
            wanted.approval += 1;
            mine = wanted.approval;
            wanted.approving = false;
            wanted.choice = choice;
            wanted.token = None;
        });
        shared.close();
        Mark::clear(&shared.mark);
        let saved = shared.save_choice().await;
        // A newer approval's credential stays.
        let deleted = shared
            .vault
            .delete_if(move |saved_by| saved_by <= mine)
            .await;
        saved.and(deleted)
    }

    /// Tries to connect again after a failure.
    pub fn retry(&self) {
        Mark::clear(&self.shared.mark);
        self.shared.wanted.send_modify(|wanted| wanted.attempt += 1);
    }

    /// Closes the session and stops.
    pub async fn shutdown(&self) {
        self.cancel();
        let task = lock(&self.task).take();
        if let Some(task) = task {
            task.abort();
            // It ends with a "cancelled" error.
            let _ = task.await;
        }
    }

    /// Returns the session, if it is connected.
    pub(crate) fn connected(&self) -> Option<Arc<Connected<C::Link>>> {
        lock(&self.shared.current)
            .clone()
            .filter(|connected| !connected.link.is_closed())
    }
}

impl<C: Connector> Drop for Extras<C> {
    fn drop(&mut self) {
        if let Some(task) = lock(&self.task).take() {
            task.abort();
        }
    }
}

/// Returns the status if there is no reason to connect.
fn idle_status(wanted: &Wanted) -> Option<Status> {
    match wanted.choice {
        ExtrasChoice::Declined => Some(Status::Declined),
        _ if wanted.approving => Some(Status::Approving),
        ExtrasChoice::NotAsked => Some(Status::NeedsApproval),
        ExtrasChoice::Accepted if wanted.account.is_none() => Some(Status::SignedOut),
        ExtrasChoice::Accepted => None,
    }
}

/// Closes the published session when dropped.
struct Published<'a, C: Connector>(&'a Shared<C>);

impl<C: Connector> Drop for Published<'_, C> {
    fn drop(&mut self) {
        self.0.close();
    }
}

impl<C: Connector> Shared<C> {
    async fn supervise(self: Arc<Self>) {
        let mut changes = self.wanted.subscribe();
        loop {
            let wanted = changes.borrow_and_update().clone();
            let run = async {
                let end = self.run(wanted).await;
                self.set_status(end);
                std::future::pending::<()>().await;
            };
            tokio::select! {
                () = run => {}
                changed = changes.changed() => if changed.is_err() { return },
            }
        }
    }

    fn set_status(&self, status: Status) {
        self.status.send_if_modified(|current| {
            let changed = *current != status;
            *current = status;
            changed
        });
    }

    fn close(&self) {
        if let Some(connected) = lock(&self.current).take() {
            connected.link.close();
        }
    }

    /// Turns the choice on and returns the number of a new approval.
    fn begin_approval(&self) -> u64 {
        let mut mine = 0;
        self.wanted.send_modify(|wanted| {
            wanted.approval += 1;
            mine = wanted.approval;
            wanted.choice = ExtrasChoice::Accepted;
            wanted.approving = true;
        });
        mine
    }

    /// Applies the result of an approval. Returns false if it was cancelled.
    fn finish_approval(&self, mine: u64, token: Option<String>) -> bool {
        self.wanted.send_if_modified(|wanted| {
            if wanted.approval != mine {
                return false;
            }
            wanted.approving = false;
            wanted.token = token;
            wanted.attempt += 1;
            true
        })
    }

    /// Waits until the approval is cancelled.
    async fn superseded(&self, mine: u64) {
        let mut wanted = self.wanted.subscribe();
        // This can't fail while `self` holds the sender.
        let _ = wanted.wait_for(|wanted| wanted.approval != mine).await;
    }

    /// Saves the choice as it is now, so that the last save is always the newest one.
    async fn save_choice(&self) -> Result<()> {
        let _turn = self.saving.lock().await;
        let choice = self.wanted.borrow().choice;
        self.choices.save(choice).await
    }

    /// Returns a check of whether the connection made for `run` is still wanted.
    fn still_wanted(&self, run: &Wanted) -> impl FnOnce() -> bool + Send + 'static {
        let wanted = self.wanted.subscribe();
        let (approval, account) = (run.approval, run.account.clone());
        move || {
            let now = wanted.borrow();
            now.choice == ExtrasChoice::Accepted
                && now.approval == approval
                && now.account == account
        }
    }

    /// Connects and reconnects. Returns the status to stay in when there is no point in going on.
    async fn run(&self, wanted: Wanted) -> Status {
        if let Some(status) = idle_status(&wanted) {
            return status;
        }
        if self.mark.exists() {
            return Status::Failed(Failure::Unfinished);
        }
        let account = wanted.account.as_deref().unwrap_or_default();
        let mut login = match &wanted.token {
            Some(token) => Login::Token(token.clone()),
            None => match self.vault.load().await {
                Ok(Some(saved)) => Login::Saved(saved),
                Ok(None) => return Status::NeedsApproval,
                Err(_) => return Status::Failed(Failure::Storage),
            },
        };

        let memory = Arc::new(Memory::default());
        let mut wait = FIRST_WAIT;
        loop {
            self.set_status(Status::Connecting);
            let Ok(mark) = Mark::set(&self.mark) else {
                return Status::Failed(Failure::Storage);
            };
            let connecting = tokio::time::timeout(CONNECT_TIMEOUT, self.connector.connect(&login));
            match connecting.await {
                Ok(Ok(link)) => {
                    if !link.username().eq_ignore_ascii_case(account) {
                        link.close();
                        self.forget_credential(&wanted).await;
                        return Status::Failed(Failure::WrongAccount);
                    }
                    if let Some(saved) = self.keep_credential(&wanted, &link).await {
                        login = Login::Saved(saved);
                    }
                    let connected = Arc::new(Connected {
                        link,
                        memory: Arc::clone(&memory),
                    });
                    *lock(&self.current) = Some(Arc::clone(&connected));
                    let published = Published(self);
                    self.set_status(Status::Ready);
                    let since = Instant::now();
                    watch_link(&connected.link, mark).await;
                    drop(published);
                    if since.elapsed() >= STEADY {
                        wait = FIRST_WAIT;
                    }
                    self.set_status(Status::Connecting);
                }
                Ok(Err(ConnectError::Refused)) => {
                    self.forget_credential(&wanted).await;
                    return Status::NeedsApproval;
                }
                Ok(Err(ConnectError::NotPremium)) => return Status::Failed(Failure::NotPremium),
                Ok(Err(ConnectError::Network)) | Err(_) => {
                    drop(mark);
                    self.set_status(Status::Failed(Failure::Network));
                }
            }
            tokio::time::sleep(wait).await;
            wait = (wait * 2).min(LONGEST_WAIT);
        }
    }

    /// Saves the reusable credential and drops the approval's token.
    async fn keep_credential(&self, run: &Wanted, link: &C::Link) -> Option<String> {
        let credential = link.credential()?;
        let saved = self
            .vault
            .save_if(credential.clone(), run.approval, self.still_wanted(run))
            .await;
        match saved {
            Ok(true) => {}
            Ok(false) => return None,
            Err(error) => {
                tracing::warn!(%error, "could not save the session's credential");
                return None;
            }
        }
        self.drop_token(run);
        Some(credential)
    }

    async fn forget_credential(&self, run: &Wanted) {
        self.drop_token(run);
        let wanted = self.still_wanted(run);
        if let Err(error) = self.vault.delete_if(|_| wanted()).await {
            tracing::warn!(%error, "could not remove the session's credential");
        }
    }

    fn drop_token(&self, run: &Wanted) {
        self.wanted.send_if_modified(|wanted| {
            if wanted.approval == run.approval {
                wanted.token = None;
            }
            // Not a change that should restart the connection.
            false
        });
    }
}

/// Waits until the connection is lost, removing the mark once it is safe.
async fn watch_link(link: &impl Link, mark: Mark) {
    let mut mark = Some(mark);
    let since = Instant::now();
    loop {
        let before = SystemTime::now();
        tokio::time::sleep(CHECK_EVERY).await;
        if mark.is_some() && (link.is_premium() || since.elapsed() >= MARK_LIMIT) {
            mark = None;
        }
        let slept = before.elapsed().is_ok_and(|gap| gap > CHECK_EVERY + SLEPT);
        if link.is_closed() || slept {
            return;
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn cancelled() -> AppError {
    AppError::new(ErrorKind::NotSignedIn, "The approval was cancelled.")
}

#[cfg(test)]
mod tests;
