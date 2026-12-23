//! `{{name}}` placeholders: the one parser the prompt templates and the workflow handoffs share.
//! Spaces inside the braces are allowed. A value is put in as it is and never parsed again, so
//! text an agent wrote can't smuggle in a placeholder.

/// One piece of a parsed template.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Piece<'a> {
    /// Text to keep.
    Text(&'a str),
    /// A placeholder.
    Var {
        /// Its name, without braces and spaces.
        name: &'a str,
        /// Where its `{{` starts, in bytes.
        offset: usize,
    },
}

/// A `{{` with no `}}` after it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("the {{{{ at character {offset} is never closed")]
pub struct Unclosed {
    /// Where it starts, in bytes.
    pub offset: usize,
}

/// Splits `body` into text and placeholders.
///
/// # Errors
///
/// [`Unclosed`].
pub fn parse(body: &str) -> Result<Vec<Piece<'_>>, Unclosed> {
    let mut pieces = Vec::new();
    let mut rest = body;
    let mut at = 0;
    while let Some(open) = rest.find("{{") {
        if open > 0 {
            pieces.push(Piece::Text(&rest[..open]));
        }
        let offset = at + open;
        let after = &rest[open + 2..];
        let close = after.find("}}").ok_or(Unclosed { offset })?;
        pieces.push(Piece::Var {
            name: after[..close].trim(),
            offset,
        });
        let used = open + 2 + close + 2;
        rest = &rest[used..];
        at += used;
    }
    if !rest.is_empty() {
        pieces.push(Piece::Text(rest));
    }
    Ok(pieces)
}

/// The part of a placeholder name being typed at the end of `before` (the text up to the
/// caret): what follows a `{{` that isn't closed yet. `None` when no placeholder is open there.
#[must_use]
pub fn typing(before: &str) -> Option<&str> {
    let name = before[before.rfind("{{")? + 2..].trim_start();
    name.chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_'))
        .then_some(name)
}

/// The `names` that fit the placeholder open at the end of `before`: those that start with what
/// is typed. Empty when none is open.
#[must_use]
pub fn fitting<'n>(before: &str, names: impl IntoIterator<Item = &'n str>) -> Vec<&'n str> {
    typing(before).map_or_else(Vec::new, |part| {
        names.into_iter().filter(|n| n.starts_with(part)).collect()
    })
}

/// What Tab types to finish the placeholder open at the end of `before`: the rest of the
/// `at`-th name that fits (the last when `at` is past it), and its `}}`. `None` when none is open
/// or fits.
#[must_use]
pub fn complete<'n>(
    before: &str,
    names: impl IntoIterator<Item = &'n str>,
    at: usize,
) -> Option<String> {
    let fits = fitting(before, names);
    let name = fits.get(at.min(fits.len().checked_sub(1)?))?;
    Some(format!("{}}}}}", &name[typing(before)?.len()..]))
}

/// The name in `names` a mistyped `name` most likely stands for ("did you mean"): the closest by
/// edits (a letter added, dropped or changed), when it is at most two edits away and closer
/// than half the name's length. `None` when nothing is that close, or `name` is one of them.
#[must_use]
pub fn nearest<'n>(name: &str, names: impl IntoIterator<Item = &'n str>) -> Option<&'n str> {
    let limit = 2.min(name.len().saturating_sub(1) / 2);
    let mut best: Option<(usize, &'n str)> = None;
    for known in names {
        let d = edits(name.as_bytes(), known.as_bytes());
        if d == 0 {
            return None;
        }
        if d <= limit && best.is_none_or(|(b, _)| d < b) {
            best = Some((d, known));
        }
    }
    best.map(|(_, known)| known)
}

/// The edit distance between `a` and `b`.
fn edits(a: &[u8], b: &[u8]) -> usize {
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, x) in a.iter().enumerate() {
        let mut last = row[0];
        row[0] = i + 1;
        for (j, y) in b.iter().enumerate() {
            let swap = last + usize::from(x != y);
            last = row[j + 1];
            row[j + 1] = swap.min(last + 1).min(row[j] + 1);
        }
    }
    row[b.len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_open_placeholder_is_completed_by_name() {
        assert_eq!(typing("Hi {{"), Some(""));
        assert_eq!(typing("Hi {{ task.k"), Some("task.k"));
        assert_eq!(typing("Hi {{task.key}}"), None, "closed");
        assert_eq!(typing("Hi {{task.key}} {{fr"), Some("fr"));
        assert_eq!(typing("Hi {{a b"), None, "not a name");
        assert_eq!(typing("Hi {"), None);
        let names = ["task.key", "from.summary", "task.title"];
        assert_eq!(complete("{{", names, 0).as_deref(), Some("task.key}}"));
        assert_eq!(complete("{{ task.t", names, 0).as_deref(), Some("itle}}"));
        assert_eq!(complete("{{from.summary", names, 0).as_deref(), Some("}}"));
        assert_eq!(complete("{{nope", names, 0), None);
        assert_eq!(complete("no braces", names, 0), None);
        // The arrows pick another one that fits; past the last is the last.
        assert_eq!(fitting("{{task.", names), ["task.key", "task.title"]);
        assert_eq!(complete("{{task.", names, 1).as_deref(), Some("title}}"));
        assert_eq!(complete("{{task.", names, 9).as_deref(), Some("title}}"));
        assert_eq!(fitting("closed {{task.key}}", names), [""; 0]);
    }
    #[test]
    fn a_mistyped_name_finds_the_one_meant() {
        let names = ["task.key", "task.title", "agent.name", "team.previous"];
        assert_eq!(nearest("task.keyy", names), Some("task.key"));
        assert_eq!(nearest("task.titel", names), Some("task.title"));
        assert_eq!(nearest("agnt.name", names), Some("agent.name"));
        assert_eq!(nearest("task.key", names), None, "already a name");
        assert_eq!(nearest("task.goal", names), None, "too far from any");
        assert_eq!(nearest("ab", names), None, "too short to guess");
        assert_eq!(nearest("", names), None);
    }
}
