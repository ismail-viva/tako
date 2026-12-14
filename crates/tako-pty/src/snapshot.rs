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
}

#[cfg(test)]
mod tests {
    use super::*;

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
