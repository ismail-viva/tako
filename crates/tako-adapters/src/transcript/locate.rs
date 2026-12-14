//! Finds a CLI's transcript file from its adapter's `transcript_locator`.
//!
//! A locator is a path with `/` between parts. It may start with `~/` (the user's home) and use:
//!
//! - `{resume_token}`: the CLI's session id (`agent_session.resume_token`). Until it is known
//!   (or after a clear, when the CLI starts a new one Tako didn't pick) it matches any name.
//! - `{cwd_slug}`: the session's directory with every character but ASCII letters and digits
//!   turned into `-` (Claude Code's project folder name).
//! - `{project_hash}`: SHA-256 of the session's directory, in hex (Gemini CLI's).
//! - `*` within one part and `**` for any number of folders.
//!
//! [`find`] walks the matches, never more than [`MAX_VISITED`] entries, and [`pick`] keeps the
//! newest file changed since the session started.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use sha2::{Digest, Sha256};

use crate::AdapterError;
use crate::render::check_token;

/// Most directory entries one [`find`] looks at.
pub const MAX_VISITED: usize = 100_000;
/// Deepest a `**` goes.
pub const MAX_DEPTH: usize = 8;

/// What a locator is filled with.
#[derive(Debug, Clone, Copy)]
pub struct Place<'a> {
    /// The user's home.
    pub home: &'a Path,
    /// The session's directory (its worktree).
    pub cwd: &'a Path,
    /// The CLI's session id, when known.
    pub resume_token: Option<&'a str>,
}

/// The locator as path parts to match, after `~` and the placeholders are filled. The first
/// part is the absolute directory to start from.
///
/// # Errors
///
/// [`AdapterError::UnknownPlaceholder`] for a placeholder Tako doesn't know, and
/// [`AdapterError::UnsafeValue`] for a resume token that isn't a plain id.
pub fn pattern(locator: &str, place: Place<'_>) -> Result<Vec<String>, AdapterError> {
    const FIELD: &str = "transcript_locator";
    let cwd = place.cwd.to_string_lossy();
    let slug: String = cwd
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    let hash = hex(&Sha256::digest(cwd.as_bytes()));
    let token = match place.resume_token {
        Some(t) => {
            check_token(t).map_err(|_| AdapterError::UnsafeValue {
                name: "resume_token",
                value: t.to_owned(),
            })?;
            t.to_owned()
        }
        None => "*".to_owned(),
    };
    let mut filled = String::new();
    let mut rest = locator;
    while let Some(open) = rest.find('{') {
        filled.push_str(&rest[..open]);
        let close = rest[open..].find('}').map(|c| open + c).ok_or_else(|| {
            AdapterError::UnknownPlaceholder {
                field: FIELD,
                name: rest[open..].to_owned(),
            }
        })?;
        match &rest[open + 1..close] {
            "resume_token" => filled.push_str(&token),
            "cwd_slug" => filled.push_str(&slug),
            "project_hash" => filled.push_str(&hash),
            other => {
                return Err(AdapterError::UnknownPlaceholder {
                    field: FIELD,
                    name: other.to_owned(),
                });
            }
        }
        rest = &rest[close + 1..];
    }
    filled.push_str(rest);
    let bytes = filled.as_bytes();
    let drive = bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'/' | b'\\');
    let (base, relative) = if let Some(r) = filled.strip_prefix("~/") {
        (place.home.to_path_buf(), r.to_owned())
    } else if drive {
        // A Windows drive root, `C:/`.
        (PathBuf::from(&filled[..3]), filled[3..].to_owned())
    } else {
        (
            PathBuf::from("/"),
            filled.trim_start_matches('/').to_owned(),
        )
    };
    let mut parts = vec![base.to_string_lossy().into_owned()];
    parts.extend(
        relative
            .split('/')
            .filter(|p| !p.is_empty() && *p != ".")
            .map(str::to_owned),
    );
    if parts.iter().skip(1).any(|p| p == "..") {
        return Err(AdapterError::UnsafeValue {
            name: "transcript_locator",
            value: locator.to_owned(),
        });
    }
    Ok(parts)
}

/// Files matching `parts` (from [`pattern`]).
pub fn find(parts: &[String]) -> Vec<PathBuf> {
    let Some((base, rest)) = parts.split_first() else {
        return Vec::new();
    };
    let mut found = Vec::new();
    let mut visited = 0;
    walk(Path::new(base), rest, 0, &mut found, &mut visited);
    found
}

fn walk(dir: &Path, rest: &[String], depth: usize, found: &mut Vec<PathBuf>, visited: &mut usize) {
    let Some((part, tail)) = rest.split_first() else {
        if dir.is_file() {
            found.push(dir.to_path_buf());
        }
        return;
    };
    if *visited >= MAX_VISITED {
        return;
    }
    if part == "**" {
        // Zero folders, then one more each time.
        walk(dir, tail, depth, found, visited);
        if depth < MAX_DEPTH {
            for child in children(dir, visited) {
                if child.is_dir() {
                    walk(&child, rest, depth + 1, found, visited);
                }
            }
        }
    } else if part.contains('*') {
        for child in children(dir, visited) {
            let name = child.file_name().map(|n| n.to_string_lossy().into_owned());
            if name.is_some_and(|n| wildcard(part, &n)) {
                walk(&child, tail, depth, found, visited);
            }
        }
    } else {
        let next = dir.join(part);
        if next.exists() {
            walk(&next, tail, depth, found, visited);
        }
    }
}

fn children(dir: &Path, visited: &mut usize) -> Vec<PathBuf> {
    let Ok(read) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in read.flatten() {
        *visited += 1;
        if *visited > MAX_VISITED {
            break;
        }
        out.push(entry.path());
    }
    out.sort();
    out
}

/// Whether `name` matches `pattern`, where `*` stands for any characters.
pub fn wildcard(pattern: &str, name: &str) -> bool {
    let pieces: Vec<&str> = pattern.split('*').collect();
    let (first, last) = (pieces[0], pieces[pieces.len() - 1]);
    if pieces.len() == 1 {
        return pattern == name;
    }
    if !name.starts_with(first) || name.len() < first.len() + last.len() || !name.ends_with(last) {
        return false;
    }
    let mut middle = &name[first.len()..name.len() - last.len()];
    for piece in &pieces[1..pieces.len() - 1] {
        match middle.find(piece) {
            Some(i) => middle = &middle[i + piece.len()..],
            None => return false,
        }
    }
    true
}

/// The newest of `files` changed at or after `since`, leaving out `taken` (files other
/// sessions already read).
pub fn pick(files: Vec<PathBuf>, since: SystemTime, taken: &[PathBuf]) -> Option<PathBuf> {
    files
        .into_iter()
        .filter(|f| !taken.contains(f))
        .filter_map(|f| {
            let modified = std::fs::metadata(&f).and_then(|m| m.modified()).ok()?;
            (modified >= since).then_some((modified, f))
        })
        .max_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)))
        .map(|(_, f)| f)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
