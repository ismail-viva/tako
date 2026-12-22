//! Tako test helpers: temp dirs and repos, unique socket paths, wait-for
//! helpers with timeouts, and a child process whose output tests can wait on.
//!
//! Every helper returns [`Result`] so tests can use `?`; nothing here panics.
//! Every wait takes a timeout and fails with [`TestkitError::Timeout`]
//! instead of hanging. [`scaled`] stretches timeouts on slow machines.
//!
//! ```
//! use std::time::Duration;
//! use tako_testkit::{TempRepo, wait_for};
//!
//! # fn main() -> Result<(), tako_testkit::TestkitError> {
//! let repo = TempRepo::new()?;
//! repo.write_file("src/lib.rs", "pub fn answer() -> u8 { 42 }\n")?;
//! let head = repo.commit_all("add lib")?;
//! assert_eq!(head.len(), 40);
//! wait_for("the file to exist", Duration::from_secs(1), || {
//!     repo.path().join("src/lib.rs").is_file()
//! })?;
//! # Ok(())
//! # }
//! ```

mod process;
mod repo;
mod socket;
mod wait;

use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub use process::TestProcess;
pub use repo::TempRepo;
pub use socket::SocketPath;
pub use tempfile::TempDir;
pub use wait::{DEFAULT_TIMEOUT, scaled, wait_for, wait_for_file, wait_for_some};

/// Everything a testkit helper can fail with.
#[derive(Debug, thiserror::Error)]
pub enum TestkitError {
    /// A wait ran out of time.
    #[error("timed out after {after:?} waiting for {what}")]
    Timeout {
        /// What the test was waiting for.
        what: String,
        /// How long it waited.
        after: Duration,
    },
    /// A file system or process call failed.
    #[error("{context}: {source}")]
    Io {
        /// What the helper was doing.
        context: String,
        /// The underlying error.
        #[source]
        source: io::Error,
    },
    /// A git command exited with an error.
    #[error("`git {args}` failed ({status}): {stderr}")]
    Git {
        /// The git arguments, space separated.
        args: String,
        /// The exit status.
        status: String,
        /// What git printed to stderr.
        stderr: String,
    },
}

/// Shorthand for results from this crate.
pub type Result<T, E = TestkitError> = std::result::Result<T, E>;

pub(crate) fn io_error(context: impl Into<String>) -> impl FnOnce(io::Error) -> TestkitError {
    let context = context.into();
    move |source| TestkitError::Io { context, source }
}

/// Creates an empty temporary directory, removed when the returned value
/// is dropped. Its name starts with `tako-test-`.
pub fn temp_dir() -> Result<TempDir> {
    tempfile::Builder::new()
        .prefix("tako-test-")
        .tempdir()
        .map_err(io_error("creating a temp dir"))
}

/// Writes `contents` to `path`, creating parent directories first.
pub fn write_file(path: &Path, contents: impl AsRef<[u8]>) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(io_error(format!("creating {}", parent.display())))?;
    }
    std::fs::write(path, contents).map_err(io_error(format!("writing {}", path.display())))
}

/// Path of a workspace binary (`tako-fake-agent`, `takod`, ...) for tests in
/// another package, which get no `CARGO_BIN_EXE_` for it. nextest builds
/// every workspace binary; when it is missing (plain `cargo test -p`), this
/// builds `package` first.
pub fn workspace_bin(name: &str, package: &str) -> Result<PathBuf> {
    let file = format!("{name}{}", std::env::consts::EXE_SUFFIX);
    // The test binary sits under target/<profile>/ (in deps/ or, with
    // Cargo's newer build-dir layout, deeper under build/); binaries sit in
    // target/<profile>/ itself. Look upwards, stopping at the target root.
    let find = || -> Result<Option<PathBuf>> {
        let exe = std::env::current_exe().map_err(io_error("finding the test binary"))?;
        for dir in exe.ancestors().skip(1) {
            let bin = dir.join(&file);
            if bin.is_file() {
                return Ok(Some(bin));
            }
            if dir.join("CACHEDIR.TAG").exists() {
                break;
            }
        }
        Ok(None)
    };
    if let Some(bin) = find()? {
        return Ok(bin);
    }
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let status = std::process::Command::new(cargo)
        .args(["build", "-p", package, "--bin", name])
        .status()
        .map_err(io_error(format!("building {name}")))?;
    find()?.ok_or_else(|| TestkitError::Io {
        context: format!("building {name} ({status}) left no binary beside the tests"),
        source: io::Error::from(io::ErrorKind::NotFound),
    })
}

/// Coding agents whose real programs no test may start.
const AGENT_PROGRAMS: [&str; 6] = ["claude", "codex", "gemini", "opencode", "omp", "pi"];

/// A `PATH` on which every coding agent is a stub in `dir` that ends at once, so a daemon under
/// test never starts one that is installed on this machine. The rest of `PATH` is kept.
///
/// # Errors
///
/// When the stubs can't be written, or `PATH` can't be joined.
pub fn path_without_agents(dir: &Path) -> Result<std::ffi::OsString> {
    for name in AGENT_PROGRAMS {
        if cfg!(windows) {
            write_file(&dir.join(format!("{name}.cmd")), "@exit /b 1\r\n")?;
            continue;
        }
        let path = dir.join(name);
        write_file(&path, "#!/bin/sh\nexit 1\n")?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).map_err(
                |source| TestkitError::Io {
                    context: format!("making {} executable", path.display()),
                    source,
                },
            )?;
        }
    }
    let rest = std::env::var_os("PATH").unwrap_or_default();
    std::env::join_paths(std::iter::once(dir.to_path_buf()).chain(std::env::split_paths(&rest)))
        .map_err(|e| TestkitError::Io {
            context: "joining PATH".to_owned(),
            source: io::Error::other(e),
        })
}

#[cfg(test)]
mod tests {
    use super::{TestkitError, path_without_agents, temp_dir, write_file};

    #[test]
    fn agents_on_the_path_are_stubs() {
        let dir = temp_dir().unwrap();
        let path = path_without_agents(dir.path()).unwrap();
        assert_eq!(std::env::split_paths(&path).next().unwrap(), dir.path());
        #[cfg(unix)]
        assert!(
            !std::process::Command::new(dir.path().join("claude"))
                .status()
                .unwrap()
                .success()
        );
    }

    #[test]
    fn temp_dirs_are_unique_and_removed_on_drop() {
        let a = temp_dir().unwrap();
        let b = temp_dir().unwrap();
        assert_ne!(a.path(), b.path());
        assert!(a.path().is_dir());
        let name = a.path().file_name().unwrap().to_string_lossy().into_owned();
        assert!(name.starts_with("tako-test-"), "{name}");
        let path = a.path().to_path_buf();
        drop(a);
        assert!(!path.exists());
    }

    #[test]
    fn write_file_creates_parents() {
        let dir = temp_dir().unwrap();
        let path = dir.path().join("a/b/c.txt");
        write_file(&path, "hi").unwrap();
        assert_eq!(std::fs::read_to_string(path).unwrap(), "hi");
    }

    #[test]
    fn errors_say_what_failed() {
        let err = TestkitError::Timeout {
            what: "the prompt".to_owned(),
            after: std::time::Duration::from_millis(250),
        };
        assert_eq!(
            err.to_string(),
            "timed out after 250ms waiting for the prompt"
        );
    }
}
