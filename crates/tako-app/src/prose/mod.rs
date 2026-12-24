//! Markdown for reading: what tasks, results and handoffs say, with task lists, alerts, tables,
//! diffs, and pills for the words that matter (PASS, P1, SHOP-42, @nova, +31 −6).
//!
//! The model is pure and tested without a window; [`view`] draws it. Watch mode reads its own
//! blocks (`watch::text`), with pictures and code to copy, from the same words.

mod view;

use std::ops::Range;

use pulldown_cmark::{BlockQuoteKind, CodeBlockKind, Event, Options, Parser, Tag, TagEnd};

pub(crate) use view::{Ink, box_head, boxed, diff, line, mono, prose, table, tick, words_in};

/// The most lines of one code block that are drawn.
const CODE_LINES: usize = 200;

/// How a stretch of words is set.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools)] // Each is one independent text style.
pub(crate) struct Style {
    /// `**bold**`.
    pub(crate) bold: bool,
    /// `*italic*`.
    pub(crate) italic: bool,
    /// `~~gone~~`.
    pub(crate) strike: bool,
    /// `` `code` ``.
    pub(crate) code: bool,
    /// A link's text.
    pub(crate) link: bool,
}

/// What a word stands for, which gives it a pill or a colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Badge {
    /// PASS, PASSED, DONE, OK.
    Good,
    /// FAIL, FAILED, ERROR, BREAKING, BLOCKED.
    Bad,
    /// WARN, WARNING.
    Warn,
    /// TODO, WIP.
    Todo,
    /// SKIP, SKIPPED.
    Quiet,
    /// P0 to P4.
    Priority(u8),
    /// A task's key.
    Task,
    /// An agent, by handle or code name.
    Agent,
    /// `+31`.
    Added,
    /// `−6`.
    Removed,
}

/// Words with their styled stretches and badges, each in order and without overlap.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Words {
    /// The words, as they are copied.
    pub(crate) text: String,
    /// The styled stretches.
    pub(crate) styles: Vec<(Range<usize>, Style)>,
    /// The words that stand for something.
    pub(crate) badges: Vec<(Range<usize>, Badge)>,
}

impl Words {
    /// Adds `text` in `style`.
    pub(crate) fn push(&mut self, text: &str, style: Style) {
        let start = self.text.len();
        self.text.push_str(text);
        if style != Style::default() && !text.is_empty() {
            self.styles.push((start..self.text.len(), style));
        }
    }

    /// Cuts white space off the end.
    pub(crate) fn trim(&mut self) {
        let len = self.text.trim_end().len();
        self.text.truncate(len);
        self.styles.retain(|(r, _)| r.start < len);
        for (r, _) in &mut self.styles {
            r.end = r.end.min(len);
        }
    }

    /// Finds the badges, outside code and links.
    #[must_use]
    pub(crate) fn mark(mut self) -> Self {
        let plain = |at: &Range<usize>| {
            !self
                .styles
                .iter()
                .any(|(r, s)| (s.code || s.link) && r.start < at.end && at.start < r.end)
        };
        self.badges = tokens(&self.text)
            .filter_map(|r| badge(&self.text[r.clone()]).map(|b| (r, b)))
            .filter(|(r, _)| plain(r))
            .collect();
        self
    }
}

/// The words of `text`, without the punctuation around them.
fn tokens(text: &str) -> impl Iterator<Item = Range<usize>> + '_ {
    text.split_whitespace().filter_map(move |w| {
        let start = w.as_ptr() as usize - text.as_ptr() as usize;
        let inner = w.trim_start_matches(['(', '[', '"', '“', '\'']);
        let start = start + (w.len() - inner.len());
        let inner =
            inner.trim_end_matches([',', '.', ':', ';', '!', '?', ')', ']', '"', '”', '\'']);
        (!inner.is_empty()).then(|| start..start + inner.len())
    })
}

/// What `word` stands for.
fn badge(word: &str) -> Option<Badge> {
    match word {
        "PASS" | "PASSED" | "DONE" | "OK" => return Some(Badge::Good),
        "FAIL" | "FAILED" | "ERROR" | "BREAKING" | "BLOCKED" => return Some(Badge::Bad),
        "WARN" | "WARNING" => return Some(Badge::Warn),
        "TODO" | "WIP" => return Some(Badge::Todo),
        "SKIP" | "SKIPPED" => return Some(Badge::Quiet),
        _ => {}
    }
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    if let Some(n) = word.strip_prefix('P')
        && let [n @ b'0'..=b'4'] = n.as_bytes()
    {
        return Some(Badge::Priority(n - b'0'));
    }
    if let Some(n) = word.strip_prefix('+') {
        return digits(n).then_some(Badge::Added);
    }
    if let Some(n) = word.strip_prefix(['-', '−']) {
        return digits(n).then_some(Badge::Removed);
    }
    if let Some(name) = word.strip_prefix('@') {
        let ok = name.len() > 1
            && name.starts_with(|c: char| c.is_ascii_alphabetic())
            && name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'));
        return ok.then_some(Badge::Agent);
    }
    let (prefix, n) = word.split_once('-')?;
    let key = (2..=10).contains(&prefix.len())
        && prefix.starts_with(|c: char| c.is_ascii_uppercase())
        && prefix
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
        && digits(n)
        // Standards look the same.
        && !matches!(prefix, "UTF" | "ISO" | "RFC" | "SHA" | "ES" | "CVE" | "UTC" | "GMT" | "HTTP");
    key.then_some(Badge::Task)
}

/// What starts a list item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Bullet {
    /// `-`.
    Dot,
    /// `1.`.
    Number(u64),
    /// `- [x]`.
    Tick(bool),
    /// Another paragraph of the item above.
    More,
}

/// GitHub's alerts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Alert {
    /// `[!NOTE]`.
    Note,
    /// `[!TIP]`.
    Tip,
    /// `[!IMPORTANT]`.
    Important,
    /// `[!WARNING]`.
    Warning,
    /// `[!CAUTION]`.
    Caution,
}

/// One piece of a text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Piece {
    /// A paragraph.
    Text(Words),
    /// A heading and its level, 1 to 6.
    Heading(u8, Words),
    /// A list item and its depth from 0.
    Item(usize, Bullet, Words),
    /// A quote.
    Quote(Vec<Piece>),
    /// An alert.
    Alert(Alert, Vec<Piece>),
    /// Code with its language, as written.
    Code(String, String),
    /// A diff: `+`, `-`, a space, or `@` for a heading, and the line.
    Diff(Vec<(char, String)>),
    /// A table: its heading cells, then its rows.
    Table(Vec<Words>, Vec<Vec<Words>>),
    /// A line across.
    Rule,
}

/// Reads `text`.
#[must_use]
pub(crate) fn read(text: &str) -> Vec<Piece> {
    let mut b = Builder {
        out: vec![Vec::new()],
        ..Builder::default()
    };
    for event in Parser::new_ext(
        text,
        Options::ENABLE_TABLES
            | Options::ENABLE_STRIKETHROUGH
            | Options::ENABLE_TASKLISTS
            | Options::ENABLE_GFM,
    ) {
        b.event(event);
    }
    b.flush();
    b.out.into_iter().flatten().collect()
}

/// Reads one line: its styles and badges, without blocks.
#[must_use]
pub(crate) fn read_line(text: &str) -> Words {
    match read(text).into_iter().next() {
        Some(Piece::Text(w) | Piece::Heading(_, w) | Piece::Item(_, _, w))
            if !text.trim().contains('\n') =>
        {
            w
        }
        _ => Words {
            text: text.trim().replace('\n', " "),
            ..Words::default()
        }
        .mark(),
    }
}

/// How many words `text` has.
#[must_use]
pub(crate) fn count(text: &str) -> usize {
    text.split_whitespace().count()
}

#[derive(Default)]
struct Builder {
    /// The pieces so far, one list for each open quote.
    out: Vec<Vec<Piece>>,
    alerts: Vec<Option<Alert>>,
    words: Words,
    style: Style,
    heading: Option<u8>,
    /// The open lists' next numbers; none for bullets.
    lists: Vec<Option<u64>>,
    /// The bullet of the item whose first words are still to come.
    bullet: Option<Bullet>,
    code: Option<(String, String)>,
    head: Vec<Words>,
    rows: Vec<Vec<Words>>,
    in_table: bool,
    in_head: bool,
}

impl Builder {
    fn add(&mut self, piece: Piece) {
        if let Some(list) = self.out.last_mut() {
            list.push(piece);
        }
    }

    fn event(&mut self, e: Event<'_>) {
        match e {
            Event::Start(tag) => self.start(tag),
            Event::End(tag) => self.end(tag),
            Event::Text(t) => match &mut self.code {
                Some((_, c)) => c.push_str(&t),
                None => self.words.push(&t, self.style),
            },
            Event::Code(t) => {
                let style = Style {
                    code: true,
                    ..self.style
                };
                self.words.push(&t, style);
            }
            Event::Html(t) | Event::InlineHtml(t) => self.words.push(&t, self.style),
            // Agents write one thing per line and mean it.
            Event::SoftBreak | Event::HardBreak => self.words.push("\n", self.style),
            Event::Rule => {
                self.flush();
                self.add(Piece::Rule);
            }
            Event::TaskListMarker(done) => self.bullet = Some(Bullet::Tick(done)),
            Event::FootnoteReference(_) | Event::InlineMath(_) | Event::DisplayMath(_) => {}
        }
    }

    fn start(&mut self, tag: Tag<'_>) {
        match tag {
            Tag::Heading { level, .. } => {
                self.flush();
                self.heading = Some(level as u8);
            }
            Tag::BlockQuote(kind) => {
                self.flush();
                self.out.push(Vec::new());
                self.alerts.push(kind.map(|k| match k {
                    BlockQuoteKind::Note => Alert::Note,
                    BlockQuoteKind::Tip => Alert::Tip,
                    BlockQuoteKind::Important => Alert::Important,
                    BlockQuoteKind::Warning => Alert::Warning,
                    BlockQuoteKind::Caution => Alert::Caution,
                }));
            }
            Tag::CodeBlock(kind) => {
                self.flush();
                let lang = match kind {
                    CodeBlockKind::Fenced(l) => l.trim().to_owned(),
                    CodeBlockKind::Indented => String::new(),
                };
                self.code = Some((lang, String::new()));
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
                        Bullet::Number(*n - 1)
                    }
                    _ => Bullet::Dot,
                });
            }
            Tag::Table(_) => {
                self.flush();
                self.in_table = true;
            }
            Tag::TableHead => self.in_head = true,
            Tag::TableRow => self.rows.push(Vec::new()),
            Tag::Strong => self.style.bold = true,
            Tag::Emphasis => self.style.italic = true,
            Tag::Strikethrough => self.style.strike = true,
            Tag::Link { .. } => self.style.link = true,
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
                let inside = if self.out.len() > 1 {
                    self.out.pop().unwrap_or_default()
                } else {
                    Vec::new()
                };
                let kind = self.alerts.pop().flatten();
                self.add(match kind {
                    Some(kind) => Piece::Alert(kind, inside),
                    None => Piece::Quote(inside),
                });
            }
            TagEnd::CodeBlock => {
                if let Some((lang, code)) = self.code.take() {
                    self.add(code_piece(&lang, &code));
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
            TagEnd::TableHead => self.in_head = false,
            TagEnd::TableCell => {
                let cell = std::mem::take(&mut self.words).mark();
                if self.in_head {
                    self.head.push(cell);
                } else if let Some(row) = self.rows.last_mut() {
                    row.push(cell);
                }
            }
            TagEnd::Table => {
                self.in_table = false;
                let (head, rows) = (
                    std::mem::take(&mut self.head),
                    std::mem::take(&mut self.rows),
                );
                self.add(Piece::Table(head, rows));
            }
            TagEnd::Strong => self.style.bold = false,
            TagEnd::Emphasis => self.style.italic = false,
            TagEnd::Strikethrough => self.style.strike = false,
            TagEnd::Link => self.style.link = false,
            TagEnd::Paragraph | TagEnd::HtmlBlock => self.flush(),
            _ => {}
        }
    }

    /// Ends the words so far as a piece of what they are in.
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
        let piece = if let Some(level) = self.heading {
            Piece::Heading(level, words)
        } else if !self.lists.is_empty() {
            let bullet = self.bullet.take().unwrap_or(Bullet::More);
            Piece::Item(self.lists.len() - 1, bullet, words)
        } else {
            Piece::Text(words)
        };
        self.add(piece);
    }
}

fn code_piece(lang: &str, code: &str) -> Piece {
    let lines = || code.trim_end().lines().take(CODE_LINES);
    if lang.split_whitespace().next() == Some("diff") {
        return Piece::Diff(
            lines()
                .map(|l| {
                    if l.starts_with("@@") || l.starts_with("+++") || l.starts_with("---") {
                        return ('@', l.to_owned());
                    }
                    let mut chars = l.chars();
                    match chars.next() {
                        Some(s @ ('+' | '-' | ' ')) => (s, chars.as_str().to_owned()),
                        _ => (' ', l.to_owned()),
                    }
                })
                .collect(),
        );
    }
    let text: Vec<String> = lines().map(|l| l.replace('\t', "    ")).collect();
    Piece::Code(lang.to_owned(), text.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn badges(text: &str) -> Vec<(String, Badge)> {
        let w = read_line(text);
        w.badges
            .iter()
            .map(|(r, b)| (w.text[r.clone()].to_owned(), *b))
            .collect()
    }

    #[test]
    fn words_that_matter_are_badges_and_copy_as_written() {
        let own = |w: &str, b| (w.to_owned(), b);
        assert_eq!(
            badges("PASS: 46 of 48, (FAILED) 2. SHOP-42 is P1 for @nova, +31 −6"),
            [
                own("PASS", Badge::Good),
                own("FAILED", Badge::Bad),
                own("SHOP-42", Badge::Task),
                own("P1", Badge::Priority(1)),
                own("@nova", Badge::Agent),
                own("+31", Badge::Added),
                own("−6", Badge::Removed),
            ]
        );
        assert_eq!(read_line("**PASS** ok").text, "PASS ok");
        for plain in [
            "pass",
            "UTF-8",
            "`SHOP-42`",
            "P9",
            "a+1",
            "x@y.z",
            "Todo",
            "- 5",
        ] {
            assert!(badges(plain).is_empty(), "{plain}");
        }
    }

    #[test]
    fn reads_every_kind_of_piece() {
        let text = "# Plan\n\nTwo **bold** steps.\n\n- [x] one\n- [ ] two\n  1. inner\n\n\
                    > [!WARNING]\n> Careful\n\n> said\n\n| a | b |\n|---|---|\n| 1 | PASS |\n\n\
                    ```diff\n@@ x\n-old\n+new\n```\n\n```rust\nfn a() {}\n```\n\n---\n";
        let got = read(text);
        assert!(matches!(&got[0], Piece::Heading(1, w) if w.text == "Plan"));
        assert!(matches!(&got[1], Piece::Text(w) if w.styles[0].1.bold));
        assert!(matches!(&got[2], Piece::Item(0, Bullet::Tick(true), _)));
        assert!(matches!(&got[3], Piece::Item(0, Bullet::Tick(false), _)));
        assert!(matches!(&got[4], Piece::Item(1, Bullet::Number(1), _)));
        let Piece::Alert(Alert::Warning, inside) = &got[5] else {
            panic!("{:?}", got[5]);
        };
        assert!(matches!(&inside[0], Piece::Text(w) if w.text == "Careful"));
        assert!(matches!(&got[6], Piece::Quote(q) if q.len() == 1));
        let Piece::Table(head, rows) = &got[7] else {
            panic!("{:?}", got[7]);
        };
        assert_eq!((head.len(), rows.len()), (2, 1));
        assert_eq!(rows[0][1].badges.len(), 1);
        let Piece::Diff(lines) = &got[8] else {
            panic!("{:?}", got[8]);
        };
        let signs: String = lines.iter().map(|(s, _)| *s).collect();
        assert_eq!(signs, "@-+");
        assert!(matches!(&got[9], Piece::Code(l, c) if l == "rust" && c == "fn a() {}"));
        assert_eq!(got[10], Piece::Rule);
        assert_eq!(got.len(), 11);
    }

    #[test]
    fn odd_text_never_panics() {
        for text in [
            "",
            "\n",
            "> ",
            "> [!NOTE]",
            "|a|\n|-|",
            "- ",
            "```",
            "é@ü −é +",
            "[x",
        ] {
            let _ = read(text);
            let _ = read_line(text);
        }
    }
}
