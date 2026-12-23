//! Plain, serializable copies of a terminal screen: what attached clients
//! draw, what the damage stream carries and what `terminal_snapshot.grid_zstd`
//! stores (JSON, zstd-compressed).

use serde::{Deserialize, Serialize};

use crate::PtyError;

/// zstd level for snapshots: fast, and terminal text compresses well.
const ZSTD_LEVEL: i32 = 3;

/// A cell colour. `Named` holds alacritty's `NamedColor` number (0 to 15 are
/// the ANSI colours, 256 is the default foreground, 257 the default
/// background); clients map it through the theme.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Color {
    /// A theme colour by its alacritty number.
    Named(u16),
    /// An entry of the 256-colour table.
    Indexed(u8),
    /// A true colour.
    Rgb(u8, u8, u8),
}

/// How a run of text looks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Style {
    /// Foreground colour.
    pub fg: Color,
    /// Background colour.
    pub bg: Color,
    /// alacritty cell flags (bold, italic, underline, inverse, ...), as bits.
    pub flags: u16,
}

/// A run of cells with one style.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Span {
    /// The text, wide characters once each.
    pub text: String,
    /// Its style.
    pub style: Style,
}

/// One terminal line. Trailing blank default cells are left out.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Line {
    /// Runs of text, left to right.
    pub spans: Vec<Span>,
}

impl Line {
    /// The line's text without styles.
    pub fn text(&self) -> String {
        self.spans.iter().map(|span| span.text.as_str()).collect()
    }
}

/// Where the cursor is, on the visible screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cursor {
    /// Visible line, from 0 at the top.
    pub line: u16,
    /// Column, from 0.
    pub col: u16,
    /// Whether the program shows it.
    pub visible: bool,
}

/// Which mouse events the program asked for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Mouse {
    /// None: the mouse is the terminal's own (selecting, scrolling).
    #[default]
    Off,
    /// Presses, releases and the wheel.
    Click,
    /// Also moves while a button is down.
    Drag,
    /// Also every move.
    Motion,
}

/// What the program asked of the terminal's keys and mouse. A client needs it to send input the
/// way the program reads it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Modes {
    /// The program is on the alternate screen, which has no scrollback.
    pub alt_screen: bool,
    /// Arrows, Home and End use the application form (`ESC O A`).
    pub app_cursor: bool,
    /// The mouse events it wants.
    pub mouse: Mouse,
    /// Mouse reports use the SGR form, which has no size limit.
    pub sgr_mouse: bool,
    /// On the alternate screen, the wheel sends arrow keys when the program takes no mouse.
    pub alternate_scroll: bool,
    /// The kitty keyboard protocol's flags (0 when off).
    pub keyboard: u8,
}

/// A whole screen with its scrollback.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Screen {
    /// Columns.
    pub cols: u16,
    /// Visible lines.
    pub rows: u16,
    /// The cursor.
    pub cursor: Cursor,
    /// The title the program set, if any.
    pub title: Option<String>,
    /// The program asked for bracketed paste.
    pub bracketed_paste: bool,
    /// The program is on the alternate screen (full-screen apps).
    pub alt_screen: bool,
    /// How the program wants keys and the mouse.
    #[serde(default)]
    pub modes: Modes,
    /// Lines that ever went to scrollback (see [`Update::scrolled`]).
    #[serde(default)]
    pub scrolled: u64,
    /// Scrollback, oldest first.
    pub scrollback: Vec<Line>,
    /// The visible lines, top first.
    pub lines: Vec<Line>,
}

impl Screen {
    /// The visible lines as plain text.
    pub fn text(&self) -> Vec<String> {
        self.lines.iter().map(Line::text).collect()
    }

    /// Whether any visible line or scrollback line contains `needle`.
    pub fn contains(&self, needle: &str) -> bool {
        self.scrollback
            .iter()
            .chain(&self.lines)
            .any(|line| line.text().contains(needle))
    }

    /// The screen as JSON compressed with zstd, for `terminal_snapshot.grid_zstd`.
    pub fn to_zstd(&self) -> Result<Vec<u8>, PtyError> {
        let json = serde_json::to_vec(self).map_err(|err| PtyError::Snapshot(err.to_string()))?;
        zstd::encode_all(json.as_slice(), ZSTD_LEVEL)
            .map_err(|err| PtyError::Snapshot(err.to_string()))
    }

    /// Reads a screen written by [`Screen::to_zstd`].
    pub fn from_zstd(bytes: &[u8]) -> Result<Self, PtyError> {
        let json = zstd::decode_all(bytes).map_err(|err| PtyError::Snapshot(err.to_string()))?;
        serde_json::from_slice(&json).map_err(|err| PtyError::Snapshot(err.to_string()))
    }
}

/// What changed on the visible screen since the last update.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Update {
    /// Columns now.
    pub cols: u16,
    /// Visible lines now.
    pub rows: u16,
    /// The cursor now.
    pub cursor: Cursor,
    /// `true` when `lines` holds every visible line (resize, scroll, clear).
    pub full: bool,
    /// Changed lines with their visible line number.
    pub lines: Vec<(u16, Line)>,
    /// How the program wants keys and the mouse now.
    #[serde(default)]
    pub modes: Modes,
    /// Lines that ever went to scrollback. A client that had `n` of them appends the last
    /// `scrolled - n` of [`Self::history`]; when there are fewer, it reads the screen again.
    #[serde(default)]
    pub scrolled: u64,
    /// The newest lines that went to scrollback since the last update, oldest first (at most
    /// [`MAX_HISTORY`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub history: Vec<Line>,
    /// The scrollback was cleared or laid out again (a clear, a resize): what a client holds is
    /// out of date.
    #[serde(default)]
    pub rewritten: bool,
}

/// The most scrollback lines one update carries. An agent at work scrolls a few lines at a time;
/// a flood of output would only be sent twice.
pub const MAX_HISTORY: usize = 200;

impl Update {
    /// Folds `next` (a later update) into this one, so a client that gets the result sees the
    /// same screen as one that got both: a full update replaces everything, else each changed
    /// line keeps its latest version.
    pub fn merge(&mut self, next: &Self) {
        let mut history = std::mem::take(&mut self.history);
        history.extend(next.history.iter().cloned());
        history.drain(..history.len().saturating_sub(MAX_HISTORY));
        let rewritten = self.rewritten || next.rewritten;
        if next.full {
            *self = Self {
                history,
                rewritten,
                ..next.clone()
            };
            return;
        }
        self.history = history;
        self.rewritten = rewritten;
        self.modes = next.modes;
        self.scrolled = next.scrolled;
        self.full |= next.cols != self.cols || next.rows != self.rows;
        self.cols = next.cols;
        self.rows = next.rows;
        self.cursor = next.cursor;
        self.merge_lines(&next.lines);
    }

    fn merge_lines(&mut self, lines: &[(u16, Line)]) {
        for (row, line) in lines {
            match self.lines.iter_mut().find(|(r, _)| r == row) {
                Some(slot) => slot.1 = line.clone(),
                None => self.lines.push((*row, line.clone())),
            }
        }
        self.lines.sort_by_key(|(row, _)| *row);
        let rows = self.rows;
        self.lines.retain(|(row, _)| *row < rows);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text_line(text: &str) -> Line {
        Line {
            spans: vec![Span {
                text: text.to_owned(),
                style: Style {
                    fg: Color::Named(256),
                    bg: Color::Named(257),
                    flags: 0,
                },
            }],
        }
    }

    fn update(full: bool, lines: &[(u16, &str)], col: u16) -> Update {
        Update {
            cols: 80,
            rows: 24,
            cursor: Cursor {
                line: 0,
                col,
                visible: true,
            },
            full,
            lines: lines.iter().map(|(r, t)| (*r, text_line(t))).collect(),
            modes: Modes::default(),
            scrolled: 0,
            history: Vec::new(),
            rewritten: false,
        }
    }

    #[test]
    fn merged_updates_keep_the_newest_history() {
        let with = |full, from: u64, n: u64| Update {
            scrolled: from + n,
            history: (from..from + n)
                .map(|i| text_line(&format!("{i}")))
                .collect(),
            ..update(full, &[], 0)
        };
        let mut a = with(false, 0, 3);
        a.merge(&with(false, 3, 2));
        a.merge(&with(true, 5, 1));
        assert_eq!(a.scrolled, 6);
        let texts: Vec<String> = a.history.iter().map(Line::text).collect();
        assert_eq!(texts, ["0", "1", "2", "3", "4", "5"]);
        a.merge(&with(false, 6, MAX_HISTORY as u64));
        assert_eq!(a.history.len(), MAX_HISTORY);
        assert_eq!(a.history[0].text(), "6", "the oldest go first");
        assert!(!a.rewritten);
        a.merge(&Update {
            rewritten: true,
            ..with(true, 206, 0)
        });
        a.merge(&with(false, 206, 1));
        assert!(a.rewritten, "a later update doesn't hide a clear");
    }

    #[test]
    fn older_screens_and_updates_still_read() {
        let json = r#"{"cols":2,"rows":1,"cursor":{"line":0,"col":0,"visible":true},"title":null,
            "bracketed_paste":false,"alt_screen":false,"scrollback":[],"lines":[]}"#;
        let screen: Screen = serde_json::from_str(json).unwrap();
        assert_eq!((screen.modes, screen.scrolled), (Modes::default(), 0));
    }

    #[test]
    fn merged_updates_keep_each_lines_latest_version() {
        let mut a = update(false, &[(3, "old"), (1, "one")], 1);
        a.merge(&update(false, &[(3, "new"), (5, "five")], 2));
        assert!(!a.full);
        assert_eq!(a.cursor.col, 2);
        let rows: Vec<(u16, String)> = a.lines.iter().map(|(r, l)| (*r, l.text())).collect();
        assert_eq!(
            rows,
            vec![(1, "one".into()), (3, "new".into()), (5, "five".into())]
        );
        // A full update replaces what came before it.
        a.merge(&update(true, &[(0, "all")], 4));
        assert!(a.full);
        assert_eq!(a.lines.len(), 1);
        // A later partial one keeps the result full.
        a.merge(&update(false, &[(2, "two")], 5));
        assert!(a.full);
        assert_eq!(a.lines.len(), 2);
    }

    #[test]
    fn a_screen_round_trips_through_zstd() {
        let style = Style {
            fg: Color::Named(256),
            bg: Color::Rgb(1, 2, 3),
            flags: 1,
        };
        let screen = Screen {
            cols: 80,
            rows: 2,
            cursor: Cursor {
                line: 1,
                col: 3,
                visible: true,
            },
            title: Some("t".into()),
            bracketed_paste: true,
            alt_screen: false,
            modes: Modes {
                mouse: Mouse::Drag,
                keyboard: 5,
                ..Modes::default()
            },
            scrolled: 1,
            scrollback: vec![Line {
                spans: vec![Span {
                    text: "old".into(),
                    style,
                }],
            }],
            lines: vec![Line::default(), Line::default()],
        };
        let bytes = screen.to_zstd().unwrap();
        assert_eq!(Screen::from_zstd(&bytes).unwrap(), screen);
        assert!(screen.contains("old"));
        assert!(Screen::from_zstd(b"nope").is_err());
    }
}
