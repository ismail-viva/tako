//! Tako git support: a repo's top, default branch and remote when a workspace is added; task
//! branches ([`branch`]), the task's worktree per workspace ([`worktree`]) and delivery
//! merges ([`merge`]). Git runs as the `git` CLI with argv, never through a shell.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::Command;

pub mod branch;
pub mod changes;
pub mod commits;
pub mod merge;
pub mod worktree;

/// What went wrong reading a repo.
#[derive(Debug, thiserror::Error)]
pub enum GitError {
    /// The path doesn't exist or can't be resolved.
    #[error("{path} doesn't exist: {source}")]
    Path {
        /// The path.
        path: PathBuf,
        /// Why.
        source: std::io::Error,
    },
    /// The path is not inside a git repo.
    #[error("{0} is not a git repo")]
    NotARepo(PathBuf),
    /// The path is inside a repo but not its top.
    #[error("{path} is inside a git repo; add its top, {top}")]
    NotTop {
        /// The path given.
        path: PathBuf,
        /// The repo's top.
        top: PathBuf,
    },
    /// git couldn't be run.
    #[error("can't run git: {0}")]
    Run(std::io::Error),
    /// git ran and failed.
    #[error("git {args} failed: {stderr}")]
    Failed {
        /// The arguments, joined by spaces.
        args: String,
        /// git's trimmed stderr.
        stderr: String,
    },
    /// A name can't be used as a branch or path part.
    #[error("{0:?} can't be used as a branch name")]
    BadName(String),
    /// A path for a worktree is taken by something else.
    #[error("{0} is already in use")]
    PathInUse(PathBuf),
}

/// A repo's main checkout, as a workspace records it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoInfo {
    /// The canonical path of its top.
    pub path: PathBuf,
    /// `origin/HEAD`'s branch, else the checked-out branch, else `main`.
    pub default_branch: String,
}

/// Reads the repo whose top is `path`.
///
/// # Errors
///
/// [`GitError`] when the path is missing, not a repo, not the repo's top, or git can't run.
pub fn repo_info(path: &Path) -> Result<RepoInfo, GitError> {
    let canonical = path.canonicalize().map_err(|source| GitError::Path {
        path: path.to_owned(),
        source,
    })?;
    let top = git(&canonical, &["rev-parse", "--show-toplevel"])?
        .ok_or_else(|| GitError::NotARepo(canonical.clone()))?;
    let top = Path::new(&top)
        .canonicalize()
        .map_err(|source| GitError::Path {
            path: PathBuf::from(&top),
            source,
        })?;
    if top != canonical && !same_dir(&top, &canonical) {
        return Err(GitError::NotTop {
            path: canonical,
            top,
        });
    }
    // git's spelling of the top (on a case-blind disk the typed one can differ in case).
    let canonical = top;
    let origin_head = git(
        &canonical,
        &["symbolic-ref", "--short", "refs/remotes/origin/HEAD"],
    )?
    .and_then(|b| b.strip_prefix("origin/").map(str::to_owned));
    let default_branch = match origin_head {
        Some(b) => b,
        None => git(&canonical, &["symbolic-ref", "--short", "HEAD"])?
            .unwrap_or_else(|| "main".to_owned()),
    };
    Ok(RepoInfo {
        default_branch,
        path: canonical,
    })
}

/// Whether `a` and `b` name the same folder (macOS and Windows disks ignore case, so two
/// spellings can).
fn same_dir(a: &Path, b: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        match (std::fs::metadata(a), std::fs::metadata(b)) {
            (Ok(x), Ok(y)) => x.dev() == y.dev() && x.ino() == y.ino(),
            _ => false,
        }
    }
    #[cfg(not(unix))]
    {
        a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase()
    }
}

/// Environment variables that pick a repo, overriding `-C`.
const REPO_VARS: &[&str] = &[
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_COMMON_DIR",
    "GIT_OBJECT_DIRECTORY",
];

/// Keeps takod's own `TAKO_*` variables from `cmd`: a task source's token may be among them, and
/// `cmd` can end up running a repo's code (a hook, a test suite).
pub fn hide_own_vars(cmd: &mut Command) {
    for (var, _) in std::env::vars_os() {
        if var.to_string_lossy().starts_with("TAKO_") {
            cmd.env_remove(var);
        }
    }
}

/// Runs git in `dir`: its trimmed stdout, or `None` when git exits with an error.
fn git(dir: &Path, args: &[&str]) -> Result<Option<String>, GitError> {
    let out = output(dir, args)?;
    Ok(out
        .status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned()))
}

/// Runs git in `dir` and returns its trimmed stdout, or [`GitError::Failed`] with its stderr.
pub(crate) fn run<S: AsRef<OsStr>>(dir: &Path, args: &[S]) -> Result<String, GitError> {
    let out = output(dir, args)?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
    } else {
        Err(GitError::Failed {
            args: args
                .iter()
                .map(|a| a.as_ref().to_string_lossy())
                .collect::<Vec<_>>()
                .join(" "),
            stderr: String::from_utf8_lossy(&out.stderr).trim().to_owned(),
        })
    }
}

/// Runs git in `dir` with a scrubbed environment and returns its raw output.
pub(crate) fn output<S: AsRef<OsStr>>(
    dir: &Path,
    args: &[S],
) -> Result<std::process::Output, GitError> {
    let mut cmd = Command::new("git");
    // Inherited from a git hook, these would point git at another repo than `dir`.
    for var in REPO_VARS {
        cmd.env_remove(var);
    }
    hide_own_vars(&mut cmd);
    // Never stop to ask for anything, and keep messages in one language for parsing.
    cmd.env("GIT_TERMINAL_PROMPT", "0").env("LC_ALL", "C");
    // A commit is what its hash says, not what a replace ref in the repo puts in its place.
    cmd.env("GIT_NO_REPLACE_OBJECTS", "1");
    // A file system monitor is a program the repo's own config names, and an agent can write that
    // config: git must not start one for takod.
    cmd.args(["-c", "core.fsmonitor=false"])
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .map_err(GitError::Run)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    fn git_in(dir: &Path, args: &[&str]) {
        assert!(
            Command::new("git")
                .arg("-C")
                .arg(dir)
                .args(args)
                .status()
                .unwrap()
                .success()
        );
    }

    #[test]
    fn reads_a_repo_and_refuses_what_is_not_its_top() {
        let dir = std::env::temp_dir().join(format!("tako-git-{}", std::process::id()));
        let repo = dir.join("be");
        std::fs::create_dir_all(repo.join("src")).unwrap();
        git_in(&repo, &["init", "-q", "-b", "trunk"]);
        let info = repo_info(&repo).unwrap();
        assert_eq!(info.path, repo.canonicalize().unwrap());
        assert_eq!(info.default_branch, "trunk");
        assert!(matches!(
            repo_info(&repo.join("src")),
            Err(GitError::NotTop { .. })
        ));
        assert!(matches!(
            repo_info(&dir.join("nope")),
            Err(GitError::Path { .. })
        ));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
