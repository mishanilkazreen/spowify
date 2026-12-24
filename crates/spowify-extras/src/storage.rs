//! What the session keeps between runs: its credential and the "connecting" mark.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use spowify_core::error::{AppError, ErrorKind, Result};
use spowify_core::spotify::SecretStore;

const SERVICE: &str = "spowify";
const ACCOUNT: &str = "spotify-session";
const MARK_FILE: &str = "extras-connecting";

/// The session's entry in the system's credential store.
pub struct SessionSecret;

impl SessionSecret {
    fn entry() -> Result<keyring::Entry> {
        keyring::Entry::new(SERVICE, ACCOUNT).map_err(|_| unavailable())
    }
}

impl SecretStore for SessionSecret {
    fn load(&self) -> Result<Option<String>> {
        match Self::entry()?.get_secret() {
            Ok(bytes) => String::from_utf8(bytes)
                .map(Some)
                .map_err(|_| unavailable()),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(_) => Err(unavailable()),
        }
    }

    fn save(&self, secret: &str) -> Result<()> {
        // Raw bytes take half the space of a password, which Windows limits.
        Self::entry()?
            .set_secret(secret.as_bytes())
            .map_err(|_| unavailable())
    }

    fn delete(&self) -> Result<()> {
        match Self::entry()?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(_) => Err(unavailable()),
        }
    }
}

/// Reads and writes the session's credential, one operation at a time.
pub struct Vault {
    store: Arc<dyn SecretStore>,
    /// The number of the newest approval whose credential was saved. Locked during every operation.
    saved_by: Arc<Mutex<u64>>,
}

impl Vault {
    pub fn new(store: Arc<dyn SecretStore>) -> Self {
        Self {
            store,
            saved_by: Arc::default(),
        }
    }

    pub async fn load(&self) -> Result<Option<String>> {
        self.run(|store, _| store.load()).await
    }

    /// Saves the credential of an approval, unless `wanted` says no when its turn comes.
    pub async fn save_if(
        &self,
        secret: String,
        approval: u64,
        wanted: impl FnOnce() -> bool + Send + 'static,
    ) -> Result<bool> {
        self.run(move |store, saved_by| {
            if !wanted() {
                return Ok(false);
            }
            store.save(&secret)?;
            *saved_by = approval;
            Ok(true)
        })
        .await
    }

    /// Deletes the credential if `unwanted` agrees, given the number of the approval that saved it.
    pub async fn delete_if(
        &self,
        unwanted: impl FnOnce(u64) -> bool + Send + 'static,
    ) -> Result<()> {
        self.run(move |store, saved_by| {
            if unwanted(*saved_by) {
                store.delete()?;
            }
            Ok(())
        })
        .await
    }

    /// Runs a blocking store call off the async threads. It finishes even if the caller stops.
    async fn run<T: Send + 'static>(
        &self,
        action: impl FnOnce(&dyn SecretStore, &mut u64) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        let store = Arc::clone(&self.store);
        let saved_by = Arc::clone(&self.saved_by);
        tokio::task::spawn_blocking(move || {
            let mut saved_by = saved_by.lock().unwrap_or_else(PoisonError::into_inner);
            action(store.as_ref(), &mut saved_by)
        })
        .await
        .map_err(|_| unavailable())?
    }
}

/// A file that exists while connecting. librespot ends the whole process when the account turns out
/// not to have Premium, and the file left behind tells the next run not to try by itself.
pub struct Mark(PathBuf);

impl Mark {
    pub fn path(config_dir: &Path) -> PathBuf {
        config_dir.join(MARK_FILE)
    }

    /// Creates the file, and removes it when the returned value is dropped.
    pub fn set(path: &Path) -> io::Result<Self> {
        if let Some(folder) = path.parent() {
            std::fs::create_dir_all(folder)?;
        }
        std::fs::write(path, "")?;
        Ok(Self(path.to_owned()))
    }

    pub fn clear(path: &Path) {
        if let Err(error) = std::fs::remove_file(path)
            && error.kind() != io::ErrorKind::NotFound
        {
            tracing::warn!(%error, "could not remove the connecting mark");
        }
    }
}

impl Drop for Mark {
    fn drop(&mut self) {
        Self::clear(&self.0);
    }
}

fn unavailable() -> AppError {
    AppError::new(
        ErrorKind::Internal,
        "Couldn't use the system credential store.",
    )
}
