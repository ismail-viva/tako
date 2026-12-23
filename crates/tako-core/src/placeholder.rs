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
