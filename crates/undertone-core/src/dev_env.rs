//! Reads `.env` in development builds. Values stay out of the process
//! environment, because child processes would inherit the keys.

use std::path::PathBuf;

#[derive(Default)]
pub struct DevEnv {
    pub client_id: Option<String>,
    pub soloist_key: Option<String>,
    pub soloist_path: Option<PathBuf>,
}

impl DevEnv {
    #[cfg(debug_assertions)]
    pub fn load() -> Self {
        let mut env = Self::default();
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../.env");
        let Ok(entries) = dotenvy::from_path_iter(path) else {
            return env;
        };
        for entry in entries {
            let Ok((name, value)) = entry else {
                tracing::warn!(".env has a line that can't be read");
                continue;
            };
            if value.trim().is_empty() {
                continue;
            }
            match name.as_str() {
                "SPOTIFY_CLIENT_ID" => env.client_id = Some(value),
                "SOLOIST_API_KEY" => env.soloist_key = Some(value),
                "SOLOIST_PATH" => env.soloist_path = Some(value.into()),
                _ => {}
            }
        }
        env
    }

    #[cfg(not(debug_assertions))]
    pub fn load() -> Self {
        Self::default()
    }
}
