//! Downloads and installs Soloist from Spotify.

use std::fs::File;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::time::Duration;

use tokio::io::AsyncWriteExt;

use super::process::read_build;
use crate::error::{AppError, ErrorKind, Result};

const HOST: &str = "soloist-builds.spotifycdn.com";
const DOWNLOADS_PAGE: &str =
    "https://developer.spotify.com/documentation/soloist/reference/downloads-and-updates";
const MAX_DOWNLOAD: u64 = 200 * 1024 * 1024;
const MAX_EXTRACTED: u64 = 500 * 1024 * 1024;
const LIFETIME_SECS: u64 = 90 * 86_400;
const UPDATE_WINDOW_SECS: u64 = 14 * 86_400;

/// A Soloist version. It stops working 90 days after its build date.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Build {
    /// Unix time in seconds.
    pub built_at: u64,
}

impl Build {
    pub fn expires_at(self) -> u64 {
        self.built_at.saturating_add(LIFETIME_SECS)
    }

    /// Returns true if the build expires within 14 days or already has. `now` is unix time in
    /// seconds.
    pub fn expires_soon(self, now: u64) -> bool {
        now.saturating_add(UPDATE_WINDOW_SECS) >= self.expires_at()
    }
}

/// Reads the build from `soloist --version`, such as `soloist 2.1.1.8 build 1798027372 (...)`.
pub fn parse_build(version: &str) -> Option<Build> {
    let mut words = version.split_whitespace();
    words.find(|word| *word == "build")?;
    let built_at = words.next()?.parse().ok()?;
    Some(Build { built_at })
}

fn archive_name(os: &str, arch: &str) -> Option<&'static str> {
    match (os, arch) {
        ("windows", "x86_64") => Some("soloist_release_windows_x86_64.zip"),
        ("macos", "aarch64") => Some("soloist_release_osx_arm64.tar.gz"),
        ("linux", "x86_64") => Some("soloist_release_x86_64.tar.gz"),
        ("linux", "aarch64") => Some("soloist_release_arm64.tar.gz"),
        ("linux", "arm") => Some("soloist_release_arm32.tar.gz"),
        _ => None,
    }
}

/// A checked download that is ready to install.
#[derive(Debug, Clone)]
pub(super) struct Staged {
    pub(super) folder: PathBuf,
    pub(super) build: Build,
}

/// Downloads and checks a build without changing the installed one.
///
/// `tag` is added to the folder names, so that two downloads don't use the same folders.
pub(super) async fn prepare(
    executable: &Path,
    tag: &str,
    progress: impl Fn(u64, Option<u64>) + Send,
) -> Result<Staged> {
    let (os, arch) = (std::env::consts::OS, std::env::consts::ARCH);
    let name = archive_name(os, arch).ok_or_else(|| {
        failed(format!(
            "Spotify has no Soloist for {os} on {arch}. See {DOWNLOADS_PAGE}"
        ))
    })?;
    let (folder, program) = split(executable)?;
    let download = sibling(folder, &format!("{tag}.download"));
    let staging = sibling(folder, tag);
    let ready_folder = ready_folder(folder, tag);

    remove_dir(&staging).await?;
    remove_dir(&ready_folder).await?;
    tokio::fs::create_dir_all(&staging)
        .await
        .map_err(disk_error)?;
    fetch(name, &download, progress).await?;

    let (archive, destination) = (download.clone(), staging.clone());
    tokio::task::spawn_blocking(move || extract(&archive, &destination))
        .await
        .map_err(|_| failed("Unpacking Soloist stopped unexpectedly"))?
        .map_err(|error| failed(format!("Could not unpack Soloist: {error}")))?;
    // It doesn't matter if this file is left behind.
    let _ = tokio::fs::remove_file(&download).await;

    let root = find_root(&staging, Path::new(program)).await?;
    let build = read_build(&root.join(program))
        .await
        .ok_or_else(|| failed("The downloaded Soloist does not run"))?;
    // A folder with this name is known to be complete.
    tokio::fs::rename(&root, &ready_folder)
        .await
        .map_err(disk_error)?;
    remove_dir(&staging).await?;
    Ok(Staged {
        folder: ready_folder,
        build,
    })
}

/// Finds a build that was downloaded earlier but not installed.
pub(super) async fn ready(executable: &Path, tag: &str) -> Option<Staged> {
    let (folder, program) = split(executable).ok()?;
    let folder = ready_folder(folder, tag);
    let build = read_build(&folder.join(program)).await?;
    Some(Staged { folder, build })
}

/// Installs a build and keeps the old one with the suffix `.previous`. Soloist must not be
/// running.
pub(super) async fn commit(executable: &Path, staged: &Staged) -> Result<()> {
    let (folder, _) = split(executable)?;
    swap(&staged.folder, folder).await
}

pub(super) async fn discard(staged: &Staged) {
    if let Err(error) = remove_dir(&staged.folder).await {
        tracing::debug!(%error, "could not delete an unused download");
    }
}

fn split(executable: &Path) -> Result<(&Path, &std::ffi::OsStr)> {
    let (Some(folder), Some(program)) = (executable.parent(), executable.file_name()) else {
        return Err(failed("The Soloist location is not a file path"));
    };
    Ok((folder, program))
}

fn ready_folder(folder: &Path, tag: &str) -> PathBuf {
    sibling(folder, &format!("{tag}-ready"))
}

async fn fetch(
    name: &str,
    destination: &Path,
    progress: impl Fn(u64, Option<u64>) + Send,
) -> Result<()> {
    let network = |_| {
        AppError::new(
            ErrorKind::Network,
            format!("Could not download Soloist. It is also available from {DOWNLOADS_PAGE}"),
        )
    };
    let client = reqwest::Client::builder()
        .https_only(true)
        .connect_timeout(Duration::from_secs(15))
        .read_timeout(Duration::from_secs(30))
        .build()
        .map_err(network)?;
    let mut response = client
        .get(format!("https://{HOST}/{name}"))
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(network)?;
    if response.url().host_str() != Some(HOST) {
        return Err(failed("The Soloist download was redirected elsewhere"));
    }
    let total = response.content_length();
    let too_large = || failed("The Soloist download is unexpectedly large");
    if total.is_some_and(|total| total > MAX_DOWNLOAD) {
        return Err(too_large());
    }

    let mut file = tokio::fs::File::create(destination)
        .await
        .map_err(disk_error)?;
    let mut received = 0;
    let mut reported = 0;
    progress(received, total);
    while let Some(chunk) = response.chunk().await.map_err(network)? {
        received += chunk.len() as u64;
        if received > MAX_DOWNLOAD {
            return Err(too_large());
        }
        file.write_all(&chunk).await.map_err(disk_error)?;
        if received - reported >= 256 * 1024 {
            reported = received;
            progress(received, total);
        }
    }
    file.flush().await.map_err(disk_error)?;
    progress(received, total);
    Ok(())
}

#[cfg(windows)]
fn extract(archive: &Path, destination: &Path) -> io::Result<()> {
    extract_zip(archive, destination, MAX_EXTRACTED)
}

#[cfg(windows)]
fn extract_zip(archive: &Path, destination: &Path, mut budget: u64) -> io::Result<()> {
    let mut zip = zip::ZipArchive::new(File::open(archive)?)?;
    for index in 0..zip.len() {
        let mut entry = zip.by_index(index)?;
        let name = entry.enclosed_name().ok_or_else(unsafe_entry)?;
        if entry.is_symlink() {
            return Err(unsafe_entry());
        }
        let path = destination.join(safe_path(&name)?);
        if entry.is_dir() {
            std::fs::create_dir_all(&path)?;
        } else {
            write_entry(&mut entry, &path, &mut budget)?;
        }
    }
    Ok(())
}

#[cfg(not(windows))]
fn extract(archive: &Path, destination: &Path) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;

    let mut budget = MAX_EXTRACTED;
    let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(File::open(archive)?));
    for entry in tar.entries()? {
        let mut entry = entry?;
        let path = destination.join(safe_path(&entry.path()?)?);
        let kind = entry.header().entry_type();
        if kind.is_symlink() || kind.is_hard_link() {
            return Err(unsafe_entry());
        } else if kind.is_dir() {
            std::fs::create_dir_all(&path)?;
        } else if kind.is_file() {
            let mode = entry.header().mode()? & 0o755;
            write_entry(&mut entry, &path, &mut budget)?;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode))?;
        }
    }
    Ok(())
}

/// Rejects archive paths that lead outside the target folder.
fn safe_path(path: &Path) -> io::Result<&Path> {
    use std::path::Component;

    let is_safe = path
        .components()
        .all(|part| matches!(part, Component::Normal(_) | Component::CurDir));
    if is_safe {
        Ok(path)
    } else {
        Err(unsafe_entry())
    }
}

fn write_entry(entry: &mut impl Read, path: &Path, budget: &mut u64) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut file = File::create(path)?;
    // The sizes listed in an archive can be wrong, so count the extracted bytes.
    let written = io::copy(&mut entry.take(budget.saturating_add(1)), &mut file)?;
    *budget = budget
        .checked_sub(written)
        .ok_or_else(|| io::Error::other("the archive unpacks to too much data"))?;
    Ok(())
}

fn unsafe_entry() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "the archive has an unsafe entry",
    )
}

/// Finds the folder with the program, which is at the top of the archive or one level down.
async fn find_root(staging: &Path, program: &Path) -> Result<PathBuf> {
    let is_in = async |folder: &Path| {
        tokio::fs::try_exists(folder.join(program))
            .await
            .unwrap_or(false)
    };
    if is_in(staging).await {
        return Ok(staging.to_owned());
    }
    let mut entries = tokio::fs::read_dir(staging).await.map_err(disk_error)?;
    while let Some(entry) = entries.next_entry().await.map_err(disk_error)? {
        if is_in(&entry.path()).await {
            return Ok(entry.path());
        }
    }
    Err(failed("The download does not contain Soloist"))
}

async fn swap(new: &Path, folder: &Path) -> Result<()> {
    let previous = sibling(folder, "previous");
    let had_old = tokio::fs::try_exists(folder).await.map_err(disk_error)?;
    if had_old {
        remove_dir(&previous).await?;
        tokio::fs::rename(folder, &previous)
            .await
            .map_err(disk_error)?;
    }
    if let Err(error) = tokio::fs::rename(new, folder).await {
        if had_old {
            tokio::fs::rename(&previous, folder)
                .await
                .map_err(disk_error)?;
        }
        return Err(disk_error(error));
    }
    Ok(())
}

/// Adds a suffix to a folder name. The result stays on the same drive, so that renaming works.
fn sibling(folder: &Path, suffix: &str) -> PathBuf {
    let mut path = folder.as_os_str().to_owned();
    path.push(".");
    path.push(suffix);
    PathBuf::from(path)
}

async fn remove_dir(path: &Path) -> Result<()> {
    match tokio::fs::remove_dir_all(path).await {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(disk_error(error)),
        _ => Ok(()),
    }
}

fn disk_error(error: io::Error) -> AppError {
    failed(format!("Could not install Soloist: {error}"))
}

fn failed(message: impl Into<String>) -> AppError {
    AppError::new(ErrorKind::Internal, message)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::player::fake::TempDir;

    #[test]
    fn reads_the_build_date_from_version_output() {
        let version =
            "soloist 2.1.1.8 build 1798027372 (20261223) (gf827bc67b2) (windows/x86_64)\n";
        let build = parse_build(version).expect("parses");

        assert_eq!(build.built_at, 1_798_027_372);
        assert_eq!(build.expires_at(), 1_798_027_372 + 7_776_000);
        assert!(!build.expires_soon(build.expires_at() - UPDATE_WINDOW_SECS - 1));
        assert!(build.expires_soon(build.expires_at() - UPDATE_WINDOW_SECS));
        assert!(build.expires_soon(build.expires_at() + 1));
    }

    #[test]
    fn rejects_version_output_without_a_build() {
        assert_eq!(parse_build("soloist 2.1.1"), None);
        assert_eq!(parse_build("build soon"), None);
    }

    #[test]
    fn only_official_platforms_have_a_download() {
        assert!(archive_name("windows", "x86_64").is_some());
        assert_eq!(archive_name("windows", "aarch64"), None);
        assert_eq!(archive_name("macos", "x86_64"), None);
    }

    #[test]
    fn paths_leaving_the_folder_are_rejected() {
        assert!(safe_path(Path::new("app/soloist")).is_ok());
        assert!(safe_path(Path::new("../soloist")).is_err());
        assert!(safe_path(Path::new("app/../../soloist")).is_err());
        assert!(safe_path(Path::new("/etc/passwd")).is_err());
    }

    #[cfg(windows)]
    fn write_zip(path: &Path, name: &str, content: &[u8]) {
        use std::io::Write;

        let mut zip = zip::ZipWriter::new(File::create(path).expect("create"));
        zip.start_file(name, zip::write::SimpleFileOptions::default())
            .expect("start");
        zip.write_all(content).expect("write");
        zip.finish().expect("finish");
    }

    #[cfg(windows)]
    #[test]
    fn zip_extraction_stays_inside_its_folder_and_budget() {
        let dir = TempDir::new("zip");
        let archive = dir.path().join("a.zip");
        let out = dir.path().join("out");

        write_zip(&archive, "app/soloist.exe", b"program");
        extract_zip(&archive, &out, 7).expect("extracts");
        assert!(out.join("app/soloist.exe").exists());
        assert!(extract_zip(&archive, &out, 6).is_err());

        write_zip(&archive, "../escaped", b"x");
        assert!(extract_zip(&archive, &out, 100).is_err());
        assert!(!dir.path().join("escaped").exists());
    }

    #[tokio::test]
    async fn swapping_keeps_the_previous_build() {
        let dir = TempDir::new("swap");
        let folder = dir.path().join("app");
        let new = dir.path().join("new");
        for (path, content) in [(&folder, "old"), (&new, "new")] {
            std::fs::create_dir_all(path).expect("dir");
            std::fs::write(path.join("soloist"), content).expect("write");
        }

        swap(&new, &folder).await.expect("swaps");

        let read = |path: PathBuf| std::fs::read_to_string(path).expect("read");
        assert_eq!(read(folder.join("soloist")), "new");
        assert_eq!(read(sibling(&folder, "previous").join("soloist")), "old");
    }
}
