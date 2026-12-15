//! Merging an `own`-mode agent's branch into the task branch before review. A conflict is
//! reported with its files and the merge is aborted; Tako never resolves one by itself.

use std::path::{Path, PathBuf};

use crate::worktree::{Layout, TaskRepo, find_branch};
use crate::{GitError, output, run};

/// How a merge went.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MergeOutcome {
    /// The task branch already has every commit of the own branch.
    UpToDate,
    /// Merged; the task branch's new head.
    Merged {
        /// The merge commit.
        commit: String,
    },
    /// The branches conflict. Nothing changed: the merge was aborted.
    Conflict {
        /// The conflicting files, relative to the repo's top.
        files: Vec<String>,
    },
}

/// Merges `own` into the task branch. It merges where the task branch is checked out (the
/// shared worktree), or else in a short-lived worktree under the task's folder.
///
/// # Errors
///
/// [`GitError`] when git fails other than by conflicting, for example when uncommitted changes
/// in the shared worktree are in the way.
pub fn merge_own(layout: &Layout, task: TaskRepo<'_>, own: &str) -> Result<MergeOutcome, GitError> {
    let ancestor = output(
        task.repo,
        &[
            "merge-base",
            "--is-ancestor",
            &format!("refs/heads/{own}"),
            &format!("refs/heads/{}", task.task_branch),
        ],
    )?;
    if ancestor.status.success() {
        return Ok(MergeOutcome::UpToDate);
    }
    if let Some(dir) = find_branch(task.repo, task.task_branch)? {
        return merge_in(&dir, task.task_branch, own);
    }
    let tmp = layout.task_dir(task.key).join(format!(
        ".merge-{}",
        crate::branch::slug(task.workspace, 60)
    ));
    run(task.repo, &["worktree", "prune"])?;
    run(
        task.repo,
        &[
            "worktree".as_ref(),
            "add".as_ref(),
            "--quiet".as_ref(),
            "--".as_ref(),
            tmp.as_os_str(),
            task.task_branch.as_ref(),
        ],
    )?;
    let outcome = merge_in(&tmp, task.task_branch, own);
    let removed = remove_tmp(task.repo, &tmp);
    let outcome = outcome?;
    removed?;
    Ok(outcome)
}

fn remove_tmp(repo: &Path, tmp: &Path) -> Result<(), GitError> {
    run(
        repo,
        &[
            "worktree".as_ref(),
            "remove".as_ref(),
            "--force".as_ref(),
            "--".as_ref(),
            tmp.as_os_str(),
        ],
    )?;
    Ok(())
}

/// Merges `own` in a worktree that has the task branch checked out.
fn merge_in(dir: &Path, task_branch: &str, own: &str) -> Result<MergeOutcome, GitError> {
    let message = format!("Merge {own} into {task_branch}");
    let mut args: Vec<&str> = Vec::new();
    // A merge commit needs an author; use Tako's when the user has set none.
    let has_identity = output(dir, &["config", "user.email"])?.status.success();
    if !has_identity {
        args.extend(["-c", "user.name=Tako", "-c", "user.email=tako@localhost"]);
    }
    args.extend([
        "merge",
        "--no-ff",
        "--no-edit",
        "-m",
        &message,
        "--end-of-options",
        own,
    ]);
    match run(dir, &args) {
        Ok(_) => Ok(MergeOutcome::Merged {
            commit: run(dir, &["rev-parse", "HEAD"])?,
        }),
        Err(err) => {
            let files = run(dir, &["diff", "--name-only", "--diff-filter=U"])?;
            if files.is_empty() {
                return Err(err);
            }
            run(dir, &["merge", "--abort"])?;
            Ok(MergeOutcome::Conflict {
                files: files.lines().map(str::to_owned).collect(),
            })
        }
    }
}

/// A task branch merged into a copy of the default branch, waiting for final verification.
/// The default branch itself moves only when [`Candidate::land`] is called, so a failed
/// verification leaves it as it was.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    /// A short-lived worktree with the merge result checked out (detached).
    pub dir: PathBuf,
    /// The branch the work goes into.
    pub into: String,
    /// `into`'s head when the candidate was made.
    pub base: String,
    /// The merge result: a new merge commit, or `base` when there was nothing to merge.
    pub commit: String,
}

/// How preparing a delivery went.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Delivery {
    /// Merged (or already up to date) in a short-lived worktree, ready to verify.
    Ready(Candidate),
    /// The branches conflict. Nothing changed.
    Conflict {
        /// The conflicting files, relative to the repo's top.
        files: Vec<String>,
    },
}

/// Merges the task branch into a detached copy of `into` in a short-lived worktree under the
/// task's folder (`.deliver-<workspace>`), replacing one a crash left behind.
///
/// # Errors
///
/// [`GitError`] when git fails other than by conflicting.
pub fn prepare_delivery(
    layout: &Layout,
    task: TaskRepo<'_>,
    into: &str,
) -> Result<Delivery, GitError> {
    let base = crate::branch::resolve(task.repo, &format!("refs/heads/{into}"))?;
    let tip = crate::branch::resolve(task.repo, &format!("refs/heads/{}", task.task_branch))?;
    let dir = layout.task_dir(task.key).join(format!(
        ".deliver-{}",
        crate::branch::slug(task.workspace, 60)
    ));
    if dir.exists() {
        // Left by a delivery that didn't finish; a plain folder is removed as well.
        let _ = remove_tmp(task.repo, &dir);
        if dir.exists() {
            std::fs::remove_dir_all(&dir).map_err(|source| GitError::Path {
                path: dir.clone(),
                source,
            })?;
        }
    }
    run(task.repo, &["worktree", "prune"])?;
    run(
        task.repo,
        &[
            "worktree".as_ref(),
            "add".as_ref(),
            "--quiet".as_ref(),
            "--detach".as_ref(),
            "--".as_ref(),
            dir.as_os_str(),
            base.as_ref(),
        ],
    )?;
    let candidate = |commit: String| Candidate {
        dir: dir.clone(),
        into: into.to_owned(),
        base: base.clone(),
        commit,
    };
    let ancestor = output(task.repo, &["merge-base", "--is-ancestor", &tip, &base])?;
    if ancestor.status.success() {
        return Ok(Delivery::Ready(candidate(base.clone())));
    }
    match merge_in(&dir, into, task.task_branch) {
        Ok(MergeOutcome::Merged { commit }) => Ok(Delivery::Ready(candidate(commit))),
        Ok(MergeOutcome::UpToDate) => Ok(Delivery::Ready(candidate(base.clone()))),
        Ok(MergeOutcome::Conflict { files }) => {
            remove_tmp(task.repo, &dir)?;
            Ok(Delivery::Conflict { files })
        }
        Err(e) => {
            let _ = remove_tmp(task.repo, &dir);
            Err(e)
        }
    }
}

impl Candidate {
    /// Moves `into` to the merge result, only if it is still at `base`: with a fast-forward
    /// where it is checked out (so that checkout's files follow), else by updating the ref.
    ///
    /// # Errors
    ///
    /// [`GitError`] when `into` moved since, or a checkout of it has changes in the way.
    pub fn land(&self, repo: &Path) -> Result<(), GitError> {
        if self.commit == self.base {
            return Ok(());
        }
        let now = crate::branch::resolve(repo, &format!("refs/heads/{}", self.into))?;
        if now != self.base {
            return Err(GitError::Failed {
                args: format!("deliver into {}", self.into),
                stderr: format!("{} moved from {} to {now}", self.into, self.base),
            });
        }
        match find_branch(repo, &self.into)? {
            Some(dir) => {
                run(
                    &dir,
                    &[
                        "merge",
                        "--ff-only",
                        "--quiet",
                        "--end-of-options",
                        &self.commit,
                    ],
                )?;
            }
            None => {
                run(
                    repo,
                    &[
                        "update-ref",
                        "-m",
                        "tako: deliver",
                        &format!("refs/heads/{}", self.into),
                        &self.commit,
                        &self.base,
                    ],
                )?;
            }
        }
        Ok(())
    }

    /// Removes the short-lived worktree.
    ///
    /// # Errors
    ///
    /// [`GitError`] when git can't remove it.
    pub fn discard(&self, repo: &Path) -> Result<(), GitError> {
        remove_tmp(repo, &self.dir)
    }
}
