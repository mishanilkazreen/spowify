//! Saves the sign-in between runs.

use std::sync::Mutex;

use crate::error::Result;

use super::{internal, lock};

const SERVICE: &str = "undertone";
const ACCOUNT: &str = "spotify-web-api";

/// Stores one secret. Calls can block.
pub trait SecretStore: Send + Sync + 'static {
    /// # Errors
    ///
    /// Fails if the store can't be read.
    fn load(&self) -> Result<Option<String>>;

    /// # Errors
    ///
    /// Fails if the store can't be written.
    fn save(&self, secret: &str) -> Result<()>;

    /// Deletes the secret. Succeeds if there is none.
    ///
    /// # Errors
    ///
    /// Fails if the store can't be written.
    fn delete(&self) -> Result<()>;
}

/// The operating system's credential store.
#[derive(Debug, Default)]
pub struct KeyringStore;

impl KeyringStore {
    fn entry() -> Result<keyring::Entry> {
        keyring::Entry::new(SERVICE, ACCOUNT).map_err(|_| unavailable())
    }
}

// Windows limits a secret to 2560 bytes. Raw bytes need half the space of a UTF-16 password.
impl SecretStore for KeyringStore {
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

/// Keeps the secret in memory, for tests.
#[derive(Default)]
pub struct MemoryStore(Mutex<Option<String>>);

impl SecretStore for MemoryStore {
    fn load(&self) -> Result<Option<String>> {
        Ok(lock(&self.0).clone())
    }

    fn save(&self, secret: &str) -> Result<()> {
        *lock(&self.0) = Some(secret.to_owned());
        Ok(())
    }

    fn delete(&self) -> Result<()> {
        *lock(&self.0) = None;
        Ok(())
    }
}

fn unavailable() -> crate::error::AppError {
    internal("Couldn't use the system credential store.")
}
