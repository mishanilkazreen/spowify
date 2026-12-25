//! Opens the app when the user signs in to the computer. Windows only.

use spowify_core::error::Result;

#[cfg(windows)]
const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
#[cfg(windows)]
const VALUE: &str = "Spowify";

/// Returns whether this copy of the app opens at sign-in, or `None` where that can't be set.
pub fn is_enabled() -> Option<bool> {
    #[cfg(windows)]
    {
        let saved = windows_registry::CURRENT_USER
            .open(RUN_KEY)
            .and_then(|key| key.get_string(VALUE));
        Some(saved.ok() == command())
    }
    #[cfg(not(windows))]
    None
}

pub fn set(enabled: bool) -> Result<()> {
    #[cfg(windows)]
    {
        use spowify_core::error::{AppError, ErrorKind};

        let failed = || {
            AppError::new(
                ErrorKind::Internal,
                "Couldn't change what opens at sign-in.",
            )
        };
        let key = windows_registry::CURRENT_USER
            .create(RUN_KEY)
            .map_err(|_| failed())?;
        if enabled {
            let command = command().ok_or_else(failed)?;
            key.set_string(VALUE, command).map_err(|_| failed())
        } else if key.get_string(VALUE).is_ok() {
            key.remove_value(VALUE).map_err(|_| failed())
        } else {
            Ok(())
        }
    }
    #[cfg(not(windows))]
    {
        let _ = enabled;
        Ok(())
    }
}

/// Returns this program's path in quotes, because it can contain spaces.
#[cfg(windows)]
fn command() -> Option<String> {
    let program = std::env::current_exe().ok()?;
    Some(format!("\"{}\"", program.to_str()?))
}
