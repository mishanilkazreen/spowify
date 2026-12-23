//! Allows only one running copy, because two can't share one Soloist.

use std::fs::{File, OpenOptions, TryLockError};
use std::io;
use std::path::Path;

/// Held by the running copy. The system releases it if the app crashes.
#[derive(Debug)]
pub struct InstanceLock {
    _file: File,
}

impl InstanceLock {
    /// Takes the lock. Returns `None` if another process has it.
    ///
    /// # Errors
    ///
    /// Fails if the folder or file can't be created or locked.
    pub fn acquire(folder: &Path, name: &str) -> io::Result<Option<Self>> {
        std::fs::create_dir_all(folder)?;
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(folder.join(name))?;
        match file.try_lock() {
            Ok(()) => Ok(Some(Self { _file: file })),
            Err(TryLockError::WouldBlock) => Ok(None),
            Err(TryLockError::Error(error)) => Err(error),
        }
    }
}

/// The lock name used by every version of the app that runs a real player.
pub const PLAYER_LOCK: &str = "instance.lock";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_one_holder_at_a_time() {
        let folder = std::env::temp_dir().join(format!("undertone-{:x}", rand::random::<u64>()));
        let first = InstanceLock::acquire(&folder, "lock").expect("locks");
        assert!(first.is_some());
        assert!(
            InstanceLock::acquire(&folder, "lock")
                .expect("opens")
                .is_none()
        );

        drop(first);

        assert!(
            InstanceLock::acquire(&folder, "lock")
                .expect("locks")
                .is_some()
        );
        std::fs::remove_dir_all(folder).expect("cleanup");
    }
}
