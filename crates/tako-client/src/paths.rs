//! Where takod keeps its files, per user and per OS.
//!
//! | | data (database, lock) | runtime (socket) | logs |
//! |---|---|---|---|
//! | Linux | `$XDG_DATA_HOME/tako` | `$XDG_RUNTIME_DIR/tako`, else `<data>/run` | `$XDG_STATE_HOME/tako/logs` |
//! | macOS | `~/Library/Application Support/Tako` | `<data>/run` | `~/Library/Logs/Tako` |
//! | Windows | `%LOCALAPPDATA%\Tako` | `<data>\run` | `<data>\logs` |
//!
//! `TAKO_HOME` puts everything under one directory instead (tests, portable installs). On
//! Windows the socket is the named pipe `\\.\pipe\tako-<user>`.

use std::fs;
use std::path::{Path, PathBuf};

use std::io::{Error, Result};

/// The environment variable that overrides every directory.
pub const HOME_ENV: &str = "TAKO_HOME";

/// takod's directories and files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Paths {
    /// Persistent data: the database, the lock and pid files.
    pub data_dir: PathBuf,
    /// Per-session runtime files: the socket.
    pub runtime_dir: PathBuf,
    /// Rotated log files.
    pub log_dir: PathBuf,
    /// The socket (a named pipe name on Windows); listened on from step 2.2.
    pub socket: String,
}

impl Paths {
    /// The paths for this user, from `TAKO_HOME` or the OS's conventions.
    ///
    /// # Errors
    ///
    /// When the OS gives no home or data directory.
    pub fn detect() -> Result<Self> {
        if let Some(home) = std::env::var_os(HOME_ENV).filter(|h| !h.is_empty()) {
            return Ok(Self::under(&PathBuf::from(home)));
        }
        Self::for_os()
    }

    /// Everything under one directory.
    #[must_use]
    pub fn under(home: &Path) -> Self {
        let runtime_dir = home.join("run");
        Self {
            data_dir: home.to_path_buf(),
            log_dir: home.join("logs"),
            socket: socket_in(&runtime_dir),
            runtime_dir,
        }
    }

    #[cfg(target_os = "macos")]
    fn for_os() -> Result<Self> {
        let home = dirs::home_dir().ok_or_else(|| Error::other("no home directory"))?;
        let data_dir = home.join("Library/Application Support/Tako");
        let runtime_dir = data_dir.join("run");
        Ok(Self {
            log_dir: home.join("Library/Logs/Tako"),
            socket: socket_in(&runtime_dir),
            runtime_dir,
            data_dir,
        })
    }

    #[cfg(windows)]
    fn for_os() -> Result<Self> {
        let data_dir = dirs::data_local_dir()
            .ok_or_else(|| Error::other("no local data directory"))?
            .join("Tako");
        Ok(Self {
            runtime_dir: data_dir.join("run"),
            log_dir: data_dir.join("logs"),
            socket: user_pipe(),
            data_dir,
        })
    }

    #[cfg(not(any(target_os = "macos", windows)))]
    fn for_os() -> Result<Self> {
        let data_dir = dirs::data_dir()
            .ok_or_else(|| Error::other("no data directory"))?
            .join("tako");
        let runtime_dir =
            dirs::runtime_dir().map_or_else(|| data_dir.join("run"), |d| d.join("tako"));
        let log_dir =
            dirs::state_dir().map_or_else(|| data_dir.join("logs"), |d| d.join("tako/logs"));
        Ok(Self {
            socket: socket_in(&runtime_dir),
            runtime_dir,
            log_dir,
            data_dir,
        })
    }

    /// The SQLite database.
    #[must_use]
    pub fn db(&self) -> PathBuf {
        self.data_dir.join("tako.db")
    }

    /// The user's token for this daemon run (see `HelloParams::user_token`).
    #[must_use]
    pub fn user_token(&self) -> PathBuf {
        self.data_dir.join("user.token")
    }

    /// The single-instance lock file.
    #[must_use]
    pub fn lock(&self) -> PathBuf {
        self.data_dir.join("takod.lock")
    }

    /// Written by takod when it stops cleanly (the `daemon.stop` call or a stop signal) and removed
    /// when it starts, so the app can tell a deliberate stop from a crash and leave takod
    /// stopped.
    #[must_use]
    pub fn stopped_marker(&self) -> PathBuf {
        self.data_dir.join("takod.stopped")
    }

    /// The running daemon's pid, for "already running" messages.
    #[must_use]
    pub fn pid(&self) -> PathBuf {
        self.data_dir.join("takod.pid")
    }

    /// Creates the directories, each private to the user on Unix (the database holds agent
    /// instructions and token hashes).
    ///
    /// # Errors
    ///
    /// When a directory can't be created, or the runtime directory is someone else's.
    pub fn create(&self) -> Result<()> {
        for dir in [&self.data_dir, &self.log_dir, &self.runtime_dir] {
            private_dir(dir)?;
        }
        Ok(())
    }
}

#[cfg(unix)]
fn socket_in(runtime_dir: &Path) -> String {
    runtime_dir.join("takod.sock").display().to_string()
}

/// Under `TAKO_HOME` each home gets its own pipe (named pipes are global, not per directory),
/// so daemons for different homes, such as parallel tests, never meet.
#[cfg(windows)]
fn socket_in(dir: &Path) -> String {
    // FNV-1a: stable across runs and builds, unlike std's hasher.
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in dir.display().to_string().bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{}-{hash:016x}", user_pipe())
}

#[cfg(windows)]
fn user_pipe() -> String {
    let user = std::env::var("USERNAME").unwrap_or_else(|_| "user".into());
    let user: String = user
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    format!(r"\\.\pipe\tako-{user}")
}

#[cfg(unix)]
fn private_dir(dir: &Path) -> Result<()> {
    use std::os::unix::fs::{DirBuilderExt as _, MetadataExt as _, PermissionsExt as _};
    if !dir.exists() {
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)
            .map_err(|e| Error::other(format!("can't create {}: {e}", dir.display())))?;
    }
    let meta = fs::metadata(dir)?;
    // std has no geteuid, so compare with the owner of a file this process just made.
    // Per process: two takods starting at once must not delete each other's probe.
    let probe = dir.join(format!(".owner-{}", std::process::id()));
    fs::write(&probe, b"")?;
    let me = fs::metadata(&probe)?.uid();
    let _gone = fs::remove_file(&probe);
    if meta.uid() != me {
        return Err(Error::other(format!(
            "{} belongs to another user",
            dir.display()
        )));
    }
    if meta.permissions().mode() & 0o077 != 0 {
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

#[cfg(windows)]
fn private_dir(dir: &Path) -> Result<()> {
    // %LOCALAPPDATA% is already private to the user; the pipe gets its own ACL in step 2.2.
    fs::create_dir_all(dir)
        .map_err(|e| Error::other(format!("can't create {}: {e}", dir.display())))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn tako_home_holds_everything() {
        let home = Path::new("/tmp/tako-home");
        let p = Paths::under(home);
        assert_eq!(p.db(), home.join("tako.db"));
        assert_eq!(p.lock(), home.join("takod.lock"));
        assert_eq!(p.log_dir, home.join("logs"));
        assert_eq!(p.runtime_dir, home.join("run"));
        #[cfg(unix)]
        assert_eq!(p.socket, home.join("run/takod.sock").display().to_string());
        #[cfg(windows)]
        assert!(p.socket.starts_with(r"\\.\pipe\tako-"));
    }

    #[test]
    fn the_os_gives_per_user_paths() {
        let p = Paths::for_os().unwrap();
        assert!(p.data_dir.ends_with("Tako") || p.data_dir.ends_with("tako"));
        assert!(p.db().starts_with(&p.data_dir));
    }

    #[cfg(unix)]
    #[test]
    fn every_dir_is_private() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().unwrap();
        let p = Paths::under(dir.path());
        p.create().unwrap();
        for dir in [&p.data_dir, &p.log_dir, &p.runtime_dir] {
            let mode = fs::metadata(dir).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o700, "{}", dir.display());
        }
    }
}
