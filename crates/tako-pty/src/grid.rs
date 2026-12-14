//! The terminal grid: an alacritty_terminal `Term` fed by a VT parser, with
//! scrollback, resize, bracketed paste and damage tracking.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, PoisonError};

use alacritty_terminal::Term;
use alacritty_terminal::event::{Event, EventListener};
use alacritty_terminal::grid::{Dimensions, GridCell, Row};
use alacritty_terminal::index::{Column, Line as GridLine};
use alacritty_terminal::term::cell::{Cell, Flags};
use alacritty_terminal::term::{Config, TermDamage, TermMode};
use alacritty_terminal::vte::ansi::{self, Processor};

use crate::snapshot::{Color, Cursor, Line, Screen, Span, Style, Update};

/// Smallest grid Tako makes, so a bad resize can't produce an empty terminal.
const MIN_COLS: u16 = 2;
const MIN_ROWS: u16 = 1;

/// Scrollback lines kept as full alacritty cells (24 bytes a cell). Older
/// lines move to a compact store of styled text, so 10,000 lines of history
/// fit the 15 MB per idle session budget at any width. Lines in the compact
/// store no longer reflow on resize.
const HOT_HISTORY: usize = 1_000;

/// Grid size handed to alacritty_terminal.
#[derive(Clone, Copy, Debug)]
struct Size {
    cols: usize,
    rows: usize,
}

impl Dimensions for Size {
    fn total_lines(&self) -> usize {
        self.rows
    }

    fn screen_lines(&self) -> usize {
        self.rows
    }

    fn columns(&self) -> usize {
        self.cols
    }
}

impl Size {
    fn new(cols: u16, rows: u16) -> Self {
        Self {
            cols: usize::from(cols.max(MIN_COLS)),
            rows: usize::from(rows.max(MIN_ROWS)),
        }
    }
}

/// What the terminal reported while parsing.
#[derive(Default)]
struct Events {
    /// Bytes the terminal wants written back to the program (cursor position
    /// reports, device attributes and the like).
    replies: Vec<u8>,
    title: Option<String>,
}

#[derive(Clone, Default)]
struct Listener {
    events: Arc<Mutex<Events>>,
}

impl EventListener for Listener {
    fn send_event(&self, event: Event) {
        let mut events = self.events.lock().unwrap_or_else(PoisonError::into_inner);
        match event {
            Event::PtyWrite(text) => events.replies.extend_from_slice(text.as_bytes()),
            Event::Title(title) => events.title = Some(title),
            Event::ResetTitle => events.title = None,
            _ => {}
        }
    }
}

/// A terminal screen with scrollback.
pub struct Grid {
    term: Term<Listener>,
    parser: Processor,
    listener: Listener,
    /// Scrollback older than the terminal's own history, oldest first.
    cold: VecDeque<Line>,
    scrollback: usize,
}

impl Grid {
    /// A blank grid of `cols` by `rows` keeping `scrollback` lines of history
    /// (the `terminal.scrollback` setting).
    pub fn new(cols: u16, rows: u16, scrollback: usize) -> Self {
        let listener = Listener::default();
        let config = Config {
            scrolling_history: scrollback,
            ..Config::default()
        };
        Self {
            term: Term::new(config, &Size::new(cols, rows), listener.clone()),
            parser: Processor::new(),
            listener,
            cold: VecDeque::new(),
            scrollback,
        }
    }

    /// Feeds program output to the parser.
    pub fn advance(&mut self, bytes: &[u8]) {
        self.parser.advance(&mut self.term, bytes);
        self.spill();
    }

    /// Moves the terminal's history to the compact store once it holds
    /// [`HOT_HISTORY`] lines. The alternate screen has no history.
    fn spill(&mut self) {
        let history = self.term.grid().history_size();
        if history < HOT_HISTORY || self.term.mode().contains(TermMode::ALT_SCREEN) {
            return;
        }
        let grid = self.term.grid();
        let cols = grid.columns();
        self.cold.extend(
            (1..=history)
                .rev()
                .map(|back| line(&grid[GridLine(-to_i32(back))], cols)),
        );
        self.term.grid_mut().clear_history();
        let excess = self.cold.len().saturating_sub(self.scrollback);
        self.cold.drain(..excess);
    }

    /// The visible lines as plain text (cheaper than [`Grid::screen`]).
    pub fn visible_text(&self) -> Vec<String> {
        let grid = self.term.grid();
        let cols = grid.columns();
        (0..grid.screen_lines())
            .map(|row| line(&grid[GridLine(to_i32(row))], cols).text())
            .collect()
    }

    /// Takes the bytes the terminal wants written back to the program.
    pub fn take_replies(&mut self) -> Vec<u8> {
        let mut events = self
            .listener
            .events
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        std::mem::take(&mut events.replies)
    }

    /// Changes the size; lines that no longer fit go to scrollback.
    pub fn resize(&mut self, cols: u16, rows: u16) {
        self.term.resize(Size::new(cols, rows));
    }

    /// Columns.
    pub fn cols(&self) -> u16 {
        to_u16(self.term.columns())
    }

    /// Visible lines.
    pub fn rows(&self) -> u16 {
        to_u16(self.term.screen_lines())
    }

    /// Lines of scrollback held now (at most the scrollback setting).
    pub fn history_len(&self) -> usize {
        let hot = self.term.grid().history_size();
        (self.cold.len() + hot).min(self.scrollback.max(hot))
    }

    /// Whether the program turned bracketed paste on.
    pub fn bracketed_paste(&self) -> bool {
        self.term.mode().contains(TermMode::BRACKETED_PASTE)
    }

    /// The bytes to send for a paste of `text`: wrapped in bracketed-paste
    /// markers when the program asked for them (with any escape character
    /// removed, so the paste can't end the bracket early), otherwise with
    /// line endings turned into carriage returns as a terminal does.
    pub fn paste_bytes(&self, text: &str) -> Vec<u8> {
        if self.bracketed_paste() {
            let mut bytes = b"\x1b[200~".to_vec();
            bytes.extend(text.bytes().filter(|byte| *byte != 0x1b));
            bytes.extend_from_slice(b"\x1b[201~");
            bytes
        } else {
            text.replace("\r\n", "\r").replace('\n', "\r").into_bytes()
        }
    }

    /// A full copy of the screen and scrollback.
    pub fn screen(&self) -> Screen {
        let grid = self.term.grid();
        let cols = grid.columns();
        let history = grid.history_size();
        let keep_cold = self.scrollback.saturating_sub(history);
        let skip = self.cold.len().saturating_sub(keep_cold);
        let scrollback = self
            .cold
            .iter()
            .skip(skip)
            .cloned()
            .chain(
                (1..=history)
                    .rev()
                    .map(|back| line(&grid[GridLine(-to_i32(back))], cols)),
            )
            .collect();
        let lines = (0..grid.screen_lines())
            .map(|row| line(&grid[GridLine(to_i32(row))], cols))
            .collect();
        let title = self
            .listener
            .events
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .title
            .clone();
        Screen {
            cols: self.cols(),
            rows: self.rows(),
            cursor: self.cursor(),
            title,
            bracketed_paste: self.bracketed_paste(),
            alt_screen: self.term.mode().contains(TermMode::ALT_SCREEN),
            scrollback,
            lines,
        }
    }

    /// The visible lines that changed since the last call (all of them after
    /// a scroll, clear or resize), then forgets the damage.
    pub fn take_update(&mut self) -> Update {
        let damaged: Option<Vec<usize>> = match self.term.damage() {
            TermDamage::Full => None,
            TermDamage::Partial(lines) => Some(
                lines
                    .filter(|bounds| bounds.is_damaged())
                    .map(|bounds| bounds.line)
                    .collect(),
            ),
        };
        self.term.reset_damage();
        let grid = self.term.grid();
        let cols = grid.columns();
        let full = damaged.is_none();
        let rows = damaged.unwrap_or_else(|| (0..grid.screen_lines()).collect());
        let lines = rows
            .into_iter()
            .map(|row| (to_u16(row), line(&grid[GridLine(to_i32(row))], cols)))
            .collect();
        Update {
            cols: self.cols(),
            rows: self.rows(),
            cursor: self.cursor(),
            full,
            lines,
        }
    }

    /// Forgets damage without building an update (no client is attached).
    pub fn clear_damage(&mut self) {
        self.term.reset_damage();
    }

    fn cursor(&self) -> Cursor {
        let point = self.term.grid().cursor.point;
        Cursor {
            line: u16::try_from(point.line.0).unwrap_or(0),
            col: to_u16(point.column.0),
            visible: self.term.mode().contains(TermMode::SHOW_CURSOR),
        }
    }
}

/// One grid row as styled runs, trailing blank cells left out.
fn line(row: &Row<Cell>, cols: usize) -> Line {
    let end = (0..cols)
        .rev()
        .find(|col| !row[Column(*col)].is_empty())
        .map_or(0, |col| col + 1);
    let mut spans: Vec<Span> = Vec::new();
    for col in 0..end {
        let cell = &row[Column(col)];
        if cell
            .flags
            .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
        {
            continue;
        }
        let style = Style {
            fg: color(cell.fg),
            bg: color(cell.bg),
            flags: cell.flags.bits(),
        };
        let span = match spans.last_mut() {
            Some(span) if span.style == style => span,
            _ => {
                spans.push(Span {
                    text: String::new(),
                    style,
                });
                let last = spans.len() - 1;
                &mut spans[last]
            }
        };
        span.text.push(cell.c);
        if let Some(extra) = cell.zerowidth() {
            span.text.extend(extra);
        }
    }
    Line { spans }
}

fn color(color: ansi::Color) -> Color {
    match color {
        ansi::Color::Named(named) => Color::Named(named as u16),
        ansi::Color::Indexed(index) => Color::Indexed(index),
        ansi::Color::Spec(rgb) => Color::Rgb(rgb.r, rgb.g, rgb.b),
    }
}

fn to_u16(value: usize) -> u16 {
    u16::try_from(value).unwrap_or(u16::MAX)
}

fn to_i32(value: usize) -> i32 {
    i32::try_from(value).unwrap_or(i32::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grid_with(bytes: &[u8]) -> Grid {
        let mut grid = Grid::new(20, 4, 100);
        grid.advance(bytes);
        grid
    }

    #[test]
    fn scripted_output_lands_in_the_grid() {
        let grid = grid_with(b"hello\r\n\x1b[31mred\x1b[0m world\r\n");
        let screen = grid.screen();
        assert_eq!(screen.text(), ["hello", "red world", "", ""]);
        assert_eq!(screen.lines[1].spans[0].text, "red");
        assert_eq!(screen.lines[1].spans[0].style.fg, Color::Named(1));
        assert_eq!(screen.lines[1].spans[1].style.fg, Color::Named(256));
        assert_eq!((screen.cursor.line, screen.cursor.col), (2, 0));
    }

    #[test]
    fn wide_characters_appear_once() {
        let screen = grid_with("日本 ok".as_bytes()).screen();
        assert_eq!(screen.text()[0], "日本 ok");
    }

    #[test]
    fn lines_scroll_into_bounded_history() {
        let mut grid = Grid::new(10, 2, 3);
        for n in 0..10 {
            grid.advance(format!("line {n}\r\n").as_bytes());
        }
        let screen = grid.screen();
        assert_eq!(grid.history_len(), 3);
        let back: Vec<String> = screen.scrollback.iter().map(Line::text).collect();
        assert_eq!(back, ["line 6", "line 7", "line 8"]);
        assert_eq!(screen.text(), ["line 9", ""]);
    }

    #[test]
    fn long_history_moves_to_the_compact_store_in_order() {
        let mut grid = Grid::new(30, 5, 2_500);
        for n in 0..4_000 {
            grid.advance(format!("line {n}\r\n").as_bytes());
        }
        assert!(grid.term.grid().history_size() < HOT_HISTORY);
        assert_eq!(grid.history_len(), 2_500);
        let screen = grid.screen();
        let back: Vec<String> = screen.scrollback.iter().map(Line::text).collect();
        assert_eq!(back.len(), 2_500);
        let expected: Vec<String> = (1_496..3_996).map(|n| format!("line {n}")).collect();
        assert_eq!(back, expected);
        assert_eq!(
            screen.text()[..4],
            ["line 3996", "line 3997", "line 3998", "line 3999"]
        );
        assert_eq!(grid.visible_text(), screen.text());
    }

    #[test]
    fn resize_reflows_and_keeps_text() {
        let mut grid = grid_with(b"0123456789abcdef\r\n");
        grid.resize(8, 6);
        let screen = grid.screen();
        assert_eq!((screen.cols, screen.rows), (8, 6));
        assert!(screen.contains("01234567"), "{:?}", screen.text());
        grid.resize(0, 0);
        assert_eq!((grid.cols(), grid.rows()), (MIN_COLS, MIN_ROWS));
    }

    #[test]
    fn paste_is_bracketed_only_when_the_program_asks() {
        let mut grid = Grid::new(20, 4, 10);
        assert_eq!(grid.paste_bytes("a\r\nb\nc"), b"a\rb\rc");
        grid.advance(b"\x1b[?2004h");
        assert!(grid.bracketed_paste());
        assert_eq!(
            grid.paste_bytes("x\x1b[201~y"),
            b"\x1b[200~x[201~y\x1b[201~"
        );
        grid.advance(b"\x1b[?2004l");
        assert!(!grid.bracketed_paste());
    }

    #[test]
    fn damage_names_changed_lines_then_resets() {
        let mut grid = Grid::new(20, 4, 10);
        let first = grid.take_update();
        assert!(first.full);
        assert_eq!(first.lines.len(), 4);
        grid.advance(b"\x1b[3;1Hthird");
        let update = grid.take_update();
        assert!(!update.full);
        let changed: Vec<(u16, String)> = update
            .lines
            .iter()
            .map(|(row, line)| (*row, line.text()))
            .collect();
        assert!(changed.contains(&(2, "third".to_owned())), "{changed:?}");
        assert!(changed.iter().all(|(row, _)| *row == 0 || *row == 2));
        grid.resize(30, 5);
        assert!(grid.take_update().full);
    }

    #[test]
    fn replies_and_title_are_collected() {
        let mut grid = grid_with(b"\x1b]0;my title\x07\x1b[6n");
        assert_eq!(grid.take_replies(), b"\x1b[1;1R");
        assert!(grid.take_replies().is_empty());
        assert_eq!(grid.screen().title.as_deref(), Some("my title"));
    }
}
