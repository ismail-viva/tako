//! Delivering a task branch: it is merged into a copy of its target branch for final
//! verification ([`prepare_delivery`]). A conflict is reported with its files and the merge is
//! aborted; Tako never resolves one by itself.

use std::path::{Path, PathBuf};

use crate::worktree::{Layout, TaskRepo, find_branch};
use crate::{GitError, output, run};

/// How a merge went.
#[derive(Debug, Clone, PartialEq, Eq)]
enum MergeOutcome {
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

/// Merges `tip`, a commit of `branch`, in a worktree that has `into` checked out.
fn merge_in(dir: &Path, into: &str, branch: &str, tip: &str) -> Result<MergeOutcome, GitError> {
    let message = format!("Merge {branch} into {into}");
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
        tip,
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
/// task's folder (`.deliver-<workspace>`), replacing one a crash left behind. `approved` is the
/// commit you said yes to: it is merged, whatever the branch has got since. None takes the
/// branch as it is.
///
/// # Errors
///
/// [`GitError`] when git fails other than by conflicting.
pub fn prepare_delivery(
    layout: &Layout,
    task: TaskRepo<'_>,
    into: &str,
    approved: Option<&str>,
) -> Result<Delivery, GitError> {
    let base = crate::branch::resolve(task.repo, &format!("refs/heads/{into}"))?;
    let tip = match approved {
        Some(commit) => crate::branch::resolve(task.repo, commit)?,
        None => crate::branch::resolve(task.repo, &format!("refs/heads/{}", task.task_branch))?,
    };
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
    match merge_in(&dir, into, task.task_branch, &tip) {
        Ok(MergeOutcome::Merged { commit }) => Ok(Delivery::Ready(candidate(commit))),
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

/// What a merge brings into a branch.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Brings {
    /// Commits the branch doesn't have yet.
    pub commits: u32,
    /// The files that change, by path.
    pub files: Vec<crate::changes::Change>,
}

impl Candidate {
    /// The merge result's tree: two merges with the same tree hold the same files, whatever
    /// commits they are.
    ///
    /// # Errors
    ///
    /// [`GitError`] when git can't read it.
    pub fn tree(&self, repo: &Path) -> Result<String, GitError> {
        run(
            repo,
            &[
                "rev-parse",
                "--verify",
                &format!("{}^{{tree}}", self.commit),
            ],
        )
    }

    /// What merging `tip` brings: its commits that aren't merges, and the changed files.
    ///
    /// # Errors
    ///
    /// [`GitError`] when git can't read them.
    pub fn brings(&self, repo: &Path, tip: &str) -> Result<Brings, GitError> {
        let tip = crate::branch::resolve(repo, tip)?;
        let count = run(
            repo,
            &[
                "rev-list",
                "--count",
                "--no-merges",
                &tip,
                &format!("^{}", self.base),
                "--",
            ],
        )?;
        Ok(Brings {
            commits: count.parse().unwrap_or(0),
            files: crate::changes::between(repo, &self.base, &self.commit)?,
        })
    }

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
