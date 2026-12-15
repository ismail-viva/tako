//! Commit detection: which commits a worktree's branch gained since Tako last looked. The
//! orchestrator uses it to see progress, and claim notes use the files each commit touched.

use std::path::Path;

use crate::{GitError, run};

/// A commit found on a branch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Commit {
    /// Its full hash.
    pub sha: String,
    /// Its subject line.
    pub subject: String,
    /// The files it changed, relative to the repo's top.
    pub files: Vec<String>,
}

/// Watches one worktree's `HEAD` for new commits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommitWatch {
    last: String,
}

impl CommitWatch {
    /// Starts at a known commit, such as the task's base commit or the last one seen.
    #[must_use]
    pub fn from(last: impl Into<String>) -> Self {
        Self { last: last.into() }
    }

    /// Starts at the worktree's current `HEAD`.
    ///
    /// # Errors
    ///
    /// [`GitError`] when git fails.
    pub fn at_head(dir: &Path) -> Result<Self, GitError> {
        Ok(Self::from(run(dir, &["rev-parse", "HEAD"])?))
    }

    /// The last commit seen.
    #[must_use]
    pub fn last(&self) -> &str {
        &self.last
    }

    /// The commits made since the last poll, oldest first, and moves past them. A rewritten
    /// history (the last commit no longer reachable) reports what is new since the merge base.
    ///
    /// # Errors
    ///
    /// [`GitError`] when git fails.
    pub fn poll(&mut self, dir: &Path) -> Result<Vec<Commit>, GitError> {
        let head = run(dir, &["rev-parse", "HEAD"])?;
        if head == self.last {
            return Ok(Vec::new());
        }
        let found = commits_between(dir, &self.last, &head)?;
        self.last = head;
        Ok(found)
    }
}

/// The commits in `to` and not in `from`, oldest first, with their files.
///
/// # Errors
///
/// [`GitError`] when git fails.
pub fn commits_between(dir: &Path, from: &str, to: &str) -> Result<Vec<Commit>, GitError> {
    let range = format!("{from}..{to}");
    // \x1e starts each commit, \x1f ends its header; file names follow, one a line.
    let out = run(
        dir,
        &[
            "log",
            "--reverse",
            "--topo-order",
            "--no-merges",
            "--name-only",
            "--no-renames",
            "-z",
            "--format=%x1e%H%x1f%s%x1f",
            "--end-of-options",
            &range,
            "--",
        ],
    )?;
    Ok(out
        .split('\x1e')
        .filter_map(|chunk| {
            let mut parts = chunk.splitn(3, '\x1f');
            let sha = parts.next()?.trim().to_owned();
            let subject = parts.next()?.to_owned();
            let files = parts
                .next()
                .unwrap_or_default()
                .split(['\0', '\n'])
                .map(str::trim)
                .filter(|f| !f.is_empty())
                .map(str::to_owned)
                .collect();
            (!sha.is_empty()).then_some(Commit {
                sha,
                subject,
                files,
            })
        })
        .collect())
}
