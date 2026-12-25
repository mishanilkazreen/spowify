//! Runs Soloist as a child process and restarts it if it stops.

use std::net::{Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use tokio::io::AsyncWriteExt;
use tokio::process::{Child, Command};
use tokio::runtime::Handle;
use tokio::sync::{mpsc, oneshot};
use tokio::time::{Instant, sleep, timeout};

use super::client::{Shared, Soloist, connect, run_session};
use super::install::{self, Build, Staged};
use crate::error::{AppError, ErrorKind, Result};
use crate::model::{PlaybackStatus, SoloistStatus};
use crate::settings::Normalization;

const EXIT_EXPIRED: i32 = 10;
const EXIT_FAILURE: i32 = 1;
const PORT_TIMEOUT: Duration = Duration::from_secs(20);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
/// Time limit for the system tools that find and stop an old process.
const TOOL_TIMEOUT: Duration = Duration::from_secs(10);
/// If Soloist runs for less than this, it counts as a failed start.
const STABLE_RUN: Duration = Duration::from_secs(60);
const MAX_QUICK_FAILURES: u32 = 5;
/// A file that records that a key was saved, because Soloist can't be asked.
const KEY_MARKER: &str = "spowify-key-saved";

/// How to run Soloist.
#[derive(Debug, Clone)]
pub struct Config {
    /// The Soloist program.
    pub executable: PathBuf,
    /// Holds the key and session. Updates replace the program's folder, so keep this outside it.
    pub data_dir: PathBuf,
    pub cache_dir: PathBuf,
    pub launch: Launch,
}

/// The options that Soloist only reads when it starts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Launch {
    pub device_name: String,
    /// The ID of the sound output. `None` uses the system's default.
    pub audio_device: Option<String>,
    pub normalization: Normalization,
    /// The cache limit, at least 100. `None` means no limit.
    pub cache_size_mb: Option<u32>,
}

impl Launch {
    pub(super) fn named(device_name: String) -> Self {
        Self {
            device_name,
            audio_device: None,
            normalization: Normalization::default(),
            cache_size_mb: None,
        }
    }
}

pub(super) enum Control {
    Restart,
    SaveKey(String, oneshot::Sender<Result<()>>),
    /// Installs a downloaded build. Replies `false` if it has to wait for silence.
    Swap {
        staged: Staged,
        only_if_quiet: bool,
        reply: oneshot::Sender<Result<bool>>,
    },
    Shutdown(oneshot::Sender<()>),
}

impl Soloist {
    /// Starts Soloist and keeps it running. Call [`Soloist::shutdown`] before the app exits.
    pub async fn start(config: Config) -> Self {
        let shared = Arc::new(Shared::new(config.launch.device_name.clone()));
        shared.replace_launch(config.launch.clone());
        let (control, messages) = mpsc::channel(8);
        let config = Arc::new(config);
        let supervisor = Supervisor {
            config: Arc::clone(&config),
            shared: Arc::clone(&shared),
            child: None,
        };
        let supervisor = tokio::spawn(supervisor.run(messages)).abort_handle();
        Self {
            shared,
            control,
            config,
            supervisor,
            runtime: Handle::current(),
        }
    }

    /// Saves the user's Soloist API key, then restarts.
    pub async fn save_key(&self, key: String) -> Result<()> {
        // Check the key first, so that a typo doesn't stop the music.
        let key = key.trim().to_owned();
        if !is_valid_key(&key) {
            return Err(AppError::new(
                ErrorKind::InvalidInput,
                "That does not look like a Soloist API key",
            ));
        }
        let (reply, result) = oneshot::channel();
        self.tell(Control::SaveKey(key, reply)).await?;
        result.await.map_err(|_| stopped())?
    }

    pub async fn restart(&self) -> Result<()> {
        self.tell(Control::Restart).await
    }

    /// Restarts Soloist with new options, if they differ from the current ones. The volume is kept.
    pub async fn relaunch(&self, launch: Launch) -> Result<()> {
        if !self.shared.replace_launch(launch) {
            return Ok(());
        }
        self.restart().await
    }

    /// Stops Soloist and waits until the process has ended.
    pub async fn shutdown(&self) {
        let (reply, done) = oneshot::channel();
        // These only fail if the supervisor has already stopped.
        if self.control.send(Control::Shutdown(reply)).await.is_ok() {
            let _ = done.await;
        }
    }

    /// Stops Soloist, and kills it if that takes longer than `limit`. Blocks the thread, so never
    /// call it from async code.
    pub fn shutdown_blocking(&self, limit: Duration) {
        let (done, stopped) = std::sync::mpsc::channel();
        let player = self.clone();
        self.runtime.spawn(async move {
            player.shutdown().await;
            // This fails if the time limit has already passed.
            let _ = done.send(());
        });
        // Uses a normal thread's timer, which works even if the async runtime is stuck.
        if stopped.recv_timeout(limit).is_err() {
            tracing::warn!("Soloist did not stop in time, so it is being killed");
            self.kill_now();
        }
    }

    fn kill_now(&self) {
        // Stops the supervisor from starting Soloist again.
        self.supervisor.abort();
        let id = self.shared.child_id.swap(0, Ordering::SeqCst);
        if id != 0 {
            let status = kill_command(id).as_std_mut().status();
            if !status.is_ok_and(|status| status.success()) {
                tracing::warn!("could not kill Soloist");
            }
        }
    }

    pub(super) async fn tell(&self, message: Control) -> Result<()> {
        self.control.send(message).await.map_err(|_| stopped())
    }
}

struct Supervisor {
    config: Arc<Config>,
    shared: Arc<Shared>,
    child: Option<Child>,
}

impl Supervisor {
    async fn run(mut self, mut messages: mpsc::Receiver<Control>) {
        loop {
            let message = self.next_message(&mut messages).await;
            self.stop().await;
            // Sending a reply fails if the caller stopped waiting.
            match message {
                Some(Control::Restart) => {}
                Some(Control::SaveKey(key, reply)) => {
                    let _ = reply.send(self.save_key(&key).await);
                }
                Some(Control::Swap { staged, reply, .. }) => {
                    let swapped = install::commit(&self.config.executable, &staged).await;
                    self.shared.set_status(SoloistStatus::Starting);
                    let _ = reply.send(swapped.map(|()| true));
                }
                Some(Control::Shutdown(done)) => {
                    let _ = done.send(());
                    return;
                }
                None => return,
            }
        }
    }

    /// Keeps Soloist running until a message requires stopping it.
    async fn next_message(&mut self, messages: &mut mpsc::Receiver<Control>) -> Option<Control> {
        let shared = Arc::clone(&self.shared);
        let running = self.keep_running();
        tokio::pin!(running);
        let mut gave_up = false;
        loop {
            let message = tokio::select! {
                message = messages.recv() => message,
                () = &mut running, if !gave_up => {
                    gave_up = true;
                    continue;
                }
            };
            match message {
                Some(Control::Swap {
                    only_if_quiet: true,
                    reply,
                    ..
                }) if is_playing(shared.state.borrow().status) => {
                    let _ = reply.send(Ok(false));
                }
                other => return other,
            }
        }
    }

    /// Runs and restarts Soloist until the user has to do something.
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

            // After a crash, an old Soloist can still be using the data folder.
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

    /// Runs Soloist once and returns its exit code.
    async fn run_once(&mut self) -> std::result::Result<Option<i32>, String> {
        let data_dir = &self.config.data_dir;
        for dir in [data_dir, &self.config.cache_dir] {
            tokio::fs::create_dir_all(dir)
                .await
                .map_err(|error| format!("Could not create Soloist's folders: {error}"))?;
        }
        // A killed Soloist leaves these files behind with an old port.
        for name in ["ws.addr", "ws.port"] {
            // The file usually doesn't exist.
            let _ = tokio::fs::remove_file(data_dir.join(name)).await;
        }

        let child = daemon(
            &self.config,
            &self.shared.launch(),
            self.shared.last_volume(),
        )
        .spawn()
        .map_err(|error| format!("Could not start Soloist: {error}"))?;
        let child = self.child.insert(child);
        self.shared
            .child_id
            .store(child.id().unwrap_or(0), Ordering::SeqCst);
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
        self.shared.child_id.store(0, Ordering::SeqCst);
        self.shared.disconnect();
        self.shared.forget_reported_name();
        self.shared.clear_playback();
    }

    async fn save_key(&mut self, key: &str) -> Result<()> {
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
        self.shared
            .child_id
            .store(child.id().unwrap_or(0), Ordering::SeqCst);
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
        self.shared.child_id.store(0, Ordering::SeqCst);
        if !matches!(saved, Ok(Ok(status)) if status.success()) {
            return Err(failed("Soloist could not save the key"));
        }

        tokio::fs::write(self.config.data_dir.join(KEY_MARKER), b"")
            .await
            .map_err(|_| failed("Saved the key, but could not record that"))
    }

    /// Kills the process listed in `soloist.pid`, but only if it is our Soloist.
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

/// Stays connected to Soloist until it can't be reached.
async fn serve(data_dir: &Path, shared: &Shared) {
    let Ok(address) = timeout(PORT_TIMEOUT, wait_for_address(data_dir)).await else {
        tracing::warn!("Soloist never opened its WebSocket");
        return;
    };
    let mut failures = 0;
    while failures < 10 {
        match connect(address, CONNECT_TIMEOUT).await {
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

/// Reads Soloist's address. Only accepts loopback addresses, because the API has no login.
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

/// Creates a command without a console window. Discards its output, which could contain secrets.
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

fn daemon(config: &Config, launch: &Launch, volume: Option<u8>) -> Command {
    let mut daemon = command(&config.executable);
    daemon
        .arg("--device-name")
        .arg(&launch.device_name)
        .args(["--ws", "127.0.0.1:0"])
        .arg("--data-dir")
        .arg(&config.data_dir)
        .arg("--cache-dir")
        .arg(&config.cache_dir)
        .arg("--volume-normalization")
        .arg(match launch.normalization {
            Normalization::Off => "off",
            Normalization::Quiet => "quiet",
            Normalization::Normal => "normal",
            Normalization::Loud => "loud",
            Normalization::Auto => "auto",
        });
    if let Some(size) = launch.cache_size_mb {
        daemon.arg("--cache-size").arg(size.max(100).to_string());
    }
    if let Some(device) = &launch.audio_device {
        daemon.arg("--audio-device").arg(device);
    }
    // Soloist starts at 40 without this.
    if let Some(volume) = volume {
        daemon.arg("--initial-volume").arg(volume.to_string());
    }
    daemon
}

/// Runs `--version` to read the build date.
pub(super) async fn read_build(executable: &Path) -> Option<Build> {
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
    // PowerShell uses the console's encoding by default, so set UTF-8.
    let script = format!(
        "[Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false); \
         (Get-Process -Id {pid}).Path"
    );
    tool_output(command("powershell").args(["-NoProfile", "-NonInteractive", "-Command", &script]))
        .await
}

#[cfg(target_os = "linux")]
async fn process_path(pid: u32) -> Option<PathBuf> {
    tokio::fs::read_link(format!("/proc/{pid}/exe")).await.ok()
}

#[cfg(all(unix, not(target_os = "linux")))]
async fn process_path(pid: u32) -> Option<PathBuf> {
    tool_output(command("ps").args(["-p", &pid.to_string(), "-o", "comm="])).await
}

#[cfg(not(target_os = "linux"))]
async fn tool_output(tool: &mut Command) -> Option<PathBuf> {
    let output = tool.stdout(Stdio::piped()).output();
    let output = timeout(TOOL_TIMEOUT, output).await.ok()?.ok()?;
    let path = String::from_utf8(output.stdout).ok()?;
    let path = path.trim();
    (!path.is_empty()).then(|| PathBuf::from(path))
}

fn kill_command(pid: u32) -> Command {
    #[cfg(windows)]
    let mut kill = command("taskkill");
    #[cfg(windows)]
    kill.args(["/F", "/PID"]);
    #[cfg(not(windows))]
    let mut kill = command("kill");
    #[cfg(not(windows))]
    kill.arg("-9");
    kill.arg(pid.to_string());
    kill
}

async fn kill_process(pid: u32) -> bool {
    let status = timeout(TOOL_TIMEOUT, kill_command(pid).status()).await;
    matches!(status, Ok(Ok(status)) if status.success())
}

pub(super) fn is_playing(status: PlaybackStatus) -> bool {
    matches!(status, PlaybackStatus::Playing | PlaybackStatus::Buffering)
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

pub(super) fn stopped() -> AppError {
    AppError::new(ErrorKind::PlayerUnavailable, "The player has shut down")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::player::Player;
    use crate::player::fake::{TempDir, detached};

    fn config(dir: &TempDir, executable: &str) -> Config {
        Config {
            executable: dir.path().join(executable),
            data_dir: dir.path().join("data"),
            cache_dir: dir.path().join("cache"),
            launch: Launch {
                cache_size_mb: Some(200),
                ..Launch::named("Test".into())
            },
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
    async fn a_mistyped_key_does_not_reach_the_supervisor() {
        let (player, mut messages) = detached(Arc::new(Shared::new("Test".into())));

        let error = player.save_key("two words".into()).await.expect_err("bad");

        assert_eq!(error.kind, ErrorKind::InvalidInput);
        assert!(messages.try_recv().is_err());
    }

    fn sleeper() -> Child {
        #[cfg(windows)]
        let mut sleeper = command("ping");
        #[cfg(windows)]
        sleeper.args(["-n", "30", "127.0.0.1"]);
        #[cfg(not(windows))]
        let mut sleeper = command("sleep");
        #[cfg(not(windows))]
        sleeper.arg("30");
        sleeper.spawn().expect("spawns")
    }

    #[tokio::test]
    async fn a_shutdown_that_takes_too_long_kills_the_process() {
        let (player, messages) = detached(Arc::new(Shared::new("Test".into())));
        let mut child = sleeper();
        let id = child.id().expect("running");
        player.shared.child_id.store(id, Ordering::SeqCst);

        // Nothing reads `messages`, which imitates a stuck supervisor.
        let stuck = player.clone();
        tokio::task::spawn_blocking(move || stuck.shutdown_blocking(Duration::from_millis(100)))
            .await
            .expect("returns");

        let status = timeout(Duration::from_secs(5), child.wait())
            .await
            .expect("killed")
            .expect("status");
        assert!(!status.success());
        drop(messages);
    }

    // The folder name has special characters, to test that PowerShell handles them.
    #[cfg(windows)]
    #[tokio::test]
    async fn finds_the_program_of_a_process_in_a_non_ascii_folder() {
        let dir = TempDir::new("p\u{e4}th-\u{4e2d}");
        let program = dir.path().join("sleeper.exe");
        let system = std::env::var_os("SystemRoot").expect("set on Windows");
        std::fs::copy(Path::new(&system).join("System32/PING.EXE"), &program).expect("copy");
        let mut child = command(&program)
            .args(["-n", "30", "127.0.0.1"])
            .spawn()
            .expect("spawns");

        let path = process_path(child.id().expect("running")).await;
        child.kill().await.expect("kills");

        let found = std::fs::canonicalize(path.expect("a path")).expect("exists");
        assert_eq!(found, std::fs::canonicalize(&program).expect("exists"));
    }

    #[tokio::test]
    async fn a_background_swap_waits_while_something_plays() {
        let dir = TempDir::new("quiet-swap");
        let config = config(&dir, "app/soloist");
        for (folder, content) in [("app", "old"), ("app.update-ready", "new")] {
            std::fs::create_dir_all(dir.path().join(folder)).expect("dir");
            std::fs::write(dir.path().join(folder).join("soloist"), content).expect("write");
        }
        let player = Soloist::start(config).await;
        settles_on(&player, SoloistStatus::NeedsKey).await;
        let staged = Staged {
            folder: dir.path().join("app.update-ready"),
            build: Build { built_at: 2 },
        };
        let installed = || std::fs::read_to_string(dir.path().join("app/soloist")).expect("read");

        player
            .shared
            .state
            .send_modify(|state| state.status = PlaybackStatus::Playing);
        assert!(!player.swap(staged.clone(), true).await.expect("asks"));
        assert_eq!(installed(), "old");

        player
            .shared
            .state
            .send_modify(|state| state.status = PlaybackStatus::Paused);
        assert!(player.swap(staged, true).await.expect("swaps"));
        assert_eq!(installed(), "new");
        settles_on(&player, SoloistStatus::NeedsKey).await;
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

    #[tokio::test]
    async fn new_options_restart_soloist_once_and_keep_the_volume() {
        let shared = Arc::new(Shared::new("Old".into()));
        let (player, mut messages) = detached(Arc::clone(&shared));
        shared.remember_volume(63);
        let launch = Launch {
            audio_device: Some("speakers".into()),
            normalization: Normalization::Quiet,
            ..Launch::named("Kitchen".into())
        };

        player.relaunch(launch.clone()).await.expect("asks");
        player.relaunch(launch).await.expect("nothing to do");

        assert!(matches!(messages.try_recv(), Ok(Control::Restart)));
        assert!(messages.try_recv().is_err());
        assert_eq!(player.device_name(), "Kitchen");
        let dir = TempDir::new("relaunch");
        let daemon = daemon(
            &config(&dir, "soloist"),
            &shared.launch(),
            shared.last_volume(),
        );
        let args: Vec<_> = daemon.as_std().get_args().collect();
        for pair in [
            ["--device-name", "Kitchen"],
            ["--audio-device", "speakers"],
            ["--volume-normalization", "quiet"],
            ["--initial-volume", "63"],
        ] {
            assert!(args.windows(2).any(|found| found == pair), "{pair:?}");
        }
    }

    #[test]
    fn the_key_is_never_an_argument() {
        let dir = TempDir::new("args");
        let config = config(&dir, "soloist");
        let daemon = daemon(&config, &config.launch, None);
        let args: Vec<_> = daemon.as_std().get_args().collect();
        assert!(!args.iter().any(|arg| *arg == "--api-key" || *arg == "-k"));
        assert!(args.windows(2).any(|pair| pair == ["--ws", "127.0.0.1:0"]));
    }
}
