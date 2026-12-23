//! The commits of a work branch: which ones it has since it left its base, what each one says and
//! changed, and how far the base branch has moved on. Reads only, never the worktree.

use std::collections::HashSet;
use std::path::Path;

use crate::branch::resolve;
use crate::changes::{Change, MAX_FILES, parse, raw};
use crate::{GitError, run};

/// The most commits [`since`] answers: the newest ones.
pub const MAX_COMMITS: usize = 200;

/// The longest commit message kept, in characters.
const MAX_BODY: usize = 8 * 1024;

/// The longest first line kept, in characters.
const MAX_SUBJECT: usize = 300;

/// One commit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Commit {
    /// Its hash.
    pub sha: String,
    /// Its parents' hashes, first one first.
    pub parents: Vec<String>,
    /// Who wrote it.
    pub author: String,
    /// When it was made, in unix seconds.
    pub committed_at: i64,
    /// The first line of its message.
    pub subject: String,
    /// The rest of its message.
    pub body: String,
}

/// hash, parents, author, commit time, first line, rest.
const FORMAT: &str = "--format=%H%x1f%P%x1f%an%x1f%ct%x1f%s%x1f%b";

/// The commits `tip` has since `base` that `without` (the base branch, which the work may have
/// merged in) doesn't have, newest first, at most [`MAX_COMMITS`].
///
/// # Errors
///
/// [`GitError`] when `base` or `tip` isn't in the repo or git can't run.
pub fn since(
    repo: &Path,
    base: &str,
    tip: &str,
    without: Option<&str>,
) -> Result<Vec<Commit>, GitError> {
    let (base, tip) = (resolve(repo, base)?, resolve(repo, tip)?);
    let mut args = vec![
        "log".to_owned(),
        "-z".to_owned(),
        "--topo-order".to_owned(),
        "--no-show-signature".to_owned(),
        format!("--max-count={MAX_COMMITS}"),
        FORMAT.to_owned(),
        tip,
        format!("^{base}"),
    ];
    // A base branch that is gone leaves nothing out.
    if let Some(Ok(other)) = without.map(|w| resolve(repo, w)) {
        args.push(format!("^{other}"));
    }
    args.push("--".to_owned());
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    Ok(read(&raw(repo, &args)?))
}

/// The commit `rev`.
///
/// # Errors
///
/// [`GitError`] when it isn't in the repo or git can't run.
pub fn one(repo: &Path, rev: &str) -> Result<Commit, GitError> {
    let sha = resolve(repo, rev)?;
    let text = raw(
        repo,
        &[
            "log",
            "-z",
            "--no-show-signature",
            "--max-count=1",
            FORMAT,
            &sha,
            "--",
        ],
    )?;
    read(&text).pop().ok_or_else(|| GitError::Failed {
        args: "log --max-count=1".to_owned(),
        stderr: "no commit".to_owned(),
    })
}

/// Every hash `tip` has since `base`, whichever branch it came from.
///
/// # Errors
///
/// [`GitError`] when `base` or `tip` isn't in the repo or git can't run.
pub fn reachable(repo: &Path, base: &str, tip: &str) -> Result<HashSet<String>, GitError> {
    let (base, tip) = (resolve(repo, base)?, resolve(repo, tip)?);
    let text = run(repo, &["rev-list", &tip, &format!("^{base}"), "--"])?;
    Ok(text.lines().map(str::to_owned).collect())
}

/// How many commits `branch` got since `base` that `tip` doesn't have.
///
/// # Errors
///
/// [`GitError`] when one of them isn't in the repo or git can't run.
pub fn moved(repo: &Path, base: &str, branch: &str, tip: Option<&str>) -> Result<u32, GitError> {
    let (base, branch) = (resolve(repo, base)?, resolve(repo, branch)?);
    let mut args = vec![
        "rev-list".to_owned(),
        "--count".to_owned(),
        branch,
        format!("^{base}"),
    ];
    if let Some(Ok(tip)) = tip.map(|t| resolve(repo, t)) {
        args.push(format!("^{tip}"));
    }
    args.push("--".to_owned());
    Ok(run(repo, &args)?.parse().unwrap_or(0))
}

/// The files a commit changed against its first parent, by path, at most [`MAX_FILES`].
///
/// # Errors
///
/// [`GitError`] when `rev` isn't in the repo or git can't run.
pub fn files(repo: &Path, rev: &str) -> Result<Vec<Change>, GitError> {
    let sha = resolve(repo, rev)?;
    let text = raw(
        repo,
        &[
            "show",
            "--format=",
            "--diff-merges=first-parent",
            "--raw",
            "--numstat",
            "-z",
            "--no-renames",
            "--no-ext-diff",
            "--no-textconv",
            "--no-show-signature",
            &sha,
            "--",
        ],
    )?;
    Ok(parse(&text).into_values().take(MAX_FILES).collect())
}

/// The changed lines of `path` in `rev`, against its first parent.
///
/// # Errors
///
/// [`GitError`] when `rev` isn't in the repo or git can't run.
pub fn diff(repo: &Path, rev: &str, path: &str) -> Result<String, GitError> {
    let sha = resolve(repo, rev)?;
    raw(
        repo,
        &[
            "show",
            "--format=",
            "--diff-merges=first-parent",
            "--no-color",
            "--no-renames",
            "--no-ext-diff",
            "--no-textconv",
            "--no-show-signature",
            &sha,
            "--",
            &format!(":(top,literal){path}"),
        ],
    )
}

/// Reads what [`FORMAT`] wrote, a NUL between commits.
fn read(text: &str) -> Vec<Commit> {
    let short = |s: &str, max: usize| s.chars().take(max).collect::<String>();
    text.split('\0')
        .filter_map(|one| {
            let mut cells = one.trim_start_matches('\n').splitn(6, '\u{1f}');
            Some(Commit {
                sha: cells.next().filter(|s| !s.is_empty())?.to_owned(),
                parents: cells
                    .next()?
                    .split(' ')
                    .filter(|p| !p.is_empty())
                    .map(str::to_owned)
                    .collect(),
                author: cells.next()?.to_owned(),
                committed_at: cells.next()?.parse().ok()?,
                subject: short(cells.next()?, MAX_SUBJECT),
                body: short(cells.next()?.trim(), MAX_BODY),
            })
        })
        .collect()
}
