//! Finding and starting takod, shared by the `tako` CLI and the app; and the app, for `tako`.

use std::io::{BufRead as _, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

use tako_proto::methods::{HelloParams, HelloResult};

use crate::Client;
use crate::paths::Paths;

/// takod's exit code when another takod holds the lock.
pub const EXIT_LOCKED: u8 = 3;

/// takod's exit code when an earlier build of Tako made the database.
pub const EXIT_EARLIER_DATABASE: u8 = 4;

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
    /// It started, then exited because the database is from a build it can't read.
    #[error(
        "{} was made by an earlier build of Tako, which this one can't open. Quit Tako, move or \
         delete that file, then start Tako again: it makes a new one",
        .0.display()
    )]
    EarlierDatabase(PathBuf),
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
    beside("takod")
}

/// tako-app: `TAKO_APP`, else the one beside this binary, else `tako-app` on the PATH.
#[must_use]
pub fn app_path() -> PathBuf {
    std::env::var_os("TAKO_APP").map_or_else(|| beside("tako-app"), PathBuf::from)
}

/// The program `name` beside this binary, else just its name, for the PATH.
fn beside(name: &str) -> PathBuf {
    let name = format!("{name}{}", std::env::consts::EXE_SUFFIX);
    std::env::current_exe()
        .ok()
        // On a Mac this is the link `tako` was started by, not the program in the app's bundle.
        .map(|exe| match exe.canonicalize() {
            Ok(real) if cfg!(target_os = "macos") => real,
            _ => exe,
        })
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
    /// holds the lock ([`EXIT_LOCKED`]), so that start is retried.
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
                let code = status.code();
                if code == Some(i32::from(EXIT_EARLIER_DATABASE)) {
                    return Err(LaunchError::EarlierDatabase(paths.db()));
                }
                if code != Some(i32::from(EXIT_LOCKED)) {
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
    let mut cmd = Command::new(exe);
    if let Some(home) = home {
        cmd.env(crate::paths::HOME_ENV, home);
    }
    // Started from the Dock, not a terminal: takod would look for the agent CLIs on a bare PATH.
    if cfg!(target_os = "macos") && std::env::var_os("TERM").is_none() {
        static PATH: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
        let path = PATH.get_or_init(|| shell_path(&login_shell(), SHELL_TIMEOUT));
        if let Some(path) = path {
            cmd.env("PATH", path);
        }
    }
    detached(cmd)
}

/// Opens the app at `exe` ([`app_path`]) and doesn't wait for it: it goes on when this process
/// and its terminal are gone. An app that is already running comes to the front instead.
///
/// # Errors
///
/// [`LaunchError::Spawn`].
pub fn open_app(exe: &Path) -> Result<Child, LaunchError> {
    detached(Command::new(exe))
}

/// Starts `cmd` in the background, detached from this process's terminal and stdio.
fn detached(mut cmd: Command) -> Result<Child, LaunchError> {
    #[cfg(windows)]
    keep_std_handles_to_self();
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    // Its own process group, so a Ctrl-C meant for the terminal doesn't reach it.
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut cmd, 0);
    #[cfg(windows)]
    {
        // A console nobody sees, which the git and agent CLIs it runs share. With none at all,
        // Windows would open a window for each of them.
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        std::os::windows::process::CommandExt::creation_flags(
            &mut cmd,
            CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP,
        );
    }
    cmd.spawn().map_err(|source| LaunchError::Spawn {
        path: cmd.get_program().to_string_lossy().into_owned(),
        source,
    })
}

/// How long the login shell gets to say its PATH.
const SHELL_TIMEOUT: Duration = Duration::from_secs(4);

/// What marks the PATH among whatever a shell's start-up files print.
const MARK: &str = "__TAKO_PATH__";

/// `$SHELL`, else the shell every Mac has.
fn login_shell() -> PathBuf {
    std::env::var_os("SHELL")
        .map(PathBuf::from)
        .filter(|s| s.is_absolute() && s.is_file())
        .unwrap_or_else(|| "/bin/zsh".into())
}

/// The PATH your terminal has: what `shell` sets up as an interactive login shell. `None` when
/// it says nothing within `limit`.
fn shell_path(shell: &Path, limit: Duration) -> Option<String> {
    // The one command run through a shell, and it is fixed: only the shell knows its PATH.
    let mut child = Command::new(shell)
        .args(["-l", "-i", "-c"])
        .arg(format!("printf '\n{MARK}%s\n' \"$PATH\""))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let out = child.stdout.take()?;
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let path = BufReader::new(out)
            .lines()
            .map_while(Result::ok)
            .find_map(|l| l.strip_prefix(MARK).map(str::to_owned));
        let _gone = tx.send(path);
    });
    let path = rx.recv_timeout(limit).ok().flatten();
    // It is done, or it hangs and never will be.
    let _done = child.kill();
    let _reaped = child.wait();
    path.filter(|p| !p.is_empty())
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

#[cfg(all(test, unix))]
mod tests {
    #![allow(clippy::unwrap_used)]

    use std::os::unix::fs::PermissionsExt as _;

    use super::*;

    fn shell(dir: &Path, script: &str) -> PathBuf {
        let path = dir.join("shell");
        std::fs::write(&path, format!("#!/bin/sh\n{script}\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    #[test]
    fn the_shells_path_is_read_past_what_its_files_print() {
        let dir = tempfile::tempdir().unwrap();
        // Runs the command it is given (after -l -i -c), as a shell does.
        let sh = shell(
            dir.path(),
            "echo welcome; PATH=/opt/agents:/usr/bin:/bin; export PATH; eval \"$4\"",
        );
        let path = shell_path(&sh, Duration::from_secs(20));
        assert_eq!(path.as_deref(), Some("/opt/agents:/usr/bin:/bin"));
    }

    #[test]
    fn a_shell_that_hangs_or_says_nothing_is_given_up() {
        let dir = tempfile::tempdir().unwrap();
        let started = Instant::now();
        let hangs = shell(dir.path(), "exec sleep 60");
        assert_eq!(shell_path(&hangs, Duration::from_millis(200)), None);
        assert!(started.elapsed() < Duration::from_secs(30));
        let silent = shell(dir.path(), "exit 1");
        assert_eq!(shell_path(&silent, Duration::from_secs(20)), None);
        assert_eq!(
            shell_path(Path::new("/no/shell"), Duration::from_secs(1)),
            None
        );
    }
}
