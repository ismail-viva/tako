//! Finding and starting takod, shared by the `tako` CLI and the app.

use std::path::PathBuf;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

use tako_proto::methods::{HelloParams, HelloResult};

use crate::Client;
use crate::paths::Paths;

/// How long a starting daemon gets to answer.
pub const START_TIMEOUT: Duration = Duration::from_secs(10);

/// Why takod couldn't be started.
#[derive(Debug, thiserror::Error)]
pub enum LaunchError {
    /// The binary wouldn't start.
    #[error("starting {path}: {source}")]
    Spawn {
        /// The binary tried.
        path: String,
        /// The OS's error.
        source: std::io::Error,
    },
    /// It started, then exited.
    #[error("takod exited with {0}; see `tako daemon logs`")]
    Exited(ExitStatus),
    /// It never answered.
    #[error("takod didn't answer at {0} in time")]
    Timeout(String),
    /// Waiting on the child failed.
    #[error("waiting for takod: {0}")]
    Wait(std::io::Error),
}

/// takod: `TAKO_DAEMON`, else the one beside this binary, else `takod` on the PATH.
#[must_use]
pub fn takod_path() -> PathBuf {
    if let Some(path) = std::env::var_os("TAKO_DAEMON") {
        return path.into();
    }
    let name = format!("takod{}", std::env::consts::EXE_SUFFIX);
    std::env::current_exe()
        .ok()
        .and_then(|exe| Some(exe.parent()?.join(&name)))
        .filter(|p| p.exists())
        .unwrap_or_else(|| name.into())
}

/// How to start takod: which binary, and where it keeps its files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Launcher {
    /// The binary ([`takod_path`] by default).
    pub takod: PathBuf,
    /// `TAKO_HOME` for the daemon; `None` leaves this process's environment as it is.
    pub home: Option<PathBuf>,
}

impl Default for Launcher {
    fn default() -> Self {
        Self {
            takod: takod_path(),
            home: None,
        }
    }
}

impl Launcher {
    /// Starts takod in the background, detached from this process's terminal and stdio.
    ///
    /// # Errors
    ///
    /// [`LaunchError::Spawn`].
    pub fn spawn(&self) -> Result<Child, LaunchError> {
        spawn_takod(&self.takod, self.home.as_deref())
    }

    /// Starts takod and waits until it answers a hello built by `hello` (called before each
    /// try, since the user token appears only once takod has run). A daemon still shutting down
    /// holds the lock (exit 3), so that start is retried.
    ///
    /// # Errors
    ///
    /// [`LaunchError`].
    pub async fn start(
        &self,
        paths: &Paths,
        mut hello: impl FnMut() -> HelloParams,
    ) -> Result<(Client, HelloResult), LaunchError> {
        let deadline = Instant::now() + START_TIMEOUT;
        let mut child = self.spawn()?;
        loop {
            if let Ok(ok) = Client::connect(&paths.socket, &hello()).await {
                return Ok(ok);
            }
            if let Some(status) = child.try_wait().map_err(LaunchError::Wait)? {
                if status.code() != Some(3) {
                    return Err(LaunchError::Exited(status));
                }
                child = self.spawn()?;
            }
            if Instant::now() > deadline {
                return Err(LaunchError::Timeout(paths.socket.clone()));
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    /// Connects as the user, starting takod first if it isn't running.
    ///
    /// # Errors
    ///
    /// [`LaunchError`] when takod had to be started and that failed.
    pub async fn connect_or_start(
        &self,
        paths: &Paths,
        client: &str,
    ) -> Result<(Client, HelloResult), LaunchError> {
        if let Ok(ok) = Client::connect(&paths.socket, &user_hello(paths, client)).await {
            return Ok(ok);
        }
        self.start(paths, || user_hello(paths, client)).await
    }
}

/// Starts `exe` in the background, detached from this process's terminal and stdio, with
/// `TAKO_HOME` set to `home` when given.
fn spawn_takod(
    exe: &std::path::Path,
    home: Option<&std::path::Path>,
) -> Result<Child, LaunchError> {
    #[cfg(windows)]
    keep_std_handles_to_self();
    let mut cmd = Command::new(exe);
    if let Some(home) = home {
        cmd.env(crate::paths::HOME_ENV, home);
    }
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    // Its own process group, so a Ctrl-C meant for the terminal doesn't reach it.
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut cmd, 0);
    #[cfg(windows)]
    {
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        std::os::windows::process::CommandExt::creation_flags(
            &mut cmd,
            DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP,
        );
    }
    cmd.spawn().map_err(|source| LaunchError::Spawn {
        path: exe.display().to_string(),
        source,
    })
}

/// The user's hello: their token from takod's data directory, when it's there.
#[must_use]
pub fn user_hello(paths: &Paths, client: &str) -> HelloParams {
    HelloParams {
        protocol_version: tako_proto::PROTOCOL_VERSION,
        client: client.to_owned(),
        agent: None,
        user_token: std::fs::read_to_string(paths.user_token())
            .ok()
            .map(|t| t.trim().to_owned()),
    }
}

/// Windows children inherit every inheritable handle, so takod would hold this process's stdout
/// pipe open and whoever reads it (`tako ... | more`, a test) would wait for takod to exit.
#[cfg(windows)]
#[allow(
    unsafe_code,
    reason = "std has no safe way to clear a handle's inherit flag"
)]
fn keep_std_handles_to_self() {
    use std::os::windows::io::AsRawHandle as _;
    use windows_sys::Win32::Foundation::{HANDLE_FLAG_INHERIT, SetHandleInformation};
    let handles = [
        std::io::stdin().as_raw_handle(),
        std::io::stdout().as_raw_handle(),
        std::io::stderr().as_raw_handle(),
    ];
    for handle in handles {
        // SAFETY: only clears a flag on this process's own standard handle; on a null or
        // invalid handle the call fails and nothing changes.
        let _ok = unsafe { SetHandleInformation(handle, HANDLE_FLAG_INHERIT, 0) };
    }
}
