//! What a transcript entry says, as blocks to draw: Markdown for words, a diff for edits, plain
//! code for commands and output. Pure, so it is tested without a window. Folded entries keep
//! their first lines and count the rest.

use pulldown_cmark::{CodeBlockKind, Event, Options, Parser, Tag, TagEnd};
use serde_json::Value;

use super::model::{Look, Row};
use crate::prose::{Style, Words};

/// Lines drawn of an open entry; y copies all of it.
const OPEN_LINES: usize = 400;
/// Characters drawn of one line of code or output.
const LINE_CHARS: usize = 1000;
/// Characters of words a folded thought or prompt keeps.
const THOUGHT_CHARS: usize = 320;

/// One piece of an entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Block {
    /// A paragraph.
    Text(Words),
    /// A heading and its level, 1 to 6.
    Heading(u8, Words),
    /// A list item: its depth from 0, its bullet or number, its words.
    Item(usize, String, Words),
    /// A quoted paragraph.
    Quote(Words),
    /// Code or output, as written.
    Code(String),
    /// A table: its heading cells, then its rows.
    Table(Vec<Words>, Vec<Vec<Words>>),
    /// A fenced block of code and the language its fence names.
    Fence(String, String),
    /// A picture: where it is, and what it shows.
    Image(String, String),
    /// A line across.
    Rule,
    /// Changed lines: `+`, `-`, a space, or `@` for a heading.
    Diff(Vec<(char, String)>),
}

/// An entry's blocks.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Content {
    /// What to draw.
    pub(crate) blocks: Vec<Block>,
    /// Lines left out.
    pub(crate) hidden: usize,
    /// Lines an edit adds and removes.
    pub(crate) changed: (usize, usize),
}

/// The lines a folded entry shows.
fn fold_lines(r: &Row) -> usize {
    match r.look {
        Look::Reply | Look::Summary => OPEN_LINES,
        Look::Prompt | Look::Edit => 14,
        Look::Message | Look::Error => 12,
        Look::Command => 8,
        Look::Output if super::model::is_command(&r.tool) => 8,
        Look::Permission => 6,
        Look::Thinking => 3,
        // One line says it: the file read, the search made, how much came back.
        Look::Tool | Look::Output => 0,
        Look::System => 1,
        // One line each; a chip's call opens like a tool's.
        Look::Strip | Look::Chip | Look::Slash => 0,
    }
}

/// What to draw for `r`, folded or `open`.
#[must_use]
pub(crate) fn content(r: &Row, open: bool) -> Content {
    let limit = if open { OPEN_LINES } else { fold_lines(r) };
    match r.look {
        Look::Prompt | Look::Reply | Look::Summary | Look::Message => {
            let (text, hidden) = head(r.text(), limit);
            Content {
                blocks: markdown(&text),
                hidden,
                ..Content::default()
            }
        }
        Look::Thinking | Look::System | Look::Permission => {
            let (mut text, mut hidden) = head(r.text().trim(), limit);
            if !open && let Some((at, _)) = text.char_indices().nth(THOUGHT_CHARS) {
                text.truncate(at);
                text.push('…');
                hidden = hidden.max(1);
            }
            Content {
                blocks: vec![Block::Text(Words {
                    text,
                    ..Words::default()
                })],
                hidden,
                ..Content::default()
            }
        }
        Look::Edit => edit(r, limit),
        Look::Command => code(&command(r), limit),
        Look::Tool | Look::Chip => code(r.body.as_deref().unwrap_or_default(), limit),
        Look::Strip | Look::Slash => Content::default(),
        Look::Output | Look::Error => {
            let mut c = code(&plain(r.text()), limit);
            if limit == 0 {
                // Its summary is on show, which is the first line.
                c.hidden = c.hidden.saturating_sub(1);
            }
            c
        }
    }
}

/// The first `limit` lines of `text`, and how many are left.
fn head(text: &str, limit: usize) -> (String, usize) {
    let text = text.trim_end();
    let kept: Vec<&str> = text.lines().take(limit).collect();
    let hidden = text.lines().count() - kept.len();
    (kept.join("\n"), hidden)
}

fn code(text: &str, limit: usize) -> Content {
    let (text, hidden) = head(text, limit);
    let text: Vec<String> = text.lines().map(short).collect();
    Content {
        blocks: if text.is_empty() {
            Vec::new()
        } else {
            vec![Block::Code(text.join("\n"))]
        },
        hidden,
        ..Content::default()
    }
}

/// A line cut to what is worth drawing, with tabs as spaces.
fn short(line: &str) -> String {
    let mut out = line.replace('\t', "    ");
    if let Some((at, _)) = out.char_indices().nth(LINE_CHARS) {
        out.truncate(at);
        out.push('…');
    }
    out
}

/// `text` without terminal escape sequences and carriage returns.
fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\u{1b}' if chars.peek() == Some(&'[') => {
                chars.next();
                // Parameters, then one final letter or sign.
                for c in chars.by_ref() {
                    if ('@'..='~').contains(&c) {
                        break;
                    }
                }
            }
            '\u{1b}' | '\r' => {}
            c => out.push(c),
        }
    }
    out
}

fn input(r: &Row) -> Option<Value> {
    serde_json::from_str(r.body.as_deref()?).ok()
}

/// The command a shell call runs, whole.
fn command(r: &Row) -> String {
    let input = input(r);
    let cmd = input
        .as_ref()
        .and_then(|v| v.get("command").or_else(|| v.get("cmd")));
    match cmd {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(a)) => a
            .iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join(" "),
        _ => match r.detail() {
            "" => r.text().to_owned(),
            d => d.to_owned(),
        },
    }
}

/// What a search looks for (its place is the call's file).
#[must_use]
pub(crate) fn sought(r: &Row) -> Option<String> {
    let input = input(r)?;
    ["pattern", "query"]
        .iter()
        .find_map(|k| input.get(k)?.as_str())
        .filter(|s| !s.trim().is_empty())
        .map(str::to_owned)
}

/// What a shell call says it is for.
#[must_use]
pub(crate) fn purpose(r: &Row) -> Option<String> {
    input(r)?
        .get("description")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .map(str::to_owned)
}

fn edit(r: &Row, limit: usize) -> Content {
    let Some(mut lines) = diff(r) else {
        return code(r.body.as_deref().unwrap_or_default(), limit);
    };
    let count = |sign| lines.iter().filter(|(s, _)| *s == sign).count();
    let changed = (count('+'), count('-'));
    let hidden = lines.len().saturating_sub(limit);
    lines.truncate(limit);
    for (_, l) in &mut lines {
        *l = short(l);
    }
    Content {
        blocks: vec![Block::Diff(lines)],
        hidden,
        changed,
    }
}

/// The lines an edit's input changes, in the shapes the CLIs send: old and new text, a list of
/// those, a whole file, or a patch.
fn diff(r: &Row) -> Option<Vec<(char, String)>> {
    let body = r.body.as_deref()?;
    let Some(v) = input(r).filter(Value::is_object) else {
        return body.contains("*** ").then(|| patch(body));
    };
    let field = |v: &Value, names: &[&str]| -> Option<String> {
        names
            .iter()
            .find_map(|n| v.get(*n).and_then(Value::as_str))
            .map(str::to_owned)
    };
    let pair = |v: &Value| {
        let new = field(v, &["new_string", "new_str", "new_source"])?;
        let old = field(v, &["old_string", "old_str"]).unwrap_or_default();
        Some(replaced(&old, &new))
    };
    if let Some(edits) = v.get("edits").and_then(Value::as_array) {
        let mut out = Vec::new();
        for e in edits.iter().filter_map(pair) {
            if !out.is_empty() {
                out.push(('@', String::new()));
            }
            out.extend(e);
        }
        return (!out.is_empty()).then_some(out);
    }
    if let Some(p) = field(&v, &["patch", "input"]) {
        return Some(patch(&p));
    }
    pair(&v).or_else(|| {
        field(&v, &["content", "file_text"])
            .map(|c| c.lines().map(|l| ('+', l.to_owned())).collect())
    })
}

/// `old` replaced by `new`: the lines both start and end with stay as they are.
fn replaced(old: &str, new: &str) -> Vec<(char, String)> {
    let (old, new): (Vec<&str>, Vec<&str>) = (old.lines().collect(), new.lines().collect());
    let start = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
    let end = old[start..]
        .iter()
        .rev()
        .zip(new[start..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    let signed = |sign: char, lines: &[&str]| -> Vec<(char, String)> {
        lines.iter().map(|l| (sign, (*l).to_owned())).collect()
    };
    let mut out = signed(' ', &old[..start]);
    out.extend(signed('-', &old[start..old.len() - end]));
    out.extend(signed('+', &new[start..new.len() - end]));
    out.extend(signed(' ', &old[old.len() - end..]));
    out
}

/// An `apply_patch` patch or a unified diff.
fn patch(text: &str) -> Vec<(char, String)> {
    text.lines()
        .filter(|l| !matches!(*l, "*** Begin Patch" | "*** End Patch" | "*** End of File"))
        .map(|l| {
            if let Some(name) = l.strip_prefix("*** ") {
                return ('@', name.to_owned());
            }
            if l.starts_with("+++") || l.starts_with("---") || l.starts_with("@@") {
                return ('@', l.trim_matches('@').trim().to_owned());
            }
            let mut chars = l.chars();
            match chars.next() {
                Some(s @ ('+' | '-' | ' ')) => (s, chars.as_str().to_owned()),
                _ => (' ', l.to_owned()),
            }
        })
        .collect()
}

/// Markdown as blocks. Line breaks stay where they were written, and HTML is shown as text.
#[must_use]
pub(crate) fn markdown(text: &str) -> Vec<Block> {
    let mut b = Builder::default();
    for event in Parser::new_ext(
        text,
        Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS,
    ) {
        b.event(event);
    }
    b.flush();
    b.out
}

#[derive(Default)]
struct Builder {
    out: Vec<Block>,
    words: Words,
    mark: Style,
    heading: Option<u8>,
    quotes: usize,
    /// The open lists' next numbers; none for bullets.
    lists: Vec<Option<u64>>,
    /// The bullet of the item whose first words are still to come.
    bullet: Option<String>,
    code: Option<String>,
    /// The language the open fence names.
    lang: String,
    /// The picture whose words (what it shows) are being read.
    image: Option<String>,
    table: Vec<Vec<Words>>,
    in_table: bool,
}

impl Builder {
    fn event(&mut self, e: Event<'_>) {
        match e {
            Event::Start(tag) => self.start(tag),
            Event::End(tag) => self.end(tag),
            Event::Text(t) => match &mut self.code {
                Some(c) => c.push_str(&t),
                None => self.words.push(&t, self.mark),
            },
            Event::Code(t) => {
                let mark = Style {
                    code: true,
                    ..self.mark
                };
                self.words.push(&t, mark);
            }
            Event::Html(t) | Event::InlineHtml(t) => self.words.push(&t, self.mark),
            Event::SoftBreak | Event::HardBreak => self.words.push("\n", self.mark),
            Event::Rule => {
                self.flush();
                self.out.push(Block::Rule);
            }
            Event::TaskListMarker(done) => {
                self.bullet = Some(if done { "☑" } else { "☐" }.to_owned());
            }
            Event::FootnoteReference(_) | Event::InlineMath(_) | Event::DisplayMath(_) => {}
        }
    }

    fn start(&mut self, tag: Tag<'_>) {
        match tag {
            Tag::Heading { level, .. } => {
                self.flush();
                self.heading = Some(level as u8);
            }
            Tag::BlockQuote(_) => {
                self.flush();
                self.quotes += 1;
            }
            Tag::CodeBlock(kind) => {
                self.flush();
                self.lang = match kind {
                    CodeBlockKind::Fenced(info) => info
                        .split([' ', ',', '{'])
                        .next()
                        .unwrap_or_default()
                        .to_ascii_lowercase(),
                    CodeBlockKind::Indented => String::new(),
                };
                self.code = Some(String::new());
            }
            Tag::List(first) => {
                self.flush();
                self.lists.push(first);
            }
            Tag::Item => {
                self.flush();
                self.bullet = Some(match self.lists.last_mut() {
                    Some(Some(n)) => {
                        *n += 1;
                        format!("{}.", *n - 1)
                    }
                    _ => "•".to_owned(),
                });
            }
            Tag::Table(_) => {
                self.flush();
                self.in_table = true;
            }
            Tag::TableHead | Tag::TableRow => self.table.push(Vec::new()),
            Tag::Strong => self.mark.bold = true,
            Tag::Emphasis => self.mark.italic = true,
            Tag::Strikethrough => self.mark.strike = true,
            Tag::Link { .. } => self.mark.link = true,
            Tag::Image { dest_url, .. } => {
                self.flush();
                self.image = Some(dest_url.into_string());
            }
            Tag::Paragraph | Tag::HtmlBlock => self.flush(),
            _ => {}
        }
    }

    fn end(&mut self, tag: TagEnd) {
        match tag {
            TagEnd::Heading(_) => {
                self.flush();
                self.heading = None;
            }
            TagEnd::BlockQuote(_) => {
                self.flush();
                self.quotes = self.quotes.saturating_sub(1);
            }
            TagEnd::CodeBlock => {
                if let Some(c) = self.code.take() {
                    let lines: Vec<String> = c.trim_end().lines().map(short).collect();
                    let lang = std::mem::take(&mut self.lang);
                    self.out.push(if lang.is_empty() {
                        Block::Code(lines.join("\n"))
                    } else {
                        Block::Fence(lang, lines.join("\n"))
                    });
                }
            }
            TagEnd::Image => {
                if let Some(src) = self.image.take() {
                    let shows = std::mem::take(&mut self.words).text;
                    self.out.push(Block::Image(src, shows));
                }
            }
            TagEnd::List(_) => {
                self.flush();
                self.lists.pop();
            }
            TagEnd::Item => {
                self.flush();
                self.bullet = None;
            }
            TagEnd::TableCell => {
                let mut cell = std::mem::take(&mut self.words);
                if cell.text.chars().count() > LINE_CHARS {
                    // One endless cell would take the whole page.
                    cell = Words {
                        text: short(&cell.text),
                        ..Words::default()
                    };
                }
                if let Some(row) = self.table.last_mut() {
                    row.push(cell.mark());
                }
            }
            TagEnd::Table => {
                self.in_table = false;
                let mut rows = std::mem::take(&mut self.table).into_iter();
                let head = rows.next().unwrap_or_default();
                self.out.push(Block::Table(head, rows.collect()));
            }
            TagEnd::Strong => self.mark.bold = false,
            TagEnd::Emphasis => self.mark.italic = false,
            TagEnd::Strikethrough => self.mark.strike = false,
            TagEnd::Link => self.mark.link = false,
            TagEnd::Paragraph | TagEnd::HtmlBlock => self.flush(),
            _ => {}
        }
    }

    /// Ends the words so far as a block of what they are in.
    fn flush(&mut self) {
        if self.in_table {
            return;
        }
        let mut words = std::mem::take(&mut self.words);
        words.trim();
        if words.text.is_empty() {
            return;
        }
        let words = words.mark();
        self.out.push(if let Some(level) = self.heading {
            Block::Heading(level, words)
        } else if !self.lists.is_empty() {
            // A later paragraph of the item lines up under its words.
            let bullet = self.bullet.take().unwrap_or_default();
            Block::Item(self.lists.len() - 1, bullet, words)
        } else if self.quotes > 0 {
            Block::Quote(words)
        } else {
            Block::Text(words)
        });
    }
}

#[cfg(test)]
mod tests {
    use super::super::model::{rows, tests::everything, tests::item};
    use super::*;
    use tako_proto::transcript::Item;

    fn row(kind: &str, tool: &str, body: &str) -> Row {
        let e = Item {
            tool_name: (!tool.is_empty()).then(|| tool.to_owned()),
            body: Some(body.into()),
            ..item(0, kind, tool)
        };
        rows(&[e], &everything()).remove(0)
    }

    fn rich(text: &str) -> Words {
        Words {
            text: text.into(),
            ..Words::default()
        }
    }

    #[test]
    fn markdown_becomes_blocks() {
        let b = markdown(
            "## Done\n\nUse `csv` **now**.\nNext line\n\n- one\n  - two\n\n3. three\n\n> quoted\n\n---\n\n```rs\nfn a() {}\n```\n\n| a | bb |\n|---|---|\n| ccc | d |\n\n<note>hi</note>",
        );
        let Block::Text(words) = &b[1] else {
            panic!("{b:?}");
        };
        assert_eq!(words.text, "Use csv now.\nNext line");
        assert_eq!(
            words.styles,
            [
                (
                    4..7,
                    Style {
                        code: true,
                        ..Style::default()
                    }
                ),
                (
                    8..11,
                    Style {
                        bold: true,
                        ..Style::default()
                    }
                )
            ]
        );
        assert_eq!(b[0], Block::Heading(2, rich("Done")));
        assert_eq!(b[2], Block::Item(0, "•".into(), rich("one")));
        assert_eq!(b[3], Block::Item(1, "•".into(), rich("two")));
        assert_eq!(b[4], Block::Item(0, "3.".into(), rich("three")));
        assert_eq!(b[5], Block::Quote(rich("quoted")));
        assert_eq!(b[6], Block::Rule);
        assert_eq!(b[7], Block::Fence("rs".into(), "fn a() {}".into()));
        assert_eq!(
            b[8],
            Block::Table(
                vec![rich("a"), rich("bb")],
                vec![vec![rich("ccc"), rich("d")]]
            )
        );
        assert_eq!(b[9], Block::Text(rich("<note>hi</note>")));
    }

    #[test]
    fn words_that_stand_for_something_are_marked() {
        use crate::prose::Badge;
        let b = markdown("- SHOP-42: tests PASS, +31 −6 in `PASS.rs`");
        let Block::Item(_, _, words) = &b[0] else {
            panic!("{b:?}");
        };
        let badges: Vec<Badge> = words.badges.iter().map(|(_, b)| *b).collect();
        assert_eq!(
            badges,
            [Badge::Task, Badge::Good, Badge::Added, Badge::Removed],
            "never inside code"
        );
    }

    #[test]
    fn an_endless_table_cell_is_cut() {
        let b = markdown(&format!("| {} |\n|---|\n| b |\n", "é".repeat(70_000)));
        let Block::Table(head, _) = &b[0] else {
            panic!("a table");
        };
        assert!(head[0].text.chars().count() <= LINE_CHARS + 1);
    }

    #[test]
    fn an_edit_is_a_diff() {
        let r = row(
            "tool_call",
            "Edit",
            r#"{"file_path":"a.rs","old_string":"a\nb\nc","new_string":"a\nB\nB2\nc"}"#,
        );
        let c = content(&r, false);
        assert_eq!(c.changed, (2, 1));
        let want = [(' ', "a"), ('-', "b"), ('+', "B"), ('+', "B2"), (' ', "c")];
        assert_eq!(
            c.blocks,
            [Block::Diff(
                want.iter().map(|(s, l)| (*s, (*l).to_owned())).collect()
            )]
        );
        // A new file is all added; a patch keeps its signs and names its files.
        let r = row("tool_call", "Write", r#"{"content":"x\ny"}"#);
        assert_eq!(content(&r, false).changed, (2, 0));
        let r = row(
            "tool_call",
            "apply_patch",
            "*** Begin Patch\n*** Update File: a.rs\n@@\n-x\n+y\n*** End Patch",
        );
        let c = content(&r, false);
        assert_eq!(c.changed, (1, 1));
        let Block::Diff(lines) = &c.blocks[0] else {
            panic!("{c:?}");
        };
        assert_eq!(lines[0], ('@', "Update File: a.rs".into()));
        let r = row(
            "tool_call",
            "MultiEdit",
            r#"{"edits":[{"old_string":"a","new_string":"b"},{"old_string":"c","new_string":""}]}"#,
        );
        assert_eq!(content(&r, false).changed, (1, 2));
    }

    #[test]
    fn folded_entries_count_what_they_hide() {
        let long = "line\n".repeat(30);
        let r = row("tool_result", "Bash", &long);
        assert_eq!(content(&r, false).hidden, 22);
        assert_eq!(content(&r, true).hidden, 0);
        // A read's result is one line until it is opened; a reply is never cut.
        let r = row("tool_result", "Read", &long);
        assert_eq!(content(&r, false).blocks, []);
        assert_eq!(content(&r, false).hidden, 29, "its first line shows");
        assert_eq!(content(&row("assistant_text", "", &long), false).hidden, 0);
        let r = row("thinking", "", &"é".repeat(2000));
        assert_eq!(content(&r, false).hidden, 1, "one long line is cut too");
        assert_eq!(content(&r, true).hidden, 0);
    }

    #[test]
    fn a_search_shows_what_it_looks_for() {
        let r = row(
            "tool_call",
            "Grep",
            r#"{"pattern":"def export","path":"/w/src"}"#,
        );
        assert_eq!(sought(&r).as_deref(), Some("def export"));
        assert_eq!(
            sought(&row("tool_call", "Read", r#"{"file_path":"/w/a"}"#)),
            None
        );
    }

    #[test]
    fn a_command_shows_what_it_runs() {
        let r = row(
            "tool_call",
            "Bash",
            r#"{"command":"cargo test\necho ok","description":"Run the tests"}"#,
        );
        assert_eq!(
            content(&r, false).blocks,
            [Block::Code("cargo test\necho ok".into())]
        );
        assert_eq!(purpose(&r).as_deref(), Some("Run the tests"));
        let r = row("tool_call", "shell", r#"{"command":["ls","-la"]}"#);
        assert_eq!(content(&r, false).blocks, [Block::Code("ls -la".into())]);
        let r = row("tool_result", "Bash", "\u{1b}[1;32mok\u{1b}[0m\r\n");
        assert_eq!(content(&r, false).blocks, [Block::Code("ok".into())]);
    }
}
