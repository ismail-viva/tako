//! Worktrees under `~/.tako/wt/KEY/`: `<ws>-<agent>` on the agent's own branch in `own` mode,
//! and one `<ws>` checkout of the task branch shared by every agent in `shared` and
//! `shared_aware` mode.

use std::path::{Path, PathBuf};

use tako_core::status::WorktreeMode;

use crate::branch::{self, Deleted};
use crate::{GitError, run};

/// Where worktrees go.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Layout {
    root: PathBuf,
}

impl Layout {
    /// Worktrees under `root`.
    #[must_use]
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    /// Worktrees under `~/.tako/wt`, when there is a home directory.
    #[must_use]
    pub fn under_home() -> Option<Self> {
        std::env::home_dir().map(|h| Self::new(h.join(".tako").join("wt")))
    }

    /// The folder holding a task's worktrees.
    #[must_use]
    pub fn task_dir(&self, key: &str) -> PathBuf {
        self.root.join(part(key))
    }

    /// An `own`-mode agent's worktree: `KEY/<ws>-<agent>`.
    #[must_use]
    pub fn own_path(&self, key: &str, workspace: &str, agent: &str) -> PathBuf {
        self.task_dir(key)
            .join(format!("{}-{}", part(workspace), part(agent)))
    }

    /// The worktree that agents share in a workspace: `KEY/<ws>`.
    #[must_use]
    pub fn shared_path(&self, key: &str, workspace: &str) -> PathBuf {
        self.task_dir(key).join(part(workspace))
    }
}

/// A name made safe as one path part: no separators, no `..`.
fn part(name: &str) -> String {
    let s = branch::slug(name, 60);
    if s.is_empty() { "x".to_owned() } else { s }
}

/// A checkout an agent works in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Checkout {
    /// The worktree's folder.
    pub path: PathBuf,
    /// The branch checked out there.
    pub branch: String,
    /// How it is shared.
    pub mode: WorktreeMode,
}

/// One task in one workspace, as the daemon plans it.
#[derive(Debug, Clone, Copy)]
pub struct TaskRepo<'a> {
    /// The workspace's main checkout.
    pub repo: &'a Path,
    /// The workspace's name, used in worktree folder names.
    pub workspace: &'a str,
    /// The task's key, like `SHOP-42`.
    pub key: &'a str,
    /// The task branch.
    pub task_branch: &'a str,
}

/// Makes (or finds) an agent's checkout for a task in one workspace. The task branch must
/// exist ([`branch::create`]). In `own` mode the agent's branch starts at the task branch's
/// current head.
///
/// # Errors
///
/// [`GitError`] when git fails or the folder is taken by something else.
pub fn prepare(
    layout: &Layout,
    task: TaskRepo<'_>,
    mode: WorktreeMode,
    agent: &str,
) -> Result<Checkout, GitError> {
    let (path, branch) = match mode {
        WorktreeMode::Own => {
            let own = branch::own_branch(task.task_branch, agent)?;
            branch::create(task.repo, &own, task.task_branch)?;
            (layout.own_path(task.key, task.workspace, agent), own)
        }
        WorktreeMode::Shared | WorktreeMode::SharedAware => (
            layout.shared_path(task.key, task.workspace),
            task.task_branch.to_owned(),
        ),
    };
    add(task.repo, &path, &branch)?;
    Ok(Checkout { path, branch, mode })
}

/// A worktree git knows of.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Worktree {
    /// Its folder, as git reports it.
    pub path: PathBuf,
    /// The branch checked out, if any.
    pub branch: Option<String>,
}

/// The repo's worktrees, the main checkout first.
///
/// # Errors
///
/// [`GitError`] when git fails.
pub fn list(repo: &Path) -> Result<Vec<Worktree>, GitError> {
    let out = run(repo, &["worktree", "list", "--porcelain"])?;
    let mut all = Vec::new();
    for line in out.lines() {
        if let Some(p) = line.strip_prefix("worktree ") {
            all.push(Worktree {
                path: PathBuf::from(p),
                branch: None,
            });
        } else if let (Some(b), Some(last)) = (line.strip_prefix("branch "), all.last_mut()) {
            last.branch = Some(b.strip_prefix("refs/heads/").unwrap_or(b).to_owned());
        }
    }
    Ok(all)
}

/// The same folder, however it is spelled.
pub(crate) fn same(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    }
}

/// The worktree where `branch` is checked out, if any.
///
/// # Errors
///
/// [`GitError`] when git fails.
pub fn find_branch(repo: &Path, branch: &str) -> Result<Option<PathBuf>, GitError> {
    Ok(list(repo)?
        .into_iter()
        .find(|w| w.branch.as_deref() == Some(branch))
        .map(|w| w.path))
}

/// Checks `branch` out at `path`; does nothing when it already is there.
fn add(repo: &Path, path: &Path, branch: &str) -> Result<(), GitError> {
    if path.exists() {
        let ours = list(repo)?
            .iter()
            .any(|w| same(&w.path, path) && w.branch.as_deref() == Some(branch));
        return if ours {
            Ok(())
        } else {
            Err(GitError::PathInUse(path.to_owned()))
        };
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|source| GitError::Path {
            path: parent.to_owned(),
            source,
        })?;
    }
    // A folder deleted by hand leaves a stale entry that would block the add.
    run(repo, &["worktree", "prune"])?;
    run(
        repo,
        &[
            "worktree".as_ref(),
            "add".as_ref(),
            "--quiet".as_ref(),
            "--".as_ref(),
            path.as_os_str(),
            branch.as_ref(),
        ],
    )?;
    Ok(())
}

/// What [`cleanup`] did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Cleanup {
    /// Worktrees removed.
    pub removed: Vec<PathBuf>,
    /// Worktrees kept because they hold uncommitted changes.
    pub dirty: Vec<PathBuf>,
    /// Own branches kept because they hold commits the task branch lacks.
    pub kept_branches: Vec<String>,
}

/// Cleans up a task in one workspace when it is archived: removes its clean worktrees and
/// deletes own branches already merged into the task branch. Nothing with uncommitted changes
/// or unmerged commits is lost; those are listed instead. The task branch stays.
///
/// # Errors
///
/// [`GitError`] when git fails.
pub fn cleanup(layout: &Layout, task: TaskRepo<'_>) -> Result<Cleanup, GitError> {
    let dir = layout.task_dir(task.key);
    let own_prefix = format!("{}--", task.task_branch);
    let mut done = Cleanup::default();
    let mut own = Vec::new();
    for wt in list(task.repo)?.into_iter().skip(1) {
        let Some(b) = wt.branch.as_deref() else {
            continue;
        };
        let inside = wt.path.canonicalize().ok().zip(dir.canonicalize().ok());
        let ours = b == task.task_branch || b.starts_with(&own_prefix);
        if !ours || !inside.is_some_and(|(p, d)| p.starts_with(d)) {
            continue;
        }
        let status = run(&wt.path, &["status", "--porcelain"])?;
        if status.is_empty() {
            run(
                task.repo,
                &[
                    "worktree".as_ref(),
                    "remove".as_ref(),
                    "--".as_ref(),
                    wt.path.as_os_str(),
                ],
            )?;
            done.removed.push(wt.path);
        } else {
            done.dirty.push(wt.path);
        }
    }
    run(task.repo, &["worktree", "prune"])?;
    let refs = run(
        task.repo,
        &[
            "for-each-ref",
            "--format=%(refname:short)",
            &format!("refs/heads/{own_prefix}*"),
        ],
    )?;
    own.extend(refs.lines().map(str::to_owned));
    for b in own {
        if find_branch(task.repo, &b)?.is_some()
            || branch::delete_merged(task.repo, &b, task.task_branch)? == Deleted::Kept
        {
            done.kept_branches.push(b);
        }
    }
    // Only goes when empty, so another workspace's worktrees for the task are left alone.
    let _ = std::fs::remove_dir(&dir);
    Ok(done)
}
