//! Looks for a newer version among the app's GitHub releases, and downloads its installer.

use std::future::Future;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Deserialize;
use sha2::{Digest, Sha256};

use crate::error::{AppError, ErrorKind, Result};

/// The GitHub repository that releases are published in.
pub const REPOSITORY: &str = "mishanilkazreen/spowify";

const CHECKSUMS: &str = "SHA256SUMS";
const WINDOWS_INSTALLER: &str = "-setup.exe";
/// The largest download that is kept.
const MOST_BYTES: usize = 300 * 1024 * 1024;

/// An answer to a GET request.
pub struct Reply {
    pub status: u16,
    pub retry_after_secs: Option<u64>,
    pub body: Vec<u8>,
}

/// Makes the requests, so that tests need no network.
pub trait Http: Send + Sync {
    /// `progress` is called with the bytes received and the expected total.
    fn get(
        &self,
        url: &str,
        progress: impl FnMut(u64, Option<u64>) + Send,
    ) -> impl Future<Output = Result<Reply>> + Send;
}

/// A published version that is newer than this one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    pub version: String,
    /// The release's web page.
    pub page: String,
    /// The installer for this computer, or `None` where the user installs it from the page.
    installer: Option<Installer>,
}

impl Release {
    /// Checks whether the app can download and run the new version itself.
    pub fn can_install(&self) -> bool {
        self.installer.is_some()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Installer {
    name: String,
    url: String,
    checksums_url: Option<String>,
}

#[derive(Deserialize)]
struct Published {
    tag_name: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    browser_download_url: String,
}

/// Returns the latest release if it is newer than `current`.
pub async fn newer(http: &impl Http, current: &str, windows: bool) -> Result<Option<Release>> {
    let url = format!("https://api.github.com/repos/{REPOSITORY}/releases/latest");
    let body = fetch(http, &url, |_, _| {}).await?;
    let latest: Published = serde_json::from_slice(&body).map_err(|_| unreadable())?;
    if latest.draft || latest.prerelease {
        return Ok(None);
    }
    let found = version(&latest.tag_name).ok_or_else(unreadable)?;
    if found <= version(current).ok_or_else(unreadable)? {
        return Ok(None);
    }
    Ok(Some(Release {
        version: latest.tag_name.trim_start_matches('v').to_owned(),
        // Built here, so that the app only ever opens its own repository.
        page: format!(
            "https://github.com/{REPOSITORY}/releases/tag/{}",
            latest.tag_name
        ),
        installer: windows.then(|| installer(&latest.assets)).flatten(),
    }))
}

/// Downloads the installer into `folder` and returns it if its SHA-256 matches the release's.
pub async fn download(
    http: &impl Http,
    release: &Release,
    folder: &Path,
    progress: impl FnMut(u64, Option<u64>) + Send,
) -> Result<PathBuf> {
    let installer = release.installer.as_ref().ok_or_else(unverified)?;
    let sums_url = installer.checksums_url.as_deref().ok_or_else(unverified)?;
    let sums = fetch(http, sums_url, |_, _| {}).await?;
    let expected = checksum(&String::from_utf8_lossy(&sums), &installer.name)
        .ok_or_else(unverified)?
        .to_ascii_lowercase();
    let bytes = fetch(http, &installer.url, progress).await?;
    let found: String = Sha256::digest(&bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    if found != expected {
        return Err(unverified());
    }
    let path = folder.join(&installer.name);
    let saved = async {
        tokio::fs::create_dir_all(folder).await?;
        tokio::fs::write(&path, &bytes).await
    };
    saved.await.map_err(|error| {
        tracing::warn!(%error, "could not save the installer");
        AppError::new(ErrorKind::Internal, "Couldn't save the update.")
    })?;
    Ok(path)
}

async fn fetch(
    http: &impl Http,
    url: &str,
    progress: impl FnMut(u64, Option<u64>) + Send,
) -> Result<Vec<u8>> {
    let reply = http.get(url, progress).await?;
    match reply.status {
        200 => Ok(reply.body),
        // GitHub also answers 403 when too many requests were made.
        403 | 429 => Err(AppError {
            retry_after_secs: reply.retry_after_secs,
            ..AppError::new(ErrorKind::RateLimited, "Try again later.")
        }),
        404 => Err(AppError::new(ErrorKind::NotFound, "Nothing is published.")),
        _ => Err(unreachable_github()),
    }
}

fn installer(assets: &[Asset]) -> Option<Installer> {
    let url_of = |asset: &Asset| {
        let url = &asset.browser_download_url;
        url.starts_with("https://").then(|| url.clone())
    };
    let found = assets.iter().find(|asset| {
        // The name becomes a file name.
        asset.name.ends_with(WINDOWS_INSTALLER) && !asset.name.contains(['/', '\\', ':'])
    })?;
    Some(Installer {
        name: found.name.clone(),
        url: url_of(found)?,
        checksums_url: assets
            .iter()
            .find(|asset| asset.name == CHECKSUMS)
            .and_then(url_of),
    })
}

/// Finds a file's hash in the output of `sha256sum`.
fn checksum<'a>(sums: &'a str, name: &str) -> Option<&'a str> {
    sums.lines().find_map(|line| {
        let (hash, file) = line.split_once(char::is_whitespace)?;
        // A `*` marks a file that was read as binary.
        let file = file.trim_start().trim_start_matches('*');
        let is_hash = hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit());
        (file.trim_end() == name && is_hash).then_some(hash)
    })
}

/// Reads `1.2.3` or `v1.2.3`.
fn version(text: &str) -> Option<[u64; 3]> {
    let mut parts = text.strip_prefix('v').unwrap_or(text).split('.');
    let mut next = || parts.next()?.parse().ok();
    let found = [next()?, next()?, next()?];
    parts.next().is_none().then_some(found)
}

fn unreadable() -> AppError {
    AppError::new(ErrorKind::Internal, "Couldn't read the latest release.")
}

fn unverified() -> AppError {
    AppError::new(
        ErrorKind::Internal,
        "The update couldn't be verified, so it wasn't installed.",
    )
}

fn unreachable_github() -> AppError {
    AppError::new(ErrorKind::Network, "Couldn't reach GitHub.")
}

/// Makes requests to GitHub without signing in.
pub struct GitHub(reqwest::Client);

impl GitHub {
    pub fn new() -> Result<Self> {
        reqwest::Client::builder()
            .https_only(true)
            .user_agent("Spowify")
            .connect_timeout(Duration::from_secs(15))
            .read_timeout(Duration::from_secs(30))
            .build()
            .map(Self)
            .map_err(|_| unreachable_github())
    }
}

impl Http for GitHub {
    async fn get(
        &self,
        url: &str,
        mut progress: impl FnMut(u64, Option<u64>) + Send,
    ) -> Result<Reply> {
        let mut response = self
            .0
            .get(url)
            .send()
            .await
            .map_err(|_| unreachable_github())?;
        let status = response.status().as_u16();
        let retry_after_secs = response
            .headers()
            .get("retry-after")
            .and_then(|value| value.to_str().ok()?.parse().ok());
        let total = response.content_length();
        let mut body = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|_| unreachable_github())? {
            if body.len() + chunk.len() > MOST_BYTES {
                return Err(unverified());
            }
            body.extend_from_slice(&chunk);
            progress(body.len() as u64, total);
        }
        Ok(Reply {
            status,
            retry_after_secs,
            body,
        })
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    const INSTALLER: &str = "Spowify_0.2.0_x64-setup.exe";
    /// SHA-256 of "abc".
    const ABC: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

    /// Answers 404 for anything it wasn't given.
    #[derive(Default)]
    struct Fake(HashMap<String, (u16, Vec<u8>)>);

    impl Fake {
        fn with(mut self, url: &str, status: u16, body: &str) -> Self {
            self.0.insert(url.to_owned(), (status, body.into()));
            self
        }

        fn latest(status: u16, body: &str) -> Self {
            let url = format!("https://api.github.com/repos/{REPOSITORY}/releases/latest");
            Self::default().with(&url, status, body)
        }

        /// A release 0.2.0 whose installer holds "abc".
        fn release(sums: &str) -> Self {
            let assets = [INSTALLER, "Spowify.dmg", CHECKSUMS]
                .map(|name| {
                    format!(r#"{{"name": "{name}", "browser_download_url": "https://dl/{name}"}}"#)
                })
                .join(",");
            Self::latest(
                200,
                &format!(r#"{{"tag_name": "v0.2.0", "assets": [{assets}]}}"#),
            )
            .with(&format!("https://dl/{INSTALLER}"), 200, "abc")
            .with(&format!("https://dl/{CHECKSUMS}"), 200, sums)
        }
    }

    impl Http for Fake {
        async fn get(&self, url: &str, _: impl FnMut(u64, Option<u64>) + Send) -> Result<Reply> {
            let (status, body) = self.0.get(url).cloned().unwrap_or((404, Vec::new()));
            Ok(Reply {
                status,
                retry_after_secs: (status == 429).then_some(60),
                body,
            })
        }
    }

    #[test]
    fn versions_are_compared_by_number() {
        assert!(version("v0.10.0") > version("0.9.9"));
        assert_eq!(version("v1.2.3"), Some([1, 2, 3]));
        for bad in ["1.2", "1.2.3.4", "1.2.3-beta", "latest", ""] {
            assert_eq!(version(bad), None, "{bad}");
        }
    }

    #[tokio::test]
    async fn only_a_newer_release_is_offered() {
        let http = Fake::release("");

        let found = newer(&http, "0.1.0", true).await.unwrap().unwrap();

        assert_eq!(found.version, "0.2.0");
        assert!(found.can_install());
        assert!(found.page.ends_with("/releases/tag/v0.2.0"));
        assert_eq!(newer(&http, "0.2.0", true).await.unwrap(), None);
        assert_eq!(newer(&http, "1.0.0", true).await.unwrap(), None);
        let elsewhere = newer(&http, "0.1.0", false).await.unwrap().unwrap();
        assert!(!elsewhere.can_install());
    }

    #[tokio::test]
    async fn drafts_and_prereleases_are_skipped() {
        for kind in ["draft", "prerelease"] {
            let body = format!(r#"{{"tag_name": "v9.0.0", "{kind}": true}}"#);
            let http = Fake::latest(200, &body);
            assert_eq!(newer(&http, "0.1.0", true).await.unwrap(), None);
        }
    }

    #[tokio::test]
    async fn a_private_or_busy_repository_is_an_error() {
        let missing = newer(&Fake::default(), "0.1.0", true).await.unwrap_err();
        assert_eq!(missing.kind, ErrorKind::NotFound);

        let busy = newer(&Fake::latest(429, ""), "0.1.0", true)
            .await
            .unwrap_err();
        assert_eq!(busy.kind, ErrorKind::RateLimited);
        assert_eq!(busy.retry_after_secs, Some(60));
    }

    #[tokio::test]
    async fn an_installer_is_only_saved_if_its_hash_matches() {
        let folder = std::env::temp_dir().join(format!("spowify-{:x}", rand::random::<u64>()));
        let zeros = "0".repeat(64);
        for bad in [
            format!("{zeros}  {INSTALLER}\n"),
            format!("{ABC}  other.exe\n"),
            String::new(),
        ] {
            let http = Fake::release(&bad);
            let release = newer(&http, "0.1.0", true).await.unwrap().unwrap();
            assert!(download(&http, &release, &folder, |_, _| {}).await.is_err());
            assert!(!folder.join(INSTALLER).exists());
        }

        let http = Fake::release(&format!("{zeros}  other.exe\n{ABC} *{INSTALLER}\r\n"));
        let release = newer(&http, "0.1.0", true).await.unwrap().unwrap();
        let path = download(&http, &release, &folder, |_, _| {}).await.unwrap();

        assert_eq!(std::fs::read(path).unwrap(), b"abc");
        std::fs::remove_dir_all(folder).unwrap();
    }
}
