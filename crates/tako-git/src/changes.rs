//! What changed in a worktree since a commit: every file with its added and removed lines,
//! committed or not, new untracked files included.

use std::collections::BTreeMap;
use std::fs;
use std::io::Read as _;
use std::path::Path;

use crate::{GitError, output};

/// The most files [`since`] answers.
pub const MAX_FILES: usize = 500;

/// The largest untracked file whose lines are counted, in bytes.
const MAX_COUNTED: u64 = 1024 * 1024;

/// What happened to a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// It wasn't there before.
    Added,
    /// Its content or mode changed.
    Modified,
    /// It is gone.
    Deleted,
}

/// One changed file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    /// From the top of the repo, with `/`.
    pub path: String,
    /// What happened to it.
    pub kind: Kind,
    /// Lines added; none for a binary (or very large new) file.
    pub added: Option<u32>,
    /// Lines removed; none for a binary (or very large new) file.
    pub removed: Option<u32>,
}

/// The files of `worktree` that differ from `commit`, by path, at most [`MAX_FILES`]. A renamed
/// file is one deleted and one added.
///
/// # Errors
///
/// [`GitError`] when `commit` isn't in the repo or git can't run.
pub fn since(worktree: &Path, commit: &str) -> Result<Vec<Change>, GitError> {
    let commit = crate::branch::resolve(worktree, commit)?;
    let diff = raw(
        worktree,
        &[
            // Reading must not lock the index of an agent at work.
            "--no-optional-locks",
            "diff",
            "--raw",
            "--numstat",
            "-z",
            "--no-renames",
            "--no-ext-diff",
            "--no-textconv",
            "--ignore-submodules=dirty",
            &commit,
            "--",
        ],
    )?;
    let mut found = parse(&diff);
    let new = raw(
        worktree,
        &[
            "--no-optional-locks",
            "ls-files",
            "--others",
            "--exclude-standard",
            "-z",
            "--full-name",
            ":/",
        ],
    )?;
    for path in new.split('\0').filter(|p| !p.is_empty()) {
        if found.len() >= MAX_FILES {
            break;
        }
        let lines = lines(&worktree.join(path));
        found.entry(path.to_owned()).or_insert(Change {
            path: path.to_owned(),
            kind: Kind::Added,
            added: lines,
            removed: lines.map(|_| 0),
        });
    }
    Ok(found.into_values().take(MAX_FILES).collect())
}

/// The files that differ between two commits, by path, at most [`MAX_FILES`].
///
/// # Errors
///
/// [`GitError`] when one of them isn't in the repo or git can't run.
pub fn between(repo: &Path, from: &str, to: &str) -> Result<Vec<Change>, GitError> {
    let (from, to) = (
        crate::branch::resolve(repo, from)?,
        crate::branch::resolve(repo, to)?,
    );
    let text = raw(
        repo,
        &[
            "diff",
            "--raw",
            "--numstat",
            "-z",
            "--no-renames",
            "--no-ext-diff",
            "--no-textconv",
            &from,
            &to,
            "--",
        ],
    )?;
    Ok(parse(&text).into_values().take(MAX_FILES).collect())
}

pub(crate) fn raw(dir: &Path, args: &[&str]) -> Result<String, GitError> {
    let out = output(dir, args)?;
    if !out.status.success() {
        return Err(GitError::Failed {
            args: args.join(" "),
            stderr: String::from_utf8_lossy(&out.stderr).trim().to_owned(),
        });
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Reads `git diff --raw --numstat -z`: `:<modes> <hashes> <letter>`, then the path, for every
/// file, followed by `<added>\t<removed>\t<path>` for every file.
pub(crate) fn parse(text: &str) -> BTreeMap<String, Change> {
    let mut found = BTreeMap::new();
    let mut parts = text.split('\0');
    while let Some(part) = parts.next() {
        if let Some(meta) = part.strip_prefix(':') {
            let Some(path) = parts.next() else { break };
            let kind = match meta.rsplit(' ').next().and_then(|l| l.chars().next()) {
                Some('A') => Kind::Added,
                Some('D') => Kind::Deleted,
                _ => Kind::Modified,
            };
            found.insert(
                path.to_owned(),
                Change {
                    path: path.to_owned(),
                    kind,
                    added: None,
                    removed: None,
                },
            );
        } else {
            let mut cells = part.splitn(3, '\t');
            if let (Some(added), Some(removed), Some(path)) =
                (cells.next(), cells.next(), cells.next())
                && let Some(change) = found.get_mut(path)
            {
                // `-` for a binary file.
                change.added = added.parse().ok();
                change.removed = removed.parse().ok();
            }
        }
    }
    found
}

/// The lines of `path` in `worktree` that aren't committed yet, as a unified diff. A new file is
/// all added lines.
///
/// # Errors
///
/// [`GitError`] when the worktree has no commit or git can't run.
pub fn uncommitted(worktree: &Path, path: &str) -> Result<String, GitError> {
    let text = raw(
        worktree,
        &[
            "--no-optional-locks",
            "diff",
            "--no-color",
            "--no-renames",
            "--no-ext-diff",
            "--no-textconv",
            "HEAD",
            "--",
            &format!(":(top,literal){path}"),
        ],
    )?;
    if !text.is_empty() {
        return Ok(text);
    }
    let Some(new) = small_text(&worktree.join(path)) else {
        return Ok(String::new());
    };
    let new = String::from_utf8_lossy(&new);
    let mut out = format!("@@ -0,0 +1,{} @@\n", new.lines().count());
    for l in new.lines() {
        out.push('+');
        out.push_str(l);
        out.push('\n');
    }
    Ok(out)
}

/// The lines of a new file, or none when it isn't a plain file, is large or is binary.
fn lines(path: &Path) -> Option<u32> {
    let bytes = small_text(path)?;
    let ends = bytes.split(|b| *b == b'\n').count() - 1;
    let open = usize::from(!bytes.is_empty() && !bytes.ends_with(b"\n"));
    u32::try_from(ends + open).ok()
}

/// A plain file's content, or none when it is something else (a link is not followed), large or
/// binary.
fn small_text(path: &Path) -> Option<Vec<u8>> {
    let meta = fs::symlink_metadata(path).ok()?;
    if !meta.is_file() || meta.len() > MAX_COUNTED {
        return None;
    }
    let mut bytes = Vec::new();
    fs::File::open(path)
        .ok()?
        .take(MAX_COUNTED)
        .read_to_end(&mut bytes)
        .ok()?;
    (!bytes.contains(&0)).then_some(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_raw_and_numstat() {
        let text = ":100644 100644 a1 0000 M\0src/a b.rs\0:000000 100644 0000 b2 A\0logo.png\0\
                    :100644 000000 c3 0000 D\0old.rs\0\
                    3\t1\tsrc/a b.rs\0-\t-\tlogo.png\0\u{30}\t9\told.rs\0";
        let found: Vec<_> = parse(text)
            .into_values()
            .map(|c| (c.path, c.kind, c.added, c.removed))
            .collect();
        assert_eq!(
            found,
            [
                ("logo.png".to_owned(), Kind::Added, None, None),
                ("old.rs".to_owned(), Kind::Deleted, Some(0), Some(9)),
                ("src/a b.rs".to_owned(), Kind::Modified, Some(3), Some(1)),
            ]
        );
    }
}
