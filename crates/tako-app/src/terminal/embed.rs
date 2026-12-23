//! A program in a terminal of the app's own, not takod's: the editor a text field is open in.
//! It has a pane like the ones on Sessions, always in Insert mode: every key and the mouse go to
//! the program, but for the terminal's own copy and paste keys.

use std::rc::Rc;
use std::sync::Arc;

use futures::future::{Either, select};
use gpui::{
    AnyElement, ClipboardItem, Context, ElementInputHandler, Font, InteractiveElement as _,
    IntoElement as _, Keystroke, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    ParentElement as _, Pixels, Point, ScrollEvent, Size, Styled as _, Window, canvas, div, px,
};
use tako_pty::{Exit, Pty, PtyError, SpawnSpec, Update};
use tokio::sync::broadcast::Receiver;

use super::input::{self, MouseAct};
use super::model::{Pos, Selection};
use super::{
    Attached, Frame, Geom, LINE_HEIGHT, MAX_WHEEL, Metrics, Next, PAD, TermEvent, TermPane, Wheel,
    clipboard, installed, wheel_lines,
};
use crate::app::TakoApp;
use crate::theme::Theme;

/// The stream's number: there is only one.
const STREAM: u64 = 0;

/// The size of a terminal that fills `room`, its padding included: columns and rows.
pub(crate) fn size_in(room: Size<Pixels>, theme: &Theme, window: &Window) -> (u16, u16) {
    let (_, cell, line) = cell_size(theme, window);
    let fit =
        |long: Pixels, each: f32| ((f32::from(long) - 2.0 * PAD) / each).floor().max(1.0) as u16;
    (fit(room.width, cell), fit(room.height, line))
}

/// The font as installed, and a cell's width and height.
fn cell_size(theme: &Theme, window: &Window) -> (Font, f32, f32) {
    let mono = installed(&theme.fonts.mono, window);
    let font_id = window.text_system().resolve_font(&mono);
    let cell = window
        .text_system()
        .advance(font_id, px(theme.sizes.mono), 'm')
        .map_or(theme.sizes.mono * 0.6, |a| f32::from(a.width));
    (mono, cell, (theme.sizes.mono * LINE_HEIGHT).round())
}

/// The program and its pane.
pub(crate) struct Embedded {
    pty: Arc<Pty>,
    pane: TermPane,
    /// The size it started with.
    #[cfg(all(test, unix))]
    first: (u16, u16),
}

impl std::fmt::Debug for Embedded {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Embedded")
            .field("pid", &self.pty.pid())
            .finish_non_exhaustive()
    }
}

/// What the program did next.
pub(crate) enum News {
    /// It drew.
    Drew(Vec<Arc<Update>>),
    /// It drew more than was read: take the whole screen again.
    Behind,
    /// It ended.
    Ended(Exit),
}

/// Waits for the program behind an [`Embedded`].
pub(crate) struct Listener {
    pty: Arc<Pty>,
    updates: Receiver<Arc<Update>>,
}

impl Listener {
    /// What happens next.
    pub(crate) async fn next(&mut self) -> News {
        let first = {
            let ended = std::pin::pin!(self.pty.wait_exit());
            let drew = std::pin::pin!(self.updates.recv());
            match select(ended, drew).await {
                Either::Left((exit, _)) => return News::Ended(exit),
                Either::Right((update, _)) => update,
            }
        };
        let Ok(first) = first else {
            return News::Behind;
        };
        let mut all = vec![first];
        while let Ok(more) = self.updates.try_recv() {
            all.push(more);
        }
        News::Drew(all)
    }
}

impl Embedded {
    /// Starts `argv` in a terminal of `cols` by `rows`.
    ///
    /// # Errors
    ///
    /// [`PtyError`] when it can't start.
    pub(crate) fn start(
        argv: &[String],
        (cols, rows): (u16, u16),
    ) -> Result<(Self, Listener), PtyError> {
        let cwd = std::env::current_dir()
            .ok()
            .or_else(dirs::home_dir)
            .unwrap_or_else(std::env::temp_dir);
        let pty = Arc::new(Pty::spawn(SpawnSpec {
            argv: argv.iter().map(Into::into).collect(),
            env: Vec::new(),
            cwd,
            cols,
            rows,
            scrollback: 0,
        })?);
        let mut own = Self {
            pane: TermPane::new(String::new(), String::new(), false),
            pty: Arc::clone(&pty),
            #[cfg(all(test, unix))]
            first: (cols, rows),
        };
        let updates = own.catch_up();
        own.pane.insert = true;
        own.pane.sent.set((cols, rows));
        Ok((own, Listener { pty, updates }))
    }

    /// Takes the whole screen, and what changes after it.
    fn catch_up(&mut self) -> Receiver<Arc<Update>> {
        let (screen, updates) = self.pty.attach();
        self.pane.apply(
            TermEvent::Attached {
                session: String::new(),
                result: Ok(Attached {
                    status: String::new(),
                    screen: Some(Box::new(screen)),
                    subscription: Some(STREAM),
                    watch_only: false,
                }),
            },
            &mut Next::default(),
        );
        updates
    }

    /// Shows what the program drew.
    pub(crate) fn draw(&mut self, news: &[Arc<Update>]) {
        for update in news {
            let update = Box::new(Update::clone(update));
            self.pane.apply(
                TermEvent::Grid {
                    subscription: STREAM,
                    update,
                },
                &mut Next::default(),
            );
        }
    }

    /// The listener fell behind: starts it over from the screen as it is now.
    pub(crate) fn resume(&mut self, listener: &mut Listener) {
        listener.updates = self.catch_up();
    }

    /// Ends the program.
    pub(crate) fn kill(&self) {
        if let Err(e) = self.pty.kill() {
            tracing::warn!(%e, "can't end the editor");
        }
    }

    /// The pane, for the input method.
    pub(super) fn pane(&self) -> &TermPane {
        &self.pane
    }

    pub(super) fn pane_mut(&mut self) -> &mut TermPane {
        &mut self.pane
    }

    /// Whether the first frames gave it another size than it started with.
    #[cfg(all(test, unix))]
    pub(crate) fn resized(&self) -> bool {
        self.pane.sent.get() != self.first
    }

    /// The visible text.
    #[cfg(all(test, unix))]
    pub(crate) fn text(&self) -> String {
        self.pty.visible_text().join("\n")
    }

    /// Types `text`.
    pub(super) fn send(&mut self, text: &str) {
        self.pane.selection = None;
        self.report(text);
    }

    /// Sends what nobody typed.
    fn report(&self, text: &str) {
        // It fails only once the program has ended, which the listener hears of.
        let _gone = self.pty.write_input(text.as_bytes());
    }

    fn paste(&mut self, text: &str) {
        self.pane.selection = None;
        let _gone = self.pty.paste(text);
    }

    fn copy(&self) -> Option<String> {
        let (t, s) = self.pane.term.as_ref().zip(self.pane.selection)?;
        Some(s.text(t)).filter(|t| !t.is_empty())
    }

    /// The cell under the pointer, kept inside the screen.
    fn cell(&self, at: Point<Pixels>) -> Option<(usize, usize)> {
        let t = self.pane.term.as_ref()?;
        let g = self.pane.geom.get();
        if g.cell <= 0.0 || g.line <= 0.0 {
            return None;
        }
        let x = (f32::from(at.x - g.origin.x).max(0.0) / g.cell) as usize;
        let y = (f32::from(at.y - g.origin.y).max(0.0) / g.line) as usize;
        Some((
            x.min(usize::from(t.cols).saturating_sub(1)),
            y.min(usize::from(t.rows).saturating_sub(1)),
        ))
    }

    fn pos(&self, at: Point<Pixels>) -> Option<Pos> {
        let (col, row) = self.cell(at)?;
        Some(Pos {
            row: self.pane.geom.get().top + row,
            col,
        })
    }

    fn mouse(&mut self, act: MouseAct, at: Point<Pixels>, m: &gpui::Modifiers) {
        let Some(cell) = self.cell(at) else { return };
        if matches!(act, MouseAct::Move(_)) && self.pane.cell == Some(cell) {
            return;
        }
        self.pane.cell = Some(cell);
        match act {
            MouseAct::Press(b) => self.pane.held = Some(b),
            MouseAct::Release(_) => self.pane.held = None,
            _ => {}
        }
        if let Some(text) = input::mouse(act, cell, m, &self.pane.modes()) {
            self.report(&text);
        }
    }

    /// A button: the program's when it takes the mouse (Shift selects text anyway).
    fn mouse_down(&mut self, e: &MouseDownEvent) {
        if self.pane.mouse_to_program() && !e.modifiers.shift {
            self.pane.selection = None;
            let button = match e.button {
                MouseButton::Middle => 1,
                MouseButton::Right => 2,
                _ => 0,
            };
            self.mouse(MouseAct::Press(button), e.position, &e.modifiers);
        } else if e.button == MouseButton::Left
            && let Some(pos) = self.pos(e.position)
        {
            let whole = match (e.click_count, self.pane.term.as_ref()) {
                (2, Some(t)) => Selection::word(t, pos),
                (n, Some(t)) if n >= 3 => Selection::line(t, pos),
                _ => None,
            };
            self.pane.selection = Some(whole.unwrap_or(Selection {
                anchor: pos,
                head: pos,
            }));
        }
    }

    fn mouse_move(&mut self, e: &MouseMoveEvent) {
        if self.pane.held.is_some() || (self.pane.mouse_to_program() && e.pressed_button.is_none())
        {
            self.mouse(MouseAct::Move(self.pane.held), e.position, &e.modifiers);
        } else if e.pressed_button == Some(MouseButton::Left)
            && let Some(pos) = self.pos(e.position)
            && let Some(s) = self.pane.selection.as_mut()
        {
            s.head = pos;
        }
    }

    /// Answers whether a selection was finished.
    fn mouse_up(&mut self, e: &MouseUpEvent) -> bool {
        if let Some(b) = self.pane.held {
            self.mouse(MouseAct::Release(b), e.position, &e.modifiers);
            return false;
        }
        match self.pane.selection {
            Some(s) if s.anchor != s.head => true,
            _ => {
                self.pane.selection = None;
                false
            }
        }
    }

    fn wheel(&mut self, e: &ScrollEvent) {
        let line = self.pane.geom.get().line.max(1.0);
        let dy = f32::from(e.delta.pixel_delta(px(line)).y) / line;
        let lines = wheel_lines(&mut self.pane.wheel, dy);
        let modes = self.pane.modes();
        let one = match self.pane.wheel_to() {
            Wheel::Scrollback => None,
            Wheel::Reports => self
                .cell(e.position)
                .and_then(|at| input::mouse(MouseAct::Wheel(lines > 0), at, &e.modifiers, &modes)),
            Wheel::Arrows => Keystroke::parse(if lines > 0 { "up" } else { "down" })
                .ok()
                .and_then(|ks| input::encode(&ks, &modes)),
        };
        if let Some(one) = one.filter(|_| lines != 0) {
            let n = lines.unsigned_abs().min(MAX_WHEEL.unsigned_abs());
            self.report(&one.repeat(n));
        }
    }
}

impl TakoApp {
    /// A key for the embedded program; false only for keys the platform still has to handle.
    pub(crate) fn embedded_key(&mut self, ks: &Keystroke, cx: &mut Context<Self>) -> bool {
        let Some(e) = self.embedded_mut() else {
            return false;
        };
        let m = ks.modifiers;
        if clipboard(ks, "c") {
            self.embedded_copy(cx);
            return true;
        }
        if clipboard(ks, "v") || (m.shift && !m.control && !m.alt && ks.key == "insert") {
            if let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) {
                e.paste(&text);
            }
            return true;
        }
        if m.platform && matches!(ks.key.as_str(), "q" | "h" | "m" | "`") {
            return !cfg!(target_os = "macos");
        }
        let modes = e.pane.modes();
        if input::is_text(ks)
            && !input::reports_text(&modes)
            && (!cfg!(target_os = "linux") || e.pane.marked.is_some())
        {
            // The input method delivers it, as in a session's terminal.
            return false;
        }
        if let Some(text) = input::encode(ks, &modes) {
            e.send(&text);
            cx.notify();
        }
        true
    }

    fn embedded_copy(&mut self, cx: &mut Context<Self>) {
        if let Some(text) = self.embedded().and_then(Embedded::copy) {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
            self.toast("Copied".into(), cx);
        }
    }

    fn with_embedded(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut Embedded)) {
        if let Some(e) = self.embedded_mut() {
            f(e);
            cx.notify();
        }
    }

    /// The embedded program's screen; it takes the size of the room it gets.
    pub(crate) fn embedded_grid(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let e = self.embedded()?;
        // The input method types only into what has the focus.
        if !self.focus.is_focused(window) {
            window.focus(&self.focus, cx);
        }
        let t = &self.theme;
        let font_size = px(t.sizes.mono);
        let (mono, cell, line) = cell_size(t, window);
        let frame = Frame::new(&e.pane, &t.terminal);
        let geom = Rc::clone(&e.pane.geom);
        let sent = Rc::clone(&e.pane.sent);
        let pty = Arc::clone(&e.pty);
        let marked = e.pane.marked.clone();
        let entity = cx.entity();
        let focus = self.focus.clone();
        let down = cx.listener(|app, e: &MouseDownEvent, window: &mut Window, cx| {
            window.focus(&app.focus, cx);
            app.with_embedded(cx, |own| own.mouse_down(e));
        });
        let down = Rc::new(down);
        let up = Rc::new(cx.listener(|app, e: &MouseUpEvent, _: &mut Window, cx| {
            let mut selected = false;
            app.with_embedded(cx, |own| selected = own.mouse_up(e));
            if selected {
                app.embedded_copy(cx);
            }
        }));
        let mut grid = div()
            .id("embedded-terminal")
            .size_full()
            .p(px(PAD))
            .cursor_text();
        for button in [MouseButton::Left, MouseButton::Middle, MouseButton::Right] {
            let (down, up) = (Rc::clone(&down), Rc::clone(&up));
            grid = grid
                .on_mouse_down(button, move |e, w, cx| down(e, w, cx))
                .on_mouse_up(button, move |e, w, cx| up(e, w, cx));
        }
        Some(
            grid.on_mouse_move(cx.listener(|app, e: &MouseMoveEvent, _, cx| {
                app.with_embedded(cx, |own| own.mouse_move(e));
            }))
            .on_scroll(cx.listener(|app, e: &ScrollEvent, _, cx| {
                app.with_embedded(cx, |own| own.wheel(e));
            }))
            .child(
                canvas(
                    move |bounds, _, _| {
                        let cols = (f32::from(bounds.size.width) / cell).floor().max(1.0) as u16;
                        let rows = (f32::from(bounds.size.height) / line).floor().max(1.0) as u16;
                        if sent.get() != (cols, rows) {
                            sent.set((cols, rows));
                            if let Err(e) = pty.resize(cols, rows) {
                                tracing::warn!(%e, "can't resize the editor");
                            }
                        }
                    },
                    move |bounds, (), window, cx| {
                        geom.set(Geom {
                            origin: bounds.origin,
                            cell,
                            line,
                            top: frame.top,
                            width: f32::from(bounds.size.width),
                        });
                        let metrics = Metrics {
                            font: &mono,
                            size: font_size,
                            cell,
                            line,
                        };
                        let focused = focus.is_focused(window);
                        frame.paint(&metrics, bounds, focused, marked.as_deref(), window, cx);
                        window.handle_input(&focus, ElementInputHandler::new(bounds, entity), cx);
                    },
                )
                .size_full(),
            )
            .into_any_element(),
        )
    }
}
