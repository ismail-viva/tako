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

use crate::snapshot::{
    Color, Cursor, Line, MAX_HISTORY, Modes, Mouse, Screen, Span, Style, Update,
};

/// Smallest grid Tako makes, so a bad resize can't produce an empty terminal.
const MIN_COLS: u16 = 2;
const MIN_ROWS: u16 = 1;

/// Scrollback lines kept as full alacritty cells (24 bytes a cell). Older
/// lines move to a compact store of styled text, so 10,000 lines of history
/// fit the 15 MB per idle session budget at any width. Lines in the compact
/// store no longer reflow on resize.
const HOT_HISTORY: usize = 1_000;
/// Output parsed between two looks at the history. The terminal says how much history it holds,
/// not how much was added, so this keeps one step well under [`MIN_HISTORY`] lines.
const STEP: usize = 4 * 1024;
/// The least history the terminal itself is allowed, so counting its growth never saturates:
/// [`HOT_HISTORY`] lines before a step and at most [`STEP`] more after it.
const MIN_HISTORY: usize = 8 * 1024;
/// What clears the scrollback.
const CLEAR: &[u8] = b"\x1b[3J";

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
    /// Lines the main screen's own history held after the last step.
    hot: usize,
    /// Lines that ever went to scrollback.
    scrolled: u64,
    /// [`Self::scrolled`] as of the last update.
    sent: u64,
    /// The scrollback was cleared or reflowed since the last update.
    rewritten: bool,
}

impl Grid {
    /// A blank grid of `cols` by `rows` keeping `scrollback` lines of history.
    pub fn new(cols: u16, rows: u16, scrollback: usize) -> Self {
        let listener = Listener::default();
        let config = Config {
            scrolling_history: scrollback.max(MIN_HISTORY),
            // Agent CLIs ask for it to tell Shift+Enter from Enter.
            kitty_keyboard: true,
            ..Config::default()
        };
        Self {
            term: Term::new(config, &Size::new(cols, rows), listener.clone()),
            parser: Processor::new(),
            listener,
            cold: VecDeque::new(),
            scrollback,
            hot: 0,
            scrolled: 0,
            sent: 0,
            rewritten: false,
        }
    }

    /// Feeds program output to the parser.
    pub fn advance(&mut self, bytes: &[u8]) {
        for step in bytes.chunks(STEP) {
            self.parser.advance(&mut self.term, step);
            // A CLI that draws its conversation again clears and refills in one go, which can
            // leave the history longer than it was.
            let cleared = step.windows(CLEAR.len()).any(|w| w == CLEAR);
            self.count(cleared);
            self.spill();
        }
    }

    fn alt_screen(&self) -> bool {
        self.term.mode().contains(TermMode::ALT_SCREEN)
    }

    /// Counts the lines the last step moved to the main screen's history. The alternate screen
    /// has none, and hides the main screen's until the program leaves it.
    fn count(&mut self, cleared: bool) {
        if self.alt_screen() {
            return;
        }
        let now = self.term.grid().history_size();
        match now.checked_sub(self.hot).filter(|_| !cleared) {
            Some(more) => self.scrolled += more as u64,
            // Cleared (or a reset): what went before is gone, so the compact store goes too.
            None => {
                self.cold.clear();
                self.scrolled += now as u64;
                self.rewritten = true;
            }
        }
        self.hot = now;
    }

    /// Moves the terminal's history to the compact store once it holds
    /// [`HOT_HISTORY`] lines. The alternate screen has no history.
    fn spill(&mut self) {
        let history = self.term.grid().history_size();
        if history < HOT_HISTORY || self.alt_screen() {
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
        self.hot = 0;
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
        let size = Size::new(cols, rows);
        if (size.cols, size.rows) == (self.term.columns(), self.term.screen_lines()) {
            return;
        }
        self.term.resize(size);
        // Lines reflow and move between the screen and the history.
        if !self.alt_screen() {
            self.hot = self.term.grid().history_size();
        }
        self.rewritten = true;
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
        (self.cold.len() + hot).min(self.scrollback)
    }

    /// How the program wants keys and the mouse.
    pub fn modes(&self) -> Modes {
        let m = self.term.mode();
        let mouse = if m.contains(TermMode::MOUSE_MOTION) {
            Mouse::Motion
        } else if m.contains(TermMode::MOUSE_DRAG) {
            Mouse::Drag
        } else if m.contains(TermMode::MOUSE_REPORT_CLICK) {
            Mouse::Click
        } else {
            Mouse::Off
        };
        let keyboard = [
            (TermMode::DISAMBIGUATE_ESC_CODES, 1),
            (TermMode::REPORT_EVENT_TYPES, 2),
            (TermMode::REPORT_ALTERNATE_KEYS, 4),
            (TermMode::REPORT_ALL_KEYS_AS_ESC, 8),
            (TermMode::REPORT_ASSOCIATED_TEXT, 16),
        ]
        .into_iter()
        .filter(|(mode, _)| m.contains(*mode))
        .fold(0, |flags, (_, bit)| flags | bit);
        Modes {
            alt_screen: self.alt_screen(),
            app_cursor: m.contains(TermMode::APP_CURSOR),
            mouse,
            sgr_mouse: m.contains(TermMode::SGR_MOUSE),
            alternate_scroll: m.contains(TermMode::ALTERNATE_SCROLL),
            keyboard,
        }
    }

    /// The newest `n` lines of scrollback, oldest first (on the main screen).
    fn newest_history(&self, n: usize) -> Vec<Line> {
        let grid = self.term.grid();
        let cols = grid.columns();
        let hot = grid.history_size().min(n);
        let cold = (n - hot).min(self.cold.len());
        self.cold
            .iter()
            .skip(self.cold.len() - cold)
            .cloned()
            .chain(
                (1..=hot)
                    .rev()
                    .map(|back| line(&grid[GridLine(-to_i32(back))], cols)),
            )
            .collect()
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
        let history = grid.history_size().min(self.scrollback);
        let keep_cold = self.scrollback - history;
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
            alt_screen: self.alt_screen(),
            modes: self.modes(),
            scrolled: self.scrolled,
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
        // The main screen's history can't be read while the alternate screen is up; what went
        // to it just before is sent when the program leaves it.
        let (scrolled, history, rewritten) = if self.alt_screen() {
            (self.sent, Vec::new(), false)
        } else {
            let more = usize::try_from(self.scrolled - self.sent).unwrap_or(usize::MAX);
            self.sent = self.scrolled;
            (
                self.scrolled,
                self.newest_history(more.min(MAX_HISTORY)),
                std::mem::take(&mut self.rewritten),
            )
        };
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
            modes: self.modes(),
            scrolled,
            history,
            rewritten,
        }
    }

    /// Forgets damage without building an update (no client is attached).
    pub fn clear_damage(&mut self) {
        self.term.reset_damage();
        self.sent = self.scrolled;
        self.rewritten = false;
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
    fn updates_carry_the_lines_that_scrolled_off() {
        let mut grid = Grid::new(10, 2, 3_000);
        grid.take_update();
        grid.advance(b"a\r\nb\r\nc\r\nd");
        let u = grid.take_update();
        let texts = |u: &Update| u.history.iter().map(Line::text).collect::<Vec<_>>();
        assert_eq!((u.scrolled, texts(&u)), (2, vec!["a".into(), "b".into()]));
        assert!(!u.rewritten);
        assert_eq!(grid.screen().scrolled, 2);
        // Nothing scrolled: no history.
        grid.advance(b"!");
        let u = grid.take_update();
        assert_eq!((u.scrolled, u.history.len()), (2, 0));
        // A flood sends only the newest lines, with the whole count.
        for n in 0..5_000 {
            grid.advance(format!("\r\n{n}").as_bytes());
        }
        let u = grid.take_update();
        assert_eq!(u.scrolled, 5_002);
        assert_eq!(u.history.len(), MAX_HISTORY);
        assert_eq!(u.history[MAX_HISTORY - 1].text(), "4997");
        // One read of nothing but line ends is counted too.
        grid.advance(&b"\r\n".repeat(20_000));
        assert_eq!(grid.take_update().scrolled, 25_002);
        assert_eq!(grid.history_len(), 3_000, "scrollback stays at its limit");
    }

    #[test]
    fn the_alternate_screen_holds_history_back() {
        let mut grid = Grid::new(10, 2, 100);
        grid.take_update();
        // Lines scroll off and a full-screen program starts, all in one read.
        grid.advance(b"a\r\nb\r\nc\x1b[?1049h\x1b[Hfull\r\n1\r\n2\r\n3");
        let u = grid.take_update();
        assert!(u.modes.alt_screen);
        assert_eq!((u.scrolled, u.history.len()), (0, 0));
        grid.advance(b"\x1b[?1049l");
        let u = grid.take_update();
        assert!(!u.modes.alt_screen);
        assert_eq!(u.scrolled, 1);
        assert_eq!(u.history[0].text(), "a");
    }

    #[test]
    fn a_clear_or_a_resize_rewrites_the_scrollback() {
        let mut grid = grid_with(b"1\r\n2\r\n3\r\n4\r\n5\r\n6");
        assert_eq!(grid.take_update().history.len(), 2);
        grid.advance(b"\x1b[3J");
        assert!(grid.take_update().rewritten);
        assert!(grid.screen().scrollback.is_empty());
        assert!(!grid.take_update().rewritten);
        // Cleared and filled again in one read, to more lines than before.
        grid.advance(b"\x1b[2J\x1b[3J\x1b[H1\r\n2\r\n3\r\n4\r\n5\r\n6\r\n7");
        assert!(grid.take_update().rewritten);
        assert_eq!(grid.screen().scrollback.len(), 3);
        grid.advance(b"\x1b[3J");
        grid.take_update();
        grid.resize(20, 4);
        assert!(
            !grid.take_update().rewritten,
            "the same size changes nothing"
        );
        grid.resize(20, 2);
        assert!(grid.take_update().rewritten);
        assert_eq!(grid.screen().scrollback.len(), 2);
    }

    #[test]
    fn modes_follow_what_the_program_asked_for() {
        let mut grid = Grid::new(20, 4, 10);
        assert!(grid.modes().alternate_scroll);
        assert_eq!(
            grid.modes(),
            Modes {
                alternate_scroll: true,
                ..Modes::default()
            }
        );
        // What vim and htop send.
        grid.advance(b"\x1b[?1049h\x1b[?1h\x1b[?1002h\x1b[?1006h\x1b[>1u");
        assert_eq!(
            grid.modes(),
            Modes {
                alt_screen: true,
                app_cursor: true,
                mouse: Mouse::Drag,
                sgr_mouse: true,
                alternate_scroll: true,
                keyboard: 1,
            }
        );
        // An agent CLI asks which keys the terminal can tell apart.
        grid.take_replies();
        grid.advance(b"\x1b[?u");
        assert_eq!(grid.take_replies(), b"\x1b[?1u");
    }

    #[test]
    fn replies_and_title_are_collected() {
        let mut grid = grid_with(b"\x1b]0;my title\x07\x1b[6n");
        assert_eq!(grid.take_replies(), b"\x1b[1;1R");
        assert!(grid.take_replies().is_empty());
        assert_eq!(grid.screen().title.as_deref(), Some("my title"));
    }
}
