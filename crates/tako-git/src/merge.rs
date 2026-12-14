//! Merging an `own`-mode agent's branch into the task branch before review. A conflict is
//! reported with its files and the merge is aborted; Tako never resolves one by itself.

use std::path::Path;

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
