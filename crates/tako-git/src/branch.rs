//! Task branches: `tako/KEY-slug`, made from the workspace's default branch at the task's
//! base commit.

use std::path::Path;

use crate::{GitError, run};

/// The most characters a branch slug keeps from a task title.
const SLUG_MAX: usize = 40;

/// Lowercase ASCII letters and digits, with runs of anything else turned into one `-`.
#[must_use]
pub fn slug(text: &str, max: usize) -> String {
    let mut out = String::new();
    for c in text.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    out.truncate(max);
    out.trim_end_matches('-').to_owned()
}

/// The task branch for a task key and title, like `tako/SHOP-42-fix-login`.
///
/// # Errors
///
/// [`GitError::BadName`] when the key has anything but ASCII letters, digits and `-`.
pub fn task_branch(key: &str, title: &str) -> Result<String, GitError> {
    if key.is_empty()
        || key.starts_with('-')
        || !key.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
    {
        return Err(GitError::BadName(key.to_owned()));
    }
    let slug = slug(title, SLUG_MAX);
    Ok(if slug.is_empty() {
        format!("tako/{key}")
    } else {
        format!("tako/{key}-{slug}")
    })
}

/// The commit a revision names in `repo`.
///
/// # Errors
///
/// [`GitError::Failed`] when it names no commit.
pub fn resolve(repo: &Path, rev: &str) -> Result<String, GitError> {
    run(
        repo,
        &[
            "rev-parse",
            "--verify",
            "--quiet",
            "--end-of-options",
            &format!("{rev}^{{commit}}"),
        ],
    )
}

/// Whether `branch` exists in `repo`.
///
/// # Errors
///
/// [`GitError::Run`] when git can't run.
pub fn exists(repo: &Path, branch: &str) -> Result<bool, GitError> {
    let out = crate::output(
        repo,
        &[
            "show-ref",
            "--verify",
            "--quiet",
            &format!("refs/heads/{branch}"),
        ],
    )?;
    Ok(out.status.success())
}

/// Makes `branch` at `base` (a commit), or leaves it be when it is already there. Returns the
/// base commit, resolved.
///
/// # Errors
///
/// [`GitError::BadName`] for a name git refuses, [`GitError::Failed`] when the base is unknown.
pub fn create(repo: &Path, branch: &str, base: &str) -> Result<String, GitError> {
    run(repo, &["check-ref-format", "--branch", branch])
        .map_err(|_| GitError::BadName(branch.to_owned()))?;
    let base = resolve(repo, base)?;
    if !exists(repo, branch)? {
        run(repo, &["branch", "--no-track", "--", branch, &base])?;
    }
    Ok(base)
}

/// What [`delete_merged`] did with a branch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Deleted {
    /// It was gone already or is deleted now.
    Gone,
    /// It has commits its upstream lacks, so it stays.
    Kept,
}

/// Deletes `branch` when its commits are all in `into`; keeps it otherwise, so no work is lost.
///
/// # Errors
///
/// [`GitError`] when git fails other than by finding the branch unmerged.
pub fn delete_merged(repo: &Path, branch: &str, into: &str) -> Result<Deleted, GitError> {
    if !exists(repo, branch)? {
        return Ok(Deleted::Gone);
    }
    let merged = crate::output(
        repo,
        &[
            "merge-base",
            "--is-ancestor",
            &format!("refs/heads/{branch}"),
            &format!("refs/heads/{into}"),
        ],
    )?
    .status
    .success();
    if !merged {
        return Ok(Deleted::Kept);
    }
    run(repo, &["branch", "-D", "--", branch])?;
    Ok(Deleted::Gone)
}

/// Whether `commit` is in `branch`.
///
/// # Errors
///
/// [`GitError`] when git can't run.
pub fn contains(repo: &Path, branch: &str, commit: &str) -> Result<bool, GitError> {
    let commit = resolve(repo, commit)?;
    Ok(crate::output(
        repo,
        &[
            "merge-base",
            "--is-ancestor",
            &commit,
            &format!("refs/heads/{branch}"),
        ],
    )?
    .status
    .success())
}

/// Tags `commit` as `name` (a lightweight tag). Refuses a name git doesn't accept as a tag and a
/// tag that already exists on another commit, so a release tag is never moved. One that is there
/// already is fine: a delivery that was cut off tags again.
///
/// # Errors
///
/// [`GitError`] when the name is bad, the tag exists or git fails.
pub fn tag(repo: &Path, name: &str, commit: &str) -> Result<(), GitError> {
    crate::run(repo, &["check-ref-format", &format!("refs/tags/{name}")])?;
    if let Ok(there) = resolve(repo, &format!("refs/tags/{name}"))
        && there == resolve(repo, commit)?
    {
        return Ok(());
    }
    crate::run(repo, &["tag", "--end-of-options", name, commit])?;
    Ok(())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn names_branches() {
        assert_eq!(
            task_branch("SHOP-42", "Fix the login (again)!").unwrap(),
            "tako/SHOP-42-fix-the-login-again"
        );
        assert_eq!(task_branch("SHOP-1", "…").unwrap(), "tako/SHOP-1");
        assert!(task_branch("../x", "a").is_err());
        assert!(task_branch("-x", "a").is_err());
        assert_eq!(slug(&"a b ".repeat(30), 10), "a-b-a-b-a");
    }
}
