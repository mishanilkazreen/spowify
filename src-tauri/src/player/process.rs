//! Runs Soloist as a child process and keeps it running.

use std::net::{Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use tokio::io::AsyncWriteExt;
use tokio::process::{Child, Command};
use tokio::sync::{mpsc, oneshot};
use tokio::time::{Instant, sleep, timeout};

use super::client::{Shared, Soloist, connect, run_session};
use super::install::{self, Build};
use crate::error::{AppError, ErrorKind, Result};
use crate::model::SoloistStatus;

const EXIT_EXPIRED: i32 = 10;
const EXIT_FAILURE: i32 = 1;
const PORT_TIMEOUT: Duration = Duration::from_secs(20);
/// A run shorter than this counts as a failed start.
const STABLE_RUN: Duration = Duration::from_secs(60);
const MAX_QUICK_FAILURES: u32 = 5;
/// Records that a key was saved, as Soloist has no way to ask.
const KEY_MARKER: &str = "undertone-key-saved";

/// Where Soloist lives and how to run it.
#[derive(Debug, Clone)]
pub struct Config {
    /// The Soloist program. [`Soloist::install`] replaces its whole folder.
    pub executable: PathBuf,
    /// Holds the key and session. Must be outside the executable's folder.
    pub data_dir: PathBuf,
    pub cache_dir: PathBuf,
    pub device_name: String,
    /// Unlimited when `None`. Soloist's minimum is 100.
    pub cache_size_mb: Option<u32>,
}

pub(super) enum Control {
    Restart,
    SaveKey(String, oneshot::Sender<Result<()>>),
    Install(oneshot::Sender<Result<()>>),
    Shutdown(oneshot::Sender<()>),
}

impl Soloist {
    /// Starts supervising. Follow [`super::Player::status`] to see what is needed next.
    ///
    /// Call [`Soloist::shutdown`] before the app exits.
    pub async fn start(config: Config) -> Self {
        let shared = Arc::new(Shared::new(config.device_name.clone()));
        let (control, messages) = mpsc::channel(8);
        let supervisor = Supervisor {
            config,
            shared: Arc::clone(&shared),
            child: None,
        };
        tokio::spawn(supervisor.run(messages));
        Self { shared, control }
    }

    /// Saves the user's Soloist API key, then restarts.
    pub async fn save_key(&self, key: String) -> Result<()> {
        let (reply, result) = oneshot::channel();
        self.tell(Control::SaveKey(key, reply)).await?;
        result.await.map_err(|_| stopped())?
    }

    /// Downloads the current Soloist from Spotify, then restarts.
    pub async fn install(&self) -> Result<()> {
        let (reply, result) = oneshot::channel();
        self.tell(Control::Install(reply)).await?;
        result.await.map_err(|_| stopped())?
    }

    pub async fn restart(&self) -> Result<()> {
        self.tell(Control::Restart).await
    }

    /// Stops Soloist and returns once the process is gone.
    pub async fn shutdown(&self) {
        let (reply, done) = oneshot::channel();
        // Both fail only when the supervisor has already stopped.
        if self.control.send(Control::Shutdown(reply)).await.is_ok() {
            let _ = done.await;
        }
    }

    async fn tell(&self, message: Control) -> Result<()> {
        self.control.send(message).await.map_err(|_| stopped())
    }
}

struct Supervisor {
    config: Config,
    shared: Arc<Shared>,
    child: Option<Child>,
}

impl Supervisor {
    async fn run(mut self, mut messages: mpsc::Receiver<Control>) {
        loop {
            let message = tokio::select! {
                message = messages.recv() => message,
                () = self.keep_running() => messages.recv().await,
            };
            self.stop().await;
            // Callers that stopped waiting don't need their reply.
            match message {
                Some(Control::Restart) => {}
                Some(Control::SaveKey(key, reply)) => {
                    let _ = reply.send(self.save_key(&key).await);
                }
                Some(Control::Install(reply)) => {
                    tokio::select! {
                        result = self.install() => {
                            let _ = reply.send(result);
                        }
                        done = shutdown_request(&mut messages) => {
                            if let Some(done) = done {
                                let _ = done.send(());
                            }
                            return;
                        }
                    }
                }
                Some(Control::Shutdown(done)) => {
                    let _ = done.send(());
                    return;
                }
                None => return,
            }
        }
    }

    /// Returns only when Soloist cannot run without the user doing something.
    async fn keep_running(&mut self) {
        if !exists(&self.config.executable).await {
            return self.shared.set_status(SoloistStatus::NotInstalled);
        }
        if !exists(&self.config.data_dir.join(KEY_MARKER)).await {
            return self.shared.set_status(SoloistStatus::NeedsKey);
        }

        let mut failures = 0;
        loop {
            self.shared.set_status(SoloistStatus::Starting);
            let started = Instant::now();
            let exit = self.run_once().await;
            self.stop().await;

            let code = match exit {
                Ok(code) => code,
                Err(message) => return self.fail(message),
            };
            if code == Some(EXIT_EXPIRED) {
                return self.shared.set_status(SoloistStatus::Expired);
            }
            if started.elapsed() >= STABLE_RUN {
                failures = 0;
            }
            failures += 1;
            tracing::warn!(?code, failures, "Soloist stopped unexpectedly");

            // Only one Soloist can use a data folder, and a crash of ours can leave one behind.
            if code == Some(EXIT_FAILURE) && failures == 1 && self.stop_orphan().await {
                continue;
            }
            if failures >= MAX_QUICK_FAILURES {
                return self.fail(
                    "Soloist keeps stopping. If another copy is still running, close it in the \
                     task manager, then restart the player."
                        .to_owned(),
                );
            }
            sleep(backoff(failures)).await;
        }
    }

    fn fail(&self, message: String) {
        self.shared.set_status(SoloistStatus::Failed { message });
    }

    /// Runs the process until it exits and returns its exit code.
    async fn run_once(&mut self) -> std::result::Result<Option<i32>, String> {
        let data_dir = &self.config.data_dir;
        for dir in [data_dir, &self.config.cache_dir] {
            tokio::fs::create_dir_all(dir)
                .await
                .map_err(|error| format!("Could not create Soloist's folders: {error}"))?;
        }
        // A killed Soloist leaves these behind, pointing at a dead port.
        for name in ["ws.addr", "ws.port"] {
            // Usually missing already.
            let _ = tokio::fs::remove_file(data_dir.join(name)).await;
        }

        let child = daemon(&self.config)
            .spawn()
            .map_err(|error| format!("Could not start Soloist: {error}"))?;
        let child = self.child.insert(child);
        tokio::select! {
            status = child.wait() => status
                .map(|status| status.code())
                .map_err(|error| format!("Lost track of Soloist: {error}")),
            () = serve(data_dir, &self.shared) => Ok(None),
        }
    }

    async fn stop(&mut self) {
        if let Some(mut child) = self.child.take()
            && let Err(error) = child.kill().await
        {
            tracing::warn!(%error, "could not stop Soloist");
        }
        self.shared.disconnect();
        self.shared.clear_playback();
    }

    async fn save_key(&mut self, key: &str) -> Result<()> {
        let key = key.trim();
        if !is_valid_key(key) {
            return Err(AppError::new(
                ErrorKind::InvalidInput,
                "That does not look like a Soloist API key",
            ));
        }
        let failed = |what: &str| AppError::new(ErrorKind::Internal, what.to_owned());

        tokio::fs::create_dir_all(&self.config.data_dir)
            .await
            .map_err(|_| failed("Could not create Soloist's data folder"))?;
        let mut child = command(&self.config.executable)
            .arg("setup-api-key")
            .arg("--data-dir")
            .arg(&self.config.data_dir)
            .stdin(Stdio::piped())
            .spawn()
            .map_err(|_| failed("Could not start Soloist to save the key"))?;
        let mut stdin = child
            .stdin
            .take()
            .ok_or_else(|| failed("Could not send the key to Soloist"))?;
        let saved = timeout(Duration::from_secs(30), async move {
            stdin.write_all(format!("{key}\n").as_bytes()).await?;
            drop(stdin);
            child.wait().await
        })
        .await;
        if !matches!(saved, Ok(Ok(status)) if status.success()) {
            return Err(failed("Soloist could not save the key"));
        }

        tokio::fs::write(self.config.data_dir.join(KEY_MARKER), b"")
            .await
            .map_err(|_| failed("Saved the key, but could not record that"))
    }

    async fn install(&self) -> Result<()> {
        install::install(&self.config.executable, |received_bytes, total_bytes| {
            self.shared.set_status(SoloistStatus::Installing {
                received_bytes,
                total_bytes,
            });
        })
        .await
    }

    /// Kills the process named in `soloist.pid`, but only if it runs our executable.
    async fn stop_orphan(&self) -> bool {
        let pid_file = self.config.data_dir.join("soloist.pid");
        let Ok(text) = tokio::fs::read_to_string(pid_file).await else {
            return false;
        };
        let Ok(pid) = text.trim().parse::<u32>() else {
            return false;
        };
        let Some(path) = process_path(pid).await else {
            return false;
        };
        let (Ok(running), Ok(ours)) = (
            tokio::fs::canonicalize(path).await,
            tokio::fs::canonicalize(&self.config.executable).await,
        ) else {
            return false;
        };
        running == ours && kill_process(pid).await
    }
}

/// Waits for a shutdown while an install runs, turning other requests away.
async fn shutdown_request(messages: &mut mpsc::Receiver<Control>) -> Option<oneshot::Sender<()>> {
    let busy = || {
        AppError::new(
            ErrorKind::PlayerUnavailable,
            "Soloist is being installed. Try again when it finishes.",
        )
    };
    loop {
        match messages.recv().await? {
            Control::Shutdown(done) => return Some(done),
            Control::SaveKey(_, reply) | Control::Install(reply) => {
                let _ = reply.send(Err(busy()));
            }
            // An install ends with a restart anyway.
            Control::Restart => {}
        }
    }
}

/// Connects to the running Soloist, reconnecting if the socket drops.
/// Returns when it cannot be reached at all.
async fn serve(data_dir: &Path, shared: &Shared) {
    let Ok(address) = timeout(PORT_TIMEOUT, wait_for_address(data_dir)).await else {
        tracing::warn!("Soloist never opened its WebSocket");
        return;
    };
    let mut failures = 0;
    while failures < 10 {
        match connect(address).await {
            Ok(socket) => {
                failures = 0;
                run_session(socket, shared).await;
            }
            Err(error) => {
                failures += 1;
                tracing::debug!(%error, "could not connect to Soloist");
            }
        }
        sleep(Duration::from_millis(500)).await;
    }
}

async fn wait_for_address(data_dir: &Path) -> SocketAddr {
    loop {
        if let Some(address) = read_address(data_dir).await {
            return address;
        }
        sleep(Duration::from_millis(100)).await;
    }
}

/// The API has no authentication, so anything but loopback is refused.
async fn read_address(data_dir: &Path) -> Option<SocketAddr> {
    let host = tokio::fs::read_to_string(data_dir.join("ws.addr"))
        .await
        .ok()?;
    let port = tokio::fs::read_to_string(data_dir.join("ws.port"))
        .await
        .ok()?;
    let port: u16 = port.trim().parse().ok()?;
    (host.trim() == "127.0.0.1" && port != 0).then(|| (Ipv4Addr::LOCALHOST, port).into())
}

/// A command with no console window and no output, which may hold secrets.
fn command(program: impl AsRef<std::ffi::OsStr>) -> Command {
    let mut command = Command::new(program);
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    #[cfg(windows)]
    command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    command
}

fn daemon(config: &Config) -> Command {
    let mut daemon = command(&config.executable);
    daemon
        .arg("--device-name")
        .arg(&config.device_name)
        .args(["--ws", "127.0.0.1:0"])
        .arg("--data-dir")
        .arg(&config.data_dir)
        .arg("--cache-dir")
        .arg(&config.cache_dir);
    if let Some(size) = config.cache_size_mb {
        daemon.arg("--cache-size").arg(size.max(100).to_string());
    }
    daemon
}

/// Runs `--version` to get the build date, to tell when Soloist needs updating.
pub async fn read_build(executable: &Path) -> Option<Build> {
    let output = command(executable)
        .arg("--version")
        .stdout(Stdio::piped())
        .output();
    let output = timeout(Duration::from_secs(10), output).await.ok()?.ok()?;
    if !output.status.success() {
        return None;
    }
    install::parse_build(&String::from_utf8_lossy(&output.stdout))
}

#[cfg(windows)]
async fn process_path(pid: u32) -> Option<PathBuf> {
    let output = command("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command"])
        .arg(format!("(Get-Process -Id {pid}).Path"))
        .stdout(Stdio::piped())
        .output()
        .await
        .ok()?;
    let path = String::from_utf8(output.stdout).ok()?;
    let path = path.trim();
    (!path.is_empty()).then(|| PathBuf::from(path))
}

#[cfg(target_os = "linux")]
async fn process_path(pid: u32) -> Option<PathBuf> {
    tokio::fs::read_link(format!("/proc/{pid}/exe")).await.ok()
}

#[cfg(all(unix, not(target_os = "linux")))]
async fn process_path(pid: u32) -> Option<PathBuf> {
    let output = command("ps")
        .args(["-p", &pid.to_string(), "-o", "comm="])
        .stdout(Stdio::piped())
        .output()
        .await
        .ok()?;
    let path = String::from_utf8(output.stdout).ok()?;
    let path = path.trim();
    (!path.is_empty()).then(|| PathBuf::from(path))
}

async fn kill_process(pid: u32) -> bool {
    #[cfg(windows)]
    let mut kill = command("taskkill");
    #[cfg(windows)]
    kill.args(["/F", "/PID"]);
    #[cfg(not(windows))]
    let mut kill = command("kill");
    #[cfg(not(windows))]
    kill.arg("-9");
    let status = kill.arg(pid.to_string()).status().await;
    status.is_ok_and(|status| status.success())
}

async fn exists(path: &Path) -> bool {
    tokio::fs::try_exists(path).await.unwrap_or(false)
}

fn is_valid_key(key: &str) -> bool {
    (1..=4096).contains(&key.len()) && key.bytes().all(|byte| byte.is_ascii_graphic())
}

fn backoff(failures: u32) -> Duration {
    let seconds = 1_u64 << failures.saturating_sub(1).min(5);
    Duration::from_secs(seconds.min(30))
}

fn stopped() -> AppError {
    AppError::new(ErrorKind::PlayerUnavailable, "The player has shut down")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::player::Player;
    use crate::player::fake::TempDir;

    fn config(dir: &TempDir, executable: &str) -> Config {
        Config {
            executable: dir.path().join(executable),
            data_dir: dir.path().join("data"),
            cache_dir: dir.path().join("cache"),
            device_name: "Test".into(),
            cache_size_mb: Some(200),
        }
    }

    async fn settles_on(player: &Soloist, expected: SoloistStatus) {
        let mut status = player.status();
        let wait = status.wait_for(|status| *status == expected);
        timeout(Duration::from_secs(5), wait)
            .await
            .expect("in time")
            .expect("supervisor alive");
    }

    #[tokio::test]
    async fn a_missing_executable_reports_not_installed() {
        let dir = TempDir::new("missing");
        let player = Soloist::start(config(&dir, "soloist")).await;

        settles_on(&player, SoloistStatus::NotInstalled).await;
        player.shutdown().await;

        assert!(player.restart().await.is_err());
    }

    #[tokio::test]
    async fn without_a_saved_key_nothing_is_started() {
        let dir = TempDir::new("nokey");
        std::fs::write(dir.path().join("soloist"), b"not a program").expect("write");
        let player = Soloist::start(config(&dir, "soloist")).await;

        settles_on(&player, SoloistStatus::NeedsKey).await;
        let error = player.save_key("two words".into()).await.expect_err("bad");

        assert_eq!(error.kind, ErrorKind::InvalidInput);
        player.shutdown().await;
    }

    #[tokio::test]
    async fn only_a_loopback_address_is_accepted() {
        let dir = TempDir::new("address");
        let write = |name: &str, text: &str| {
            std::fs::write(dir.path().join(name), text).expect("write");
        };
        assert_eq!(read_address(dir.path()).await, None);

        write("ws.addr", "0.0.0.0\n");
        write("ws.port", "5000\n");
        assert_eq!(read_address(dir.path()).await, None);

        write("ws.addr", "127.0.0.1\n");
        assert_eq!(
            read_address(dir.path()).await,
            Some((Ipv4Addr::LOCALHOST, 5000).into())
        );
        write("ws.port", "0");
        assert_eq!(read_address(dir.path()).await, None);
    }

    #[test]
    fn backoff_grows_and_is_capped() {
        assert_eq!(backoff(1), Duration::from_secs(1));
        assert_eq!(backoff(3), Duration::from_secs(4));
        assert_eq!(backoff(40), Duration::from_secs(30));
    }

    #[test]
    fn the_key_is_never_an_argument() {
        let dir = TempDir::new("args");
        let daemon = daemon(&config(&dir, "soloist"));
        let args: Vec<_> = daemon.as_std().get_args().collect();
        assert!(!args.iter().any(|arg| *arg == "--api-key" || *arg == "-k"));
        assert!(args.windows(2).any(|pair| pair == ["--ws", "127.0.0.1:0"]));
    }
}
