//! Where the sign-in is kept between runs.

use std::sync::Mutex;

use crate::error::Result;

use super::{internal, lock};

const SERVICE: &str = "undertone";
const ACCOUNT: &str = "spotify-web-api";

/// Holds one secret. Calls may block.
pub trait SecretStore: Send + Sync + 'static {
    /// # Errors
    ///
    /// Fails if the store can't be read.
    fn load(&self) -> Result<Option<String>>;

    /// # Errors
    ///
    /// Fails if the store can't be written.
    fn save(&self, secret: &str) -> Result<()>;

    /// Deleting a missing secret succeeds.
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

// Windows caps a secret at 2560 bytes. Raw bytes take half the room of a UTF-16 password.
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
