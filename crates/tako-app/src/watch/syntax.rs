//! Colours for code in a transcript: keywords, strings, comments, numbers and the names of
//! calls, told apart by a small scanner that knows each language's keywords and comment sign.
//! It is no parser: it only has to make a snippet easier to read, in any theme.

use std::ops::Range;

/// What a stretch of code is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Token {
    /// A word the language keeps for itself.
    Keyword,
    /// Quoted text.
    Text,
    /// A comment.
    Comment,
    /// A number.
    Number,
    /// A name that is called.
    Call,
}

/// A language as the scanner sees it: its keywords and what starts a comment.
struct Lang {
    keywords: &'static [&'static str],
    line: &'static [&'static str],
    block: Option<(&'static str, &'static str)>,
}

const C_BLOCK: Option<(&str, &str)> = Some(("/*", "*/"));

fn lang(name: &str) -> Option<Lang> {
    Some(match name {
        "rust" | "rs" => Lang {
            keywords: &[
                "as", "async", "await", "break", "const", "continue", "crate", "dyn", "else",
                "enum", "extern", "false", "fn", "for", "if", "impl", "in", "let", "loop", "match",
                "mod", "move", "mut", "pub", "ref", "return", "self", "Self", "static", "struct",
                "super", "trait", "true", "type", "unsafe", "use", "where", "while",
            ],
            line: &["//"],
            block: C_BLOCK,
        },
        "python" | "py" => Lang {
            keywords: &[
                "and", "as", "assert", "async", "await", "break", "class", "continue", "def",
                "del", "elif", "else", "except", "False", "finally", "for", "from", "global", "if",
                "import", "in", "is", "lambda", "None", "nonlocal", "not", "or", "pass", "raise",
                "return", "True", "try", "while", "with", "yield",
            ],
            line: &["#"],
            block: None,
        },
        "javascript" | "js" | "jsx" | "typescript" | "ts" | "tsx" => Lang {
            keywords: &[
                "async",
                "await",
                "break",
                "case",
                "catch",
                "class",
                "const",
                "continue",
                "default",
                "delete",
                "do",
                "else",
                "export",
                "extends",
                "false",
                "finally",
                "for",
                "from",
                "function",
                "if",
                "import",
                "in",
                "instanceof",
                "interface",
                "let",
                "new",
                "null",
                "of",
                "return",
                "static",
                "super",
                "switch",
                "this",
                "throw",
                "true",
                "try",
                "type",
                "typeof",
                "undefined",
                "var",
                "void",
                "while",
                "yield",
            ],
            line: &["//"],
            block: C_BLOCK,
        },
        "go" | "golang" => Lang {
            keywords: &[
                "break",
                "case",
                "chan",
                "const",
                "continue",
                "default",
                "defer",
                "else",
                "false",
                "for",
                "func",
                "go",
                "if",
                "import",
                "interface",
                "map",
                "nil",
                "package",
                "range",
                "return",
                "select",
                "struct",
                "switch",
                "true",
                "type",
                "var",
            ],
            line: &["//"],
            block: C_BLOCK,
        },
        "c" | "h" | "cpp" | "c++" | "cc" | "java" | "kotlin" | "swift" | "csharp" | "cs" => Lang {
            keywords: &[
                "auto",
                "bool",
                "break",
                "case",
                "catch",
                "char",
                "class",
                "const",
                "continue",
                "default",
                "do",
                "double",
                "else",
                "enum",
                "extends",
                "false",
                "final",
                "float",
                "for",
                "fun",
                "func",
                "if",
                "import",
                "int",
                "let",
                "long",
                "namespace",
                "new",
                "null",
                "nullptr",
                "private",
                "protected",
                "public",
                "return",
                "static",
                "struct",
                "switch",
                "this",
                "throw",
                "true",
                "try",
                "using",
                "val",
                "var",
                "void",
                "while",
            ],
            line: &["//"],
            block: C_BLOCK,
        },
        "bash" | "sh" | "shell" | "zsh" | "fish" | "console" => Lang {
            keywords: &[
                "case", "do", "done", "elif", "else", "esac", "export", "fi", "for", "function",
                "if", "in", "local", "return", "then", "while",
            ],
            line: &["#"],
            block: None,
        },
        "sql" => Lang {
            keywords: &[
                "and", "as", "by", "create", "delete", "from", "group", "insert", "into", "join",
                "left", "limit", "not", "null", "on", "or", "order", "select", "set", "table",
                "update", "values", "where", "AND", "AS", "BY", "CREATE", "DELETE", "FROM",
                "GROUP", "INSERT", "INTO", "JOIN", "LEFT", "LIMIT", "NOT", "NULL", "ON", "OR",
                "ORDER", "SELECT", "SET", "TABLE", "UPDATE", "VALUES", "WHERE",
            ],
            line: &["--"],
            block: C_BLOCK,
        },
        "json" | "jsonc" => Lang {
            keywords: &["true", "false", "null"],
            line: &["//"],
            block: None,
        },
        "toml" | "yaml" | "yml" | "ini" | "dockerfile" | "makefile" | "ruby" | "rb" => Lang {
            keywords: &[
                "true", "false", "null", "def", "end", "do", "if", "else", "class", "module",
                "return", "require", "FROM", "RUN", "COPY", "CMD", "ENV", "WORKDIR",
            ],
            line: &["#"],
            block: None,
        },
        _ => return None,
    })
}

/// Whether `name` is a language the scanner colours.
#[must_use]
#[cfg(test)]
pub(crate) fn known(name: &str) -> bool {
    lang(name).is_some()
}

/// The coloured stretches of `code` in the language `name`, in order and without overlap;
/// none for a language it doesn't know.
#[must_use]
pub(crate) fn tokens(name: &str, code: &str) -> Vec<(Range<usize>, Token)> {
    let Some(lang) = lang(name) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let bytes = code.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let rest = &code[i..];
        let c = bytes[i];
        if let Some((open, close)) = lang.block
            && rest.starts_with(open)
        {
            let end = rest[open.len()..]
                .find(close)
                .map_or(code.len(), |at| i + open.len() + at + close.len());
            out.push((i..end, Token::Comment));
            i = end;
        } else if lang.line.iter().any(|sign| rest.starts_with(sign)) {
            let end = rest.find('\n').map_or(code.len(), |at| i + at);
            out.push((i..end, Token::Comment));
            i = end;
        } else if c == b'"' || c == b'\'' || c == b'`' {
            let end = quoted(bytes, i);
            // A lone quote (a lifetime, an apostrophe) is no text.
            if end > i + 1 {
                out.push((i..end, Token::Text));
            }
            i = end.max(i + 1);
        } else if c.is_ascii_digit() {
            let end = run(bytes, i, |b| {
                b.is_ascii_alphanumeric() || b == b'.' || b == b'_'
            });
            out.push((i..end, Token::Number));
            i = end;
        } else if c.is_ascii_alphabetic() || c == b'_' {
            let end = run(bytes, i, |b| b.is_ascii_alphanumeric() || b == b'_');
            let word = &code[i..end];
            if lang.keywords.contains(&word) {
                out.push((i..end, Token::Keyword));
            } else if bytes.get(end) == Some(&b'(') {
                out.push((i..end, Token::Call));
            }
            i = end;
        } else {
            // Past one whole character, whatever its width.
            i += rest.chars().next().map_or(1, char::len_utf8);
        }
    }
    out
}

/// The end of the run from `start` whose bytes all pass `keep`.
fn run(bytes: &[u8], start: usize, keep: impl Fn(u8) -> bool) -> usize {
    let mut end = start;
    while end < bytes.len() && keep(bytes[end]) {
        end += 1;
    }
    end
}

/// The end of the quoted text that opens at `start`: past its closing quote on the same line,
/// or `start + 1` when the line ends first.
fn quoted(bytes: &[u8], start: usize) -> usize {
    let quote = bytes[start];
    let mut i = start + 1;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i += 1,
            b'\n' if quote != b'`' => return start + 1,
            b if b == quote => return i + 1,
            _ => {}
        }
        i += 1;
    }
    start + 1
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seen(lang: &str, code: &str) -> Vec<(String, Token)> {
        tokens(lang, code)
            .into_iter()
            .map(|(r, t)| (code[r].to_owned(), t))
            .collect()
    }

    #[test]
    fn rust_is_told_apart() {
        let code = "pub fn row(&'a self) -> u8 { // note\n    let n = 42; call(\"a \\\" b\") }";
        let found = seen("rust", code);
        let has = |text: &str, token| found.contains(&(text.to_owned(), token));
        assert!(has("pub", Token::Keyword) && has("fn", Token::Keyword));
        assert!(has("let", Token::Keyword) && has("self", Token::Keyword));
        assert!(has("row", Token::Call) && has("call", Token::Call));
        assert!(has("// note", Token::Comment));
        assert!(has("42", Token::Number));
        assert!(has("\"a \\\" b\"", Token::Text));
        // The lifetime's quote isn't a string that swallows the line.
        assert!(!found.iter().any(|(text, _)| text.starts_with('\'')));
    }

    #[test]
    fn stretches_are_in_order_whole_characters_and_apart() {
        let code = "x = \"héllo – wörld\"  # ünïcode ✓\ny = f(1) /* open";
        for name in [
            "python", "rust", "js", "bash", "sql", "json", "toml", "go", "c",
        ] {
            let mut last = 0;
            for (range, _) in tokens(name, code) {
                assert!(range.start >= last && range.end > range.start, "{name}");
                assert!(code.is_char_boundary(range.start) && code.is_char_boundary(range.end));
                last = range.end;
            }
        }
        assert!(tokens("klingon", code).is_empty() && !known("klingon"));
        assert!(known("rs") && known("typescript"));
        assert_eq!(
            seen("python", "# all\nprint(1)")[0],
            ("# all".to_owned(), Token::Comment)
        );
    }
}
