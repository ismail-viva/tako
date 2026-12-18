//! The terminal pane's model (step 7.6): a session's screen, kept from attach's snapshot and
//! the damage stream, with selection, search, links, colours and key encoding. No drawing.

use gpui::{Hsla, Keystroke, Rgba};
use tako_pty::{Color, Cursor, Line, Screen, Style, Update};

use crate::theme::Terminal as Palette;

/// alacritty's cell flags, as the snapshot keeps them.
pub(crate) mod flags {
    /// Swap foreground and background.
    pub(crate) const INVERSE: u16 = 1;
    /// Bold.
    pub(crate) const BOLD: u16 = 2;
    /// Italic.
    pub(crate) const ITALIC: u16 = 4;
    /// Underline.
    pub(crate) const UNDERLINE: u16 = 8;
    /// A double-width character (its spacer cell is left out of the text).
    pub(crate) const WIDE: u16 = 32;
    /// Faint.
    pub(crate) const DIM: u16 = 128;
    /// Hidden.
    pub(crate) const HIDDEN: u16 = 256;
    /// Struck through.
    pub(crate) const STRIKE: u16 = 512;
}

/// A session's terminal as the pane shows it: scrollback above the visible lines.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Term {
    /// Columns.
    pub(crate) cols: u16,
    /// Visible lines.
    pub(crate) rows: u16,
    /// The cursor, on a visible line.
    pub(crate) cursor: Cursor,
    /// The program's title.
    pub(crate) title: Option<String>,
    /// Pastes go in brackets.
    pub(crate) bracketed_paste: bool,
    /// The alternate screen is up (vim, htop): it has no scrollback.
    pub(crate) alt_screen: bool,
    /// Lines that scrolled off, oldest first.
    pub(crate) scrollback: Vec<Line>,
    /// The visible lines, top first.
    pub(crate) lines: Vec<Line>,
}

impl Term {
    /// The terminal from attach's screen.
    #[must_use]
    pub(crate) fn new(s: Screen) -> Self {
        let mut t = Self {
            cols: s.cols,
            rows: s.rows,
            cursor: s.cursor,
            title: s.title,
            bracketed_paste: s.bracketed_paste,
            alt_screen: s.alt_screen,
            scrollback: s.scrollback,
            lines: s.lines,
        };
        t.lines.resize(usize::from(t.rows), Line::default());
        t
    }

    /// Applies one damage update.
    pub(crate) fn apply(&mut self, u: &Update) {
        self.cols = u.cols;
        self.rows = u.rows;
        if u.full {
            self.lines.clear();
        }
        self.lines.resize(usize::from(u.rows), Line::default());
        for (row, line) in &u.lines {
            if let Some(slot) = self.lines.get_mut(usize::from(*row)) {
                slot.clone_from(line);
            }
        }
        self.cursor = u.cursor;
    }

    /// Takes the scrollback (and the flags the stream doesn't carry) from a fresh screen.
    pub(crate) fn refresh(&mut self, s: Screen) {
        self.scrollback = s.scrollback;
        self.alt_screen = s.alt_screen;
        self.bracketed_paste = s.bracketed_paste;
        self.title = s.title;
    }

    /// Scrollback and visible lines together.
    #[must_use]
    pub(crate) fn total(&self) -> usize {
        self.scrollback.len() + self.lines.len()
    }

    /// Line `i` of [`Term::total`], scrollback first.
    #[must_use]
    pub(crate) fn row(&self, i: usize) -> Option<&Line> {
        match i.checked_sub(self.scrollback.len()) {
            None => self.scrollback.get(i),
            Some(v) => self.lines.get(v),
        }
    }

    /// The first line shown when scrolled `back` lines up from the bottom.
    #[must_use]
    pub(crate) fn top(&self, back: usize) -> usize {
        self.scrollback.len().saturating_sub(back)
    }
}

/// One run of a line that shares a style, at its column.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Seg {
    /// The first column.
    pub(crate) col: usize,
    /// Its characters.
    pub(crate) text: String,
    /// Its style.
    pub(crate) style: Style,
}

impl Seg {
    /// Columns each character takes.
    #[must_use]
    pub(crate) fn width(&self) -> usize {
        if self.style.flags & flags::WIDE == 0 {
            1
        } else {
            2
        }
    }

    /// Columns it covers.
    #[must_use]
    pub(crate) fn cols(&self) -> usize {
        self.text.chars().count() * self.width()
    }
}

/// A line's runs with their columns (a wide character takes two).
#[must_use]
pub(crate) fn segments(line: &Line) -> Vec<Seg> {
    let mut col = 0;
    line.spans
        .iter()
        .map(|s| {
            let seg = Seg {
                col,
                text: s.text.clone(),
                style: s.style,
            };
            col += seg.cols();
            seg
        })
        .collect()
}

/// A line's characters with the column each starts at.
#[must_use]
pub(crate) fn columns(line: &Line) -> Vec<(usize, char)> {
    let mut out = Vec::new();
    for seg in segments(line) {
        let w = seg.width();
        out.extend(
            seg.text
                .chars()
                .enumerate()
                .map(|(i, c)| (seg.col + i * w, c)),
        );
    }
    out
}

/// The last `n` lines that hold text (scrollback above the screen), oldest first, trimmed at
/// the end: a session card's mini preview.
#[must_use]
pub(crate) fn preview(term: &Term, n: usize) -> Vec<String> {
    let mut out: Vec<String> = term
        .scrollback
        .iter()
        .chain(term.lines.iter())
        .rev()
        .map(|l| {
            l.spans
                .iter()
                .map(|s| s.text.as_str())
                .collect::<String>()
                .trim_end()
                .to_owned()
        })
        .filter(|s| !s.is_empty())
        .take(n)
        .collect();
    out.reverse();
    out
}

/// A place in the terminal: a line of [`Term::total`] and a column.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub(crate) struct Pos {
    /// The line.
    pub(crate) row: usize,
    /// The column.
    pub(crate) col: usize,
}

/// A mouse selection, from where the press was to where the pointer is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Selection {
    /// Where it started.
    pub(crate) anchor: Pos,
    /// Where it ends now.
    pub(crate) head: Pos,
}

impl Selection {
    /// Start and end, in order (both included).
    #[must_use]
    pub(crate) fn range(&self) -> (Pos, Pos) {
        if self.anchor <= self.head {
            (self.anchor, self.head)
        } else {
            (self.head, self.anchor)
        }
    }

    /// The selected text: lines joined with newlines, trailing blanks dropped.
    #[must_use]
    pub(crate) fn text(&self, term: &Term) -> String {
        let (a, b) = self.range();
        let mut out = Vec::new();
        for row in a.row..=b.row {
            let Some(line) = term.row(row) else { break };
            let s: String = columns(line)
                .into_iter()
                .filter(|(c, _)| (row != a.row || *c >= a.col) && (row != b.row || *c <= b.col))
                .map(|(_, ch)| ch)
                .collect();
            out.push(s.trim_end().to_owned());
        }
        out.join("\n")
    }

    /// The word around `at`: a run of characters that aren't blanks or brackets, quotes and
    /// separators (a double click). None on a blank.
    #[must_use]
    pub(crate) fn word(term: &Term, at: Pos) -> Option<Self> {
        let cols = columns(term.row(at.row)?);
        let i = cols.iter().rposition(|(c, _)| *c <= at.col)?;
        let in_word = |ch: char| !ch.is_whitespace() && !"()[]{}<>'\"`,;|".contains(ch);
        if !in_word(cols[i].1) {
            return None;
        }
        let mut a = i;
        while a > 0 && in_word(cols[a - 1].1) {
            a -= 1;
        }
        let mut b = i;
        while b + 1 < cols.len() && in_word(cols[b + 1].1) {
            b += 1;
        }
        Some(Self {
            anchor: Pos {
                row: at.row,
                col: cols[a].0,
            },
            head: Pos {
                row: at.row,
                col: cols[b].0,
            },
        })
    }

    /// The whole line at `at` (a triple click).
    #[must_use]
    pub(crate) fn line(term: &Term, at: Pos) -> Option<Self> {
        let cols = columns(term.row(at.row)?);
        let end = cols
            .iter()
            .rev()
            .find(|(_, ch)| !ch.is_whitespace())
            .map(|(c, _)| *c)?;
        Some(Self {
            anchor: Pos {
                row: at.row,
                col: 0,
            },
            head: Pos {
                row: at.row,
                col: end,
            },
        })
    }

    /// Everything, scrollback included (Select All).
    #[must_use]
    pub(crate) fn all(term: &Term) -> Option<Self> {
        let last = (0..term.total()).rev().find(|&r| {
            term.row(r)
                .is_some_and(|l| columns(l).iter().any(|(_, ch)| !ch.is_whitespace()))
        })?;
        Some(Self {
            anchor: Pos::default(),
            head: Pos {
                row: last,
                col: usize::from(u16::MAX),
            },
        })
    }
}

/// A search hit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Hit {
    /// Where it starts.
    pub(crate) at: Pos,
    /// Columns it covers.
    pub(crate) cols: usize,
}

/// Every place `query` appears (ignoring case), top to bottom.
#[must_use]
pub(crate) fn search(term: &Term, query: &str) -> Vec<Hit> {
    let q: Vec<char> = query.chars().flat_map(char::to_lowercase).collect();
    if q.is_empty() {
        return Vec::new();
    }
    let mut hits = Vec::new();
    for row in 0..term.total() {
        let Some(line) = term.row(row) else { continue };
        let cells = columns(line);
        let lower: Vec<char> = cells
            .iter()
            .map(|(_, c)| c.to_lowercase().next().unwrap_or(*c))
            .collect();
        let mut i = 0;
        while i + q.len() <= lower.len() {
            if lower[i..i + q.len()] == q[..] {
                let start = cells[i].0;
                let last = cells[i + q.len() - 1].0;
                hits.push(Hit {
                    at: Pos { row, col: start },
                    cols: last + 1 - start,
                });
                i += q.len();
            } else {
                i += 1;
            }
        }
    }
    hits
}

/// A web address on a line: its columns (end not included) and the address.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Link {
    /// The first column.
    pub(crate) start: usize,
    /// The column after it.
    pub(crate) end: usize,
    /// The address.
    pub(crate) url: String,
}

/// The http and https addresses on a line.
#[must_use]
pub(crate) fn links(line: &Line) -> Vec<Link> {
    let cells = columns(line);
    let text: String = cells.iter().map(|(_, c)| *c).collect();
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let rest: String = chars[i..].iter().take(8).collect();
        if !(rest.starts_with("https://") || rest.starts_with("http://")) {
            i += 1;
            continue;
        }
        let mut end = i;
        while end < chars.len() && !chars[end].is_whitespace() && !"<>\"'`".contains(chars[end]) {
            end += 1;
        }
        while end > i && ".,;:!?)]}".contains(chars[end - 1]) {
            end -= 1;
        }
        let url: String = chars[i..end].iter().collect();
        if url.len() > "https://".len() {
            out.push(Link {
                start: cells[i].0,
                end: cells[end - 1].0 + 1,
                url,
            });
        }
        i = end.max(i + 1);
    }
    out
}

/// The address under column `col` of `line`, if any.
#[must_use]
pub(crate) fn link_at(line: &Line, col: usize) -> Option<String> {
    links(line)
        .into_iter()
        .find(|l| (l.start..l.end).contains(&col))
        .map(|l| l.url)
}

/// What a key sends to the program, or `None` for keys the terminal doesn't send (⌘ keys).
/// Arrows use the normal (CSI) form: the screen doesn't say when the program asked for the
/// application form, and full-screen programs take both.
#[must_use]
pub(crate) fn encode(ks: &Keystroke) -> Option<String> {
    let m = &ks.modifiers;
    if m.platform {
        return None;
    }
    let named = match ks.key.as_str() {
        "enter" => Some("\r"),
        "backspace" if m.control => Some("\x08"),
        "backspace" => Some("\x7f"),
        "tab" if m.shift => Some("\x1b[Z"),
        "tab" => Some("\t"),
        "escape" => Some("\x1b"),
        "space" if m.control => Some("\0"),
        "up" => Some("\x1b[A"),
        "down" => Some("\x1b[B"),
        "right" => Some("\x1b[C"),
        "left" => Some("\x1b[D"),
        "home" => Some("\x1b[H"),
        "end" => Some("\x1b[F"),
        "pageup" => Some("\x1b[5~"),
        "pagedown" => Some("\x1b[6~"),
        "delete" => Some("\x1b[3~"),
        "insert" => Some("\x1b[2~"),
        _ => None,
    };
    if let Some(s) = named {
        let mut out = String::new();
        if m.alt && !s.starts_with('\x1b') {
            out.push('\x1b');
        }
        out.push_str(s);
        return Some(out);
    }
    // Ctrl plus a letter or one of @[\]^_ sends its C0 control code.
    if m.control && !m.alt {
        let mut chars = ks.key.chars();
        if let (Some(ch), None) = (chars.next(), chars.next()) {
            let upper = ch.to_ascii_uppercase();
            if ('@'..='_').contains(&upper) {
                return char::from_u32(u32::from(upper) & 0x1f).map(String::from);
            }
        }
        return None;
    }
    let text = match &ks.key_char {
        Some(t) => t.clone(),
        None if ks.key == "space" => " ".to_owned(),
        None => return None,
    };
    Some(if m.alt { format!("\x1b{text}") } else { text })
}

/// Whether a key is plain text the platform's input method should deliver (letters, digits,
/// space and symbols, with or without shift).
#[must_use]
pub(crate) fn is_text(ks: &Keystroke) -> bool {
    let m = &ks.modifiers;
    !(m.control || m.alt || m.platform || m.function)
        && ks
            .key_char
            .as_deref()
            .is_some_and(|c| !c.is_empty() && !c.chars().any(char::is_control))
}

fn rgb(r: u8, g: u8, b: u8) -> Hsla {
    Rgba {
        r: f32::from(r) / 255.0,
        g: f32::from(g) / 255.0,
        b: f32::from(b) / 255.0,
        a: 1.0,
    }
    .into()
}

fn faded(c: Rgba) -> Hsla {
    let mut h: Hsla = c.into();
    h.a *= 0.66;
    h
}

/// A cell colour in the theme's terminal palette. `None` is the default background (not
/// painted).
#[must_use]
pub(crate) fn color(c: Color, p: &Palette) -> Option<Hsla> {
    match c {
        Color::Named(n) => match n {
            0..=15 => Some(p.ansi[usize::from(n)].into()),
            257 => None,
            258 => Some(p.cursor.into()),
            259..=266 => Some(faded(p.ansi[usize::from(n - 259)])),
            268 => Some(faded(p.foreground)),
            _ => Some(p.foreground.into()),
        },
        Color::Indexed(i) => Some(match i {
            0..=15 => p.ansi[usize::from(i)].into(),
            16..=231 => {
                let cube = i - 16;
                let level = |v: u8| if v == 0 { 0 } else { 55 + v * 40 };
                rgb(level(cube / 36), level((cube / 6) % 6), level(cube % 6))
            }
            _ => {
                let g = 8 + (i - 232) * 10;
                rgb(g, g, g)
            }
        }),
        Color::Rgb(r, g, b) => Some(rgb(r, g, b)),
    }
}

/// A cell's text and background colours after inverse, dim and hidden.
#[must_use]
pub(crate) fn colors(style: &Style, p: &Palette) -> (Hsla, Option<Hsla>) {
    let default_bg: Hsla = p.background.into();
    let mut fg = color(style.fg, p).unwrap_or(default_bg);
    let mut bg = color(style.bg, p);
    if style.flags & flags::INVERSE != 0 {
        let old = fg;
        fg = bg.unwrap_or(default_bg);
        bg = Some(old);
    }
    if style.flags & flags::DIM != 0 {
        fg.a *= 0.66;
    }
    if style.flags & flags::HIDDEN != 0 {
        fg = bg.unwrap_or(default_bg);
    }
    (fg, bg)
}

#[cfg(test)]
pub(crate) mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use gpui::Modifiers;
    use tako_pty::Span;

    use super::*;

    pub(crate) fn plain() -> Style {
        Style {
            fg: Color::Named(256),
            bg: Color::Named(257),
            flags: 0,
        }
    }

    pub(crate) fn line(text: &str) -> Line {
        Line {
            spans: vec![Span {
                text: text.to_owned(),
                style: plain(),
            }],
        }
    }

    pub(crate) fn screen(lines: &[&str], scrollback: &[&str]) -> Screen {
        Screen {
            cols: 40,
            rows: 4,
            cursor: Cursor {
                line: 0,
                col: 0,
                visible: true,
            },
            title: None,
            bracketed_paste: false,
            alt_screen: false,
            scrollback: scrollback.iter().map(|t| line(t)).collect(),
            lines: lines.iter().map(|t| line(t)).collect(),
        }
    }

    fn key(s: &'static str) -> Keystroke {
        Keystroke::parse(s).unwrap()
    }

    #[test]
    fn updates_change_only_their_lines_and_full_ones_clear_the_rest() {
        let mut t = Term::new(screen(&["a", "b"], &["old"]));
        assert_eq!(t.lines.len(), 4, "short screens are padded to their rows");
        let cursor = Cursor {
            line: 1,
            col: 3,
            visible: true,
        };
        t.apply(&Update {
            cols: 40,
            rows: 4,
            cursor,
            full: false,
            lines: vec![(1, line("B!"))],
        });
        let texts: Vec<String> = t.lines.iter().map(Line::text).collect();
        assert_eq!(texts, ["a", "B!", "", ""]);
        assert_eq!(t.cursor, cursor);
        t.apply(&Update {
            cols: 30,
            rows: 3,
            cursor,
            full: true,
            lines: vec![(2, line("z"))],
        });
        let texts: Vec<String> = t.lines.iter().map(Line::text).collect();
        assert_eq!(texts, ["", "", "z"]);
        assert_eq!((t.cols, t.rows), (30, 3));
        // Scrollback stays until a fresh screen replaces it.
        assert_eq!(t.row(0).map(Line::text).as_deref(), Some("old"));
        assert_eq!(t.row(3).map(Line::text).as_deref(), Some("z"));
        t.refresh(screen(&[], &["one", "two"]));
        assert_eq!(t.total(), 5);
        assert_eq!(t.top(0), 2);
        assert_eq!(t.top(9), 0);
    }

    #[test]
    fn a_preview_takes_the_last_lines_with_text() {
        let t = Term::new(screen(&["$ make test", "ok: 3 passed  ", "", ""], &["old"]));
        assert_eq!(preview(&t, 3), ["old", "$ make test", "ok: 3 passed"]);
        assert_eq!(preview(&t, 1), ["ok: 3 passed"]);
        let empty = Term::new(screen(&["", ""], &[]));
        assert!(preview(&empty, 3).is_empty());
    }

    #[test]
    fn wide_characters_take_two_columns() {
        let wide = Style {
            flags: flags::WIDE,
            ..plain()
        };
        let l = Line {
            spans: vec![
                Span {
                    text: "ab".into(),
                    style: plain(),
                },
                Span {
                    text: "日本".into(),
                    style: wide,
                },
                Span {
                    text: "c".into(),
                    style: plain(),
                },
            ],
        };
        let cols: Vec<usize> = segments(&l).iter().map(|s| s.col).collect();
        assert_eq!(cols, [0, 2, 6]);
        assert_eq!(
            columns(&l),
            [(0, 'a'), (1, 'b'), (2, '日'), (4, '本'), (6, 'c')]
        );
    }

    #[test]
    fn a_selection_copies_across_lines_without_trailing_blanks() {
        let t = Term::new(screen(
            &["hello world   ", "second line", "third"],
            &["above"],
        ));
        let sel = Selection {
            anchor: Pos { row: 2, col: 3 },
            head: Pos { row: 1, col: 6 },
        };
        assert_eq!(sel.text(&t), "world\nseco");
        assert_eq!(sel.range().0, Pos { row: 1, col: 6 });
        // Line 0 is the scrollback.
        let all = Selection {
            anchor: Pos::default(),
            head: Pos { row: 1, col: 99 },
        };
        assert_eq!(all.text(&t), "above\nhello world");
    }

    #[test]
    fn double_and_triple_clicks_pick_a_word_and_a_line() {
        let t = Term::new(screen(&["  cd (~/code/tako) now  ", ""], &["above"]));
        let text = |s: Option<Selection>| s.map(|s| s.text(&t));
        let at = |col| Pos { row: 1, col };
        assert_eq!(
            text(Selection::word(&t, at(9))).as_deref(),
            Some("~/code/tako")
        );
        assert_eq!(text(Selection::word(&t, at(3))).as_deref(), Some("cd"));
        assert_eq!(Selection::word(&t, at(0)), None, "a blank picks nothing");
        assert_eq!(
            text(Selection::line(&t, at(30))).as_deref(),
            Some("  cd (~/code/tako) now")
        );
        assert_eq!(Selection::line(&t, Pos { row: 2, col: 0 }), None);
        assert_eq!(
            text(Selection::all(&t)).as_deref(),
            Some("above\n  cd (~/code/tako) now")
        );
    }

    #[test]
    fn search_finds_every_hit_ignoring_case() {
        let t = Term::new(screen(&["Error: one error", "fine"], &["ERROR before"]));
        let hits = search(&t, "error");
        let at: Vec<(usize, usize, usize)> =
            hits.iter().map(|h| (h.at.row, h.at.col, h.cols)).collect();
        assert_eq!(at, [(0, 0, 5), (1, 0, 5), (1, 11, 5)]);
        assert!(search(&t, "").is_empty());
        assert!(search(&t, "nope").is_empty());
    }

    #[test]
    fn links_are_found_and_trailing_punctuation_is_left_out() {
        let l = line("see https://example.com/a?b=1, or (http://x.io/y).");
        let found = links(&l);
        let urls: Vec<&str> = found.iter().map(|l| l.url.as_str()).collect();
        assert_eq!(urls, ["https://example.com/a?b=1", "http://x.io/y"]);
        assert_eq!((found[0].start, found[0].end), (4, 29));
        assert_eq!(
            link_at(&l, 10).as_deref(),
            Some("https://example.com/a?b=1")
        );
        assert_eq!(link_at(&l, 2), None);
        assert!(links(&line("https:// alone")).is_empty());
    }

    #[test]
    fn keys_encode_like_xterm() {
        assert_eq!(encode(&key("enter")).as_deref(), Some("\r"));
        assert_eq!(encode(&key("backspace")).as_deref(), Some("\x7f"));
        assert_eq!(encode(&key("escape")).as_deref(), Some("\x1b"));
        assert_eq!(encode(&key("up")).as_deref(), Some("\x1b[A"));
        assert_eq!(encode(&key("shift-tab")).as_deref(), Some("\x1b[Z"));
        assert_eq!(encode(&key("ctrl-c")).as_deref(), Some("\x03"));
        assert_eq!(encode(&key("ctrl-[")).as_deref(), Some("\x1b"));
        assert_eq!(encode(&key("alt-left")).as_deref(), Some("\x1b[D"));
        assert_eq!(encode(&key("cmd-c")), None);
        let mut a = key("a");
        a.key_char = Some("a".into());
        assert_eq!(encode(&a).as_deref(), Some("a"));
        assert!(is_text(&a));
        a.modifiers = Modifiers {
            alt: true,
            ..Modifiers::default()
        };
        assert_eq!(encode(&a).as_deref(), Some("\x1ba"));
        assert!(!is_text(&a));
        assert!(!is_text(&key("enter")));
    }

    #[test]
    fn colours_come_from_the_theme_and_the_256_table() {
        let p = Palette {
            background: Rgba {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 1.0,
            },
            foreground: Rgba {
                r: 1.0,
                g: 1.0,
                b: 1.0,
                a: 1.0,
            },
            cursor: Rgba {
                r: 1.0,
                g: 0.0,
                b: 0.0,
                a: 1.0,
            },
            ansi: [Rgba {
                r: 0.5,
                g: 0.5,
                b: 0.5,
                a: 1.0,
            }; 16],
        };
        assert_eq!(color(Color::Named(257), &p), None);
        assert_eq!(color(Color::Named(256), &p), Some(p.foreground.into()));
        assert_eq!(color(Color::Indexed(1), &p), Some(p.ansi[1].into()));
        assert_eq!(color(Color::Indexed(16), &p), Some(rgb(0, 0, 0)));
        assert_eq!(color(Color::Indexed(231), &p), Some(rgb(255, 255, 255)));
        assert_eq!(color(Color::Indexed(255), &p), Some(rgb(238, 238, 238)));
        assert_eq!(color(Color::Rgb(1, 2, 3), &p), Some(rgb(1, 2, 3)));
        let inverse = Style {
            flags: flags::INVERSE,
            ..plain()
        };
        let (fg, bg) = colors(&inverse, &p);
        assert_eq!(fg, p.background.into());
        assert_eq!(bg, Some(p.foreground.into()));
    }
}
