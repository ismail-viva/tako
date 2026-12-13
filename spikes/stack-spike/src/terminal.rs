//! One live terminal pane: a PTY (portable-pty) feeding an alacritty_terminal
//! grid, drawn cell by cell in GPUI.
//!
//! Threads: a reader thread owns the PTY output, parses it into the shared
//! `Term` and wakes the UI at most once per frame. The UI thread only reads
//! the grid while painting and writes key presses to the PTY.

use std::io::{Read, Write};
use std::pin::pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use alacritty_terminal::Term;
use alacritty_terminal::event::{Event, EventListener};
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::{Config, TermMode};
use alacritty_terminal::vte::ansi::{Color, NamedColor, Processor, Rgb};
use anyhow::{Context as _, Result};
use futures::StreamExt;
use futures::channel::mpsc as async_mpsc;
use gpui::{
    App, Bounds, Context, FocusHandle, Focusable, Font, FontWeight, Hsla, KeyDownEvent, Keystroke,
    Pixels, SharedString, TextAlign, TextRun, Window, canvas, div, fill, font, point, prelude::*,
    px, size,
};
use portable_pty::{CommandBuilder, MasterPty, PtySize, native_pty_system};

use crate::metrics::Metrics;
use crate::theme::Theme;

/// Terminal font size in pixels.
const FONT_SIZE: f32 = 13.0;
/// Line height as a multiple of the font size.
const LINE_HEIGHT: f32 = 1.35;

/// Grid size handed to alacritty_terminal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct GridSize {
    columns: usize,
    lines: usize,
}

impl Dimensions for GridSize {
    fn total_lines(&self) -> usize {
        self.lines
    }

    fn screen_lines(&self) -> usize {
        self.lines
    }

    fn columns(&self) -> usize {
        self.columns
    }
}

/// PTY writer shared by the UI (key presses) and the parser (replies such as
/// cursor position reports).
type SharedWriter = Arc<FairMutex<Box<dyn Write + Send>>>;

/// Sends the terminal's replies back to the shell.
#[derive(Clone)]
struct Listener {
    writer: SharedWriter,
}

impl EventListener for Listener {
    fn send_event(&self, event: Event) {
        if let Event::PtyWrite(text) = event {
            // A failed reply only means the shell has gone; nothing to do.
            let _ = self.writer.lock().write_all(text.as_bytes());
        }
    }
}

/// State shared between the reader thread and the UI.
struct Shared {
    term: FairMutex<Term<Listener>>,
    /// Set by the reader when the grid changed and the UI has not been woken yet.
    dirty: AtomicBool,
    /// Set by the reader once the child process has exited.
    exited: AtomicBool,
}

/// The terminal pane view.
pub(crate) struct TerminalPane {
    shared: Arc<Shared>,
    writer: SharedWriter,
    master: Box<dyn MasterPty + Send>,
    size: GridSize,
    focus: FocusHandle,
    metrics: Metrics,
    /// Frame-presented signal for the wake loop, sent once per rendered frame.
    frame_tx: async_mpsc::UnboundedSender<()>,
    _child: Box<dyn portable_pty::Child + Send + Sync>,
    _wake_task: gpui::Task<()>,
}

/// A started shell: the PTY, its child process and the parsed grid.
pub(crate) struct Pty {
    shared: Arc<Shared>,
    writer: SharedWriter,
    master: Box<dyn MasterPty + Send>,
    reader: Box<dyn Read + Send>,
    child: Box<dyn portable_pty::Child + Send + Sync>,
    size: GridSize,
}

impl Pty {
    /// Starts the user's default shell in a PTY.
    pub(crate) fn spawn() -> Result<Self> {
        let size = GridSize {
            columns: 100,
            lines: 30,
        };
        let pty = native_pty_system()
            .openpty(pty_size(size))
            .context("open a PTY")?;

        // The user's login shell ($SHELL or the passwd entry on Unix, cmd.exe
        // or %COMSPEC% on Windows), started with argv, never through a shell.
        let mut command = CommandBuilder::new_default_prog();
        command.env("TERM", "xterm-256color");
        command.env("COLORTERM", "truecolor");
        if let Ok(dir) = std::env::current_dir() {
            command.cwd(dir);
        }
        let child = pty
            .slave
            .spawn_command(command)
            .context("spawn the shell")?;
        drop(pty.slave);

        let reader = pty.master.try_clone_reader().context("clone PTY reader")?;
        let writer: SharedWriter = Arc::new(FairMutex::new(
            pty.master.take_writer().context("take PTY writer")?,
        ));

        let config = Config {
            scrolling_history: 10_000,
            ..Config::default()
        };
        let listener = Listener {
            writer: writer.clone(),
        };
        let shared = Arc::new(Shared {
            term: FairMutex::new(Term::new(config, &size, listener)),
            dirty: AtomicBool::new(false),
            exited: AtomicBool::new(false),
        });
        Ok(Self {
            shared,
            writer,
            master: pty.master,
            reader,
            child,
            size,
        })
    }
}

impl TerminalPane {
    /// Wraps a started shell in a view and starts the reader thread.
    pub(crate) fn new(
        pty: Pty,
        metrics: Metrics,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let Pty {
            shared,
            writer,
            master,
            reader,
            child,
            size,
        } = pty;

        // Wake channel: the reader sends one unit per batch of changes; the UI
        // turns it into a notify and then waits for the frame before the next.
        let (wake_tx, mut wake_rx) = async_mpsc::unbounded::<()>();
        let reader_started = spawn_reader(reader, shared.clone(), wake_tx, metrics.clone());
        if reader_started.is_err() {
            shared.exited.store(true, Ordering::Release);
        }

        let (frame_tx, mut frame_rx) = async_mpsc::unbounded::<()>();
        let wake_task = cx.spawn_in(window, async move |this, cx| {
            while wake_rx.next().await.is_some() {
                let alive = this.update(cx, |pane, cx| {
                    pane.shared.dirty.store(false, Ordering::Release);
                    cx.notify();
                });
                if alive.is_err() {
                    break;
                }
                // At most one wake per presented frame: wait for the frame, or
                // a short timeout when the window is not drawing.
                let timeout = cx.background_executor().timer(Duration::from_millis(50));
                futures::future::select(pin!(frame_rx.next()), pin!(timeout)).await;
            }
        });

        Self {
            shared,
            writer,
            master,
            size,
            focus: cx.focus_handle(),
            metrics,
            frame_tx,
            _child: child,
            _wake_task: wake_task,
        }
    }

    /// Writes raw bytes to the shell, as if typed.
    pub(crate) fn write_bytes(&self, bytes: &[u8]) {
        let mut writer = self.writer.lock();
        let _ = writer.write_all(bytes);
        let _ = writer.flush();
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let app_cursor = self
            .shared
            .term
            .lock()
            .mode()
            .contains(TermMode::APP_CURSOR);
        if let Some(bytes) = encode_keystroke(&event.keystroke, app_cursor) {
            self.metrics.key_sent(Instant::now());
            self.write_bytes(&bytes);
            cx.stop_propagation();
        }
    }

    /// Resizes the grid and the PTY to fit `bounds`, if it changed.
    fn fit(&mut self, cell: Size2, bounds: Bounds<Pixels>) {
        let columns = (f32::from(bounds.size.width) / cell.width).floor().max(2.0) as usize;
        let lines = (f32::from(bounds.size.height) / cell.height)
            .floor()
            .max(1.0) as usize;
        let size = GridSize { columns, lines };
        if size != self.size {
            self.size = size;
            self.shared.term.lock().resize(size);
            let _ = self.master.resize(pty_size(size));
        }
    }
}

impl Focusable for TerminalPane {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// Cell size in pixels.
#[derive(Clone, Copy, Debug)]
struct Size2 {
    width: f32,
    height: f32,
}

/// One row of the grid, ready to shape.
struct RowPaint {
    text: String,
    runs: Vec<TextRun>,
    /// Background spans as (first column, column count, color).
    backgrounds: Vec<(usize, usize, Hsla)>,
}

impl Render for TerminalPane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.global::<crate::ThemeGlobal>().0.clone();
        let mono = mono_font();
        let font_size = px(FONT_SIZE);
        let font_id = window.text_system().resolve_font(&mono);
        let cell_width = window
            .text_system()
            .advance(font_id, font_size, 'm')
            .map(|advance| f32::from(advance.width))
            .unwrap_or(FONT_SIZE * 0.6);
        let cell = Size2 {
            width: cell_width,
            height: (FONT_SIZE * LINE_HEIGHT).round(),
        };

        // Snapshot the visible grid into rows of text runs while holding the
        // lock briefly; shaping happens after the lock is released.
        let (rows, cursor) = snapshot(&self.shared, &theme, &mono);

        // Frame bookkeeping for the wake loop and the latency probes, done
        // when the grid has been painted. GPUI presents right after the draw
        // that runs this paint; `on_next_frame` would fire a frame later.
        let echo_of = self.metrics.echo_in_snapshot();
        let frame_tx = self.frame_tx.clone();
        let metrics = self.metrics.clone();

        let exited = self.shared.exited.load(Ordering::Acquire);
        let entity = cx.entity();
        let focused = self.focus.is_focused(window);

        div()
            .id("terminal")
            .track_focus(&self.focus)
            .key_context("Terminal")
            .on_key_down(cx.listener(Self::on_key_down))
            .on_click(cx.listener(|pane, _, window, cx| {
                window.focus(&pane.focus, cx);
            }))
            .size_full()
            .p_2()
            .bg(theme.terminal_bg)
            .child(
                canvas(
                    move |bounds, _window, cx| {
                        entity.update(cx, |pane, _| pane.fit(cell, bounds));
                    },
                    move |bounds, (), window, cx| {
                        paint_rows(
                            &rows, cursor, focused, &theme, cell, font_size, bounds, window, cx,
                        );
                        metrics.frame_presented(Instant::now(), echo_of);
                        let _ = frame_tx.unbounded_send(());
                    },
                )
                .size_full(),
            )
            .when(exited, |pane| pane.child("[shell exited]"))
    }
}

/// Copies the visible grid into paintable rows. Returns the rows and the
/// cursor position (column, line) when it is visible.
fn snapshot(
    shared: &Shared,
    theme: &Theme,
    mono: &Font,
) -> (Vec<RowPaint>, Option<(usize, usize)>) {
    let term = shared.term.lock();
    let grid = term.grid();
    let columns = grid.columns();
    let lines = grid.screen_lines();
    let offset = grid.display_offset() as i32;
    let mut rows = Vec::with_capacity(lines);

    for line in 0..lines {
        let row = &grid[Line(line as i32 - offset)];
        let mut text = String::with_capacity(columns);
        let mut runs: Vec<TextRun> = Vec::new();
        let mut backgrounds: Vec<(usize, usize, Hsla)> = Vec::new();

        for column in 0..columns {
            let cell = &row[Column(column)];
            if cell.flags.contains(Flags::WIDE_CHAR_SPACER) {
                continue;
            }
            let (mut fg, mut bg) = (
                resolve_color(cell.fg, theme, true),
                resolve_color(cell.bg, theme, false),
            );
            if cell.flags.contains(Flags::INVERSE) {
                std::mem::swap(&mut fg, &mut bg);
            }
            if cell.flags.contains(Flags::DIM) {
                fg.a *= 0.66;
            }
            let ch = if cell.flags.contains(Flags::HIDDEN) || cell.c == '\0' {
                ' '
            } else {
                cell.c
            };
            let bold = cell.flags.contains(Flags::BOLD);

            let before = text.len();
            text.push(ch);
            let len = text.len() - before;
            match runs.last_mut() {
                Some(last)
                    if last.color == fg && (last.font.weight == FontWeight::BOLD) == bold =>
                {
                    last.len += len;
                }
                _ => runs.push(TextRun {
                    len,
                    font: if bold {
                        mono.clone().bold()
                    } else {
                        mono.clone()
                    },
                    color: fg,
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                }),
            }

            if bg != theme.terminal_bg {
                match backgrounds.last_mut() {
                    Some((start, count, color)) if *color == bg && *start + *count == column => {
                        *count += 1;
                    }
                    _ => backgrounds.push((column, 1, bg)),
                }
            }
        }
        rows.push(RowPaint {
            text,
            runs,
            backgrounds,
        });
    }

    let cursor_point = term.grid().cursor.point;
    let cursor_visible = term.mode().contains(TermMode::SHOW_CURSOR) && offset == 0;
    let cursor =
        cursor_visible.then(|| (cursor_point.column.0, cursor_point.line.0.max(0) as usize));
    (rows, cursor)
}

#[allow(clippy::too_many_arguments)]
fn paint_rows(
    rows: &[RowPaint],
    cursor: Option<(usize, usize)>,
    focused: bool,
    theme: &Theme,
    cell: Size2,
    font_size: Pixels,
    bounds: Bounds<Pixels>,
    window: &mut Window,
    cx: &mut App,
) {
    let line_height = px(cell.height);
    for (index, row) in rows.iter().enumerate() {
        let y = bounds.origin.y + px(cell.height * index as f32);
        for (start, count, color) in &row.backgrounds {
            let origin = point(bounds.origin.x + px(cell.width * *start as f32), y);
            window.paint_quad(fill(
                Bounds::new(origin, size(px(cell.width * *count as f32), line_height)),
                *color,
            ));
        }
        if row.text.trim_end().is_empty() {
            continue;
        }
        let shaped = window.text_system().shape_line(
            SharedString::from(row.text.clone()),
            font_size,
            &row.runs,
            Some(px(cell.width)),
        );
        let _ = shaped.paint(
            point(bounds.origin.x, y),
            line_height,
            TextAlign::Left,
            None,
            window,
            cx,
        );
    }

    if let Some((column, line)) = cursor {
        let origin = point(
            bounds.origin.x + px(cell.width * column as f32),
            bounds.origin.y + px(cell.height * line as f32),
        );
        let mut color = theme.cursor;
        if !focused {
            color.a = 0.35;
        }
        window.paint_quad(fill(
            Bounds::new(origin, size(px(cell.width), line_height)),
            color,
        ));
    }
}

/// Reads PTY output on its own thread and parses it into the grid.
fn spawn_reader(
    mut reader: Box<dyn Read + Send>,
    shared: Arc<Shared>,
    wake: async_mpsc::UnboundedSender<()>,
    metrics: Metrics,
) -> Result<()> {
    std::thread::Builder::new()
        .name("pty-reader".into())
        .spawn(move || {
            let mut parser: Processor = Processor::new();
            let mut buffer = vec![0_u8; 64 * 1024];
            loop {
                match reader.read(&mut buffer) {
                    Ok(0) | Err(_) => break,
                    Ok(read) => {
                        {
                            let mut term = shared.term.lock();
                            parser.advance(&mut *term, &buffer[..read]);
                        }
                        metrics.bytes_parsed(read, Instant::now());
                        if !shared.dirty.swap(true, Ordering::AcqRel)
                            && wake.unbounded_send(()).is_err()
                        {
                            break;
                        }
                    }
                }
            }
            shared.exited.store(true, Ordering::Release);
            let _ = wake.unbounded_send(());
        })
        .context("start the PTY reader thread")?;
    Ok(())
}

fn pty_size(size: GridSize) -> PtySize {
    PtySize {
        rows: u16::try_from(size.lines).unwrap_or(u16::MAX),
        cols: u16::try_from(size.columns).unwrap_or(u16::MAX),
        pixel_width: 0,
        pixel_height: 0,
    }
}

/// The monospace font for this OS. GPUI falls back to a system font if the
/// family is missing.
fn mono_font() -> Font {
    let family = if cfg!(target_os = "macos") {
        "Menlo"
    } else if cfg!(target_os = "windows") {
        "Consolas"
    } else {
        "DejaVu Sans Mono"
    };
    font(family)
}

/// Maps a terminal color to a theme color.
fn resolve_color(color: Color, theme: &Theme, foreground: bool) -> Hsla {
    match color {
        Color::Named(named) => named_color(named, theme),
        Color::Spec(Rgb { r, g, b }) => Some(rgb_hsla(r, g, b)),
        Color::Indexed(index) => indexed_color(index, theme),
    }
    .unwrap_or(if foreground {
        theme.terminal_fg
    } else {
        theme.terminal_bg
    })
}

fn named_color(named: NamedColor, theme: &Theme) -> Option<Hsla> {
    let index = named as usize;
    if index < 16 {
        return Some(theme.ansi[index]);
    }
    match named {
        NamedColor::Foreground | NamedColor::BrightForeground => Some(theme.terminal_fg),
        NamedColor::Background => Some(theme.terminal_bg),
        NamedColor::Cursor => Some(theme.cursor),
        NamedColor::DimForeground => {
            let mut fg = theme.terminal_fg;
            fg.a *= 0.66;
            Some(fg)
        }
        dim => {
            // DimBlack..DimWhite map onto the normal colors, faded.
            let base = (dim as usize).checked_sub(NamedColor::DimBlack as usize)?;
            let mut color = *theme.ansi.get(base)?;
            color.a *= 0.66;
            Some(color)
        }
    }
}

/// The xterm 256-color table: 16 theme colors, a 6x6x6 cube, 24 grays.
fn indexed_color(index: u8, theme: &Theme) -> Option<Hsla> {
    match index {
        0..=15 => Some(theme.ansi[usize::from(index)]),
        16..=231 => {
            let cube = index - 16;
            let level = |value: u8| if value == 0 { 0 } else { 55 + value * 40 };
            Some(rgb_hsla(
                level(cube / 36),
                level((cube / 6) % 6),
                level(cube % 6),
            ))
        }
        232..=255 => {
            let gray = 8 + (index - 232) * 10;
            Some(rgb_hsla(gray, gray, gray))
        }
    }
}

fn rgb_hsla(r: u8, g: u8, b: u8) -> Hsla {
    gpui::rgb((u32::from(r) << 16) | (u32::from(g) << 8) | u32::from(b)).into()
}

/// Turns a GPUI keystroke into the bytes a terminal sends for it. Returns
/// `None` for keys the terminal leaves to the app (for example cmd chords).
pub(crate) fn encode_keystroke(keystroke: &Keystroke, app_cursor: bool) -> Option<Vec<u8>> {
    let mods = &keystroke.modifiers;
    if mods.platform {
        return None;
    }
    let arrow = |code: u8| {
        if app_cursor {
            vec![0x1b, b'O', code]
        } else {
            vec![0x1b, b'[', code]
        }
    };
    let named: Option<Vec<u8>> = match keystroke.key.as_str() {
        "enter" => Some(b"\r".to_vec()),
        "backspace" => Some(if mods.control { vec![0x08] } else { vec![0x7f] }),
        "tab" if mods.shift => Some(b"\x1b[Z".to_vec()),
        "tab" => Some(b"\t".to_vec()),
        "escape" => Some(vec![0x1b]),
        "space" if mods.control => Some(vec![0x00]),
        "up" => Some(arrow(b'A')),
        "down" => Some(arrow(b'B')),
        "right" => Some(arrow(b'C')),
        "left" => Some(arrow(b'D')),
        "home" => Some(arrow(b'H')),
        "end" => Some(arrow(b'F')),
        "pageup" => Some(b"\x1b[5~".to_vec()),
        "pagedown" => Some(b"\x1b[6~".to_vec()),
        "delete" => Some(b"\x1b[3~".to_vec()),
        "insert" => Some(b"\x1b[2~".to_vec()),
        _ => None,
    };
    if named.is_some() {
        return named;
    }

    // Ctrl plus a letter or one of @[\]^_ sends the C0 control code.
    if mods.control && !mods.alt {
        let mut chars = keystroke.key.chars();
        if let (Some(ch), None) = (chars.next(), chars.next()) {
            let upper = ch.to_ascii_uppercase();
            if ('@'..='_').contains(&upper) {
                return Some(vec![upper as u8 & 0x1f]);
            }
        }
        return None;
    }

    let text = match &keystroke.key_char {
        Some(text) => text.clone(),
        None if keystroke.key == "space" => " ".to_string(),
        None => return None,
    };
    let mut bytes = Vec::with_capacity(text.len() + 1);
    if mods.alt {
        bytes.push(0x1b);
    }
    bytes.extend_from_slice(text.as_bytes());
    Some(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(source: &'static str) -> Keystroke {
        let mut keystroke = Keystroke::parse(source).unwrap();
        if keystroke.key_char.is_none()
            && keystroke.key.chars().count() == 1
            && !keystroke.modifiers.control
            && !keystroke.modifiers.platform
        {
            keystroke.key_char = Some(keystroke.key.clone());
        }
        keystroke
    }

    #[test]
    fn printable_keys_send_their_text() {
        assert_eq!(encode_keystroke(&key("a"), false), Some(b"a".to_vec()));
        assert_eq!(encode_keystroke(&key("space"), false), Some(b" ".to_vec()));
    }

    #[test]
    fn control_letters_send_c0_codes() {
        assert_eq!(encode_keystroke(&key("ctrl-c"), false), Some(vec![0x03]));
        assert_eq!(encode_keystroke(&key("ctrl-l"), false), Some(vec![0x0c]));
    }

    #[test]
    fn arrows_follow_application_cursor_mode() {
        assert_eq!(
            encode_keystroke(&key("up"), false),
            Some(b"\x1b[A".to_vec())
        );
        assert_eq!(encode_keystroke(&key("up"), true), Some(b"\x1bOA".to_vec()));
    }

    #[test]
    fn alt_prefixes_escape_and_cmd_is_left_to_the_app() {
        assert_eq!(
            encode_keystroke(&key("alt-b"), false),
            Some(b"\x1bb".to_vec())
        );
        assert_eq!(encode_keystroke(&key("cmd-c"), false), None);
    }

    #[test]
    fn indexed_colors_cover_the_cube_and_grays() {
        let theme = Theme::for_mode(crate::theme::Mode::Dark);
        assert_eq!(indexed_color(1, &theme), Some(theme.ansi[1]));
        assert_eq!(indexed_color(16, &theme), Some(rgb_hsla(0, 0, 0)));
        assert_eq!(indexed_color(231, &theme), Some(rgb_hsla(255, 255, 255)));
        assert_eq!(indexed_color(255, &theme), Some(rgb_hsla(238, 238, 238)));
    }
}
