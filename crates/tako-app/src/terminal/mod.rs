//! The terminal pane (step 7.6): one session's terminal on the Sessions screen, drawn from
//! takod's attach stream with the theme's mono font and terminal colours. It has a cursor,
//! mouse selection with copy and paste, scrollback, search, links and input-method typing,
//! and follows the pane's size. An attached pane has two modes: Normal, where keys are Tako's,
//! and Insert (`i`), where every key but ctrl-space goes to the program. The wheel scrolls back
//! through the output, or scrolls a full-screen program. A read-only pane (`W`) leaves the
//! program's keys and mouse alone. `q` detaches.

#[cfg(test)]
mod bench;
pub(crate) mod chrome;
pub(crate) mod embed;
mod input;
pub(crate) mod layout;
pub(crate) mod model;
pub(crate) mod sessions;

use std::cell::Cell;
use std::ops::Range;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, Bounds, ClipboardItem, Context, ElementInputHandler, EntityInputHandler, Font,
    Hsla, InteractiveElement as _, IntoElement, Keystroke, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, Pixels, Point, ScrollEvent, SharedString, StrikethroughStyle,
    Styled as _, TextAlign, TextRun, UTF16Selection, UnderlineStyle, Window, anchored, canvas,
    deferred, div, fill, point, px, size,
};
use tako_proto::session::SHELL_PREFIX;
use tako_pty::{Line, Modes, Mouse, Screen, Update as GridUpdate};

use self::input::MouseAct;
use self::model::{Hit, Pos, Selection, Term, flags};
use crate::app::TakoApp;
use crate::components::badge::Kbd;
use crate::components::hsla;
use crate::components::menu::{Menu, MenuItem};
use crate::connection::Request;
use crate::selection::SelectText as _;
use crate::shell::nav::Destination;
use crate::theme::Terminal as Palette;

/// Line height as a share of the font size.
const LINE_HEIGHT: f32 = 1.35;
/// Inner padding around the grid.
const PAD: f32 = 8.0;

/// A pane's call to takod.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum TermRequest {
    /// `session.attach`.
    Attach(String),
    /// `session.screen`: the scrollback the stream doesn't carry.
    Screen(String),
    /// `session.detach`.
    Detach {
        /// The session.
        session: String,
        /// Its grid subscription.
        subscription: u64,
    },
    /// `session.input`.
    Input {
        /// The session.
        session: String,
        /// What to type.
        text: String,
        /// A paste (bracketed when the program asked).
        paste: bool,
        /// Nobody typed it: a mouse report or a scroll.
        quiet: bool,
    },
    /// `session.stop`.
    Stop(String),
    /// `session.stop`, then `session.attach` (which starts it again).
    Restart(String),
    /// `session.resize`.
    Resize {
        /// The session.
        session: String,
        /// Columns.
        cols: u16,
        /// Rows.
        rows: u16,
    },
}

impl TermRequest {
    /// The session the call is about.
    #[must_use]
    pub(crate) fn session(&self) -> &str {
        match self {
            Self::Attach(s) | Self::Screen(s) | Self::Stop(s) | Self::Restart(s) => s,
            Self::Detach { session, .. }
            | Self::Input { session, .. }
            | Self::Resize { session, .. } => session,
        }
    }
}

/// What an attach answered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Attached {
    /// The session's status.
    pub(crate) status: String,
    /// Its screen now or as last saved.
    pub(crate) screen: Option<Box<Screen>>,
    /// The grid stream, for a live session.
    pub(crate) subscription: Option<u64>,
    /// Its worktree is gone: watch only.
    pub(crate) watch_only: bool,
}

/// What the connection reports for panes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum TermEvent {
    /// An attach's answer.
    Attached {
        /// The session.
        session: String,
        /// The answer, or why takod refused.
        result: Result<Attached, String>,
    },
    /// A damage update on a grid stream.
    Grid {
        /// The stream.
        subscription: u64,
        /// What changed.
        update: Box<GridUpdate>,
    },
    /// The stream fell behind; attaching again catches up.
    Lagged {
        /// The stream.
        subscription: u64,
    },
    /// The shell on the stream ended.
    Ended {
        /// The stream.
        subscription: u64,
    },
    /// A fresh screen with its scrollback.
    Screen {
        /// The session.
        session: String,
        /// The screen; none when nothing was ever saved.
        screen: Option<Box<Screen>>,
    },
    /// A stop's answer: the session's status, or why takod refused.
    Stopped {
        /// The session.
        session: String,
        /// Its status after the stop.
        result: Result<String, String>,
    },
    /// A call went through.
    Done,
    /// A call failed.
    Failed {
        /// The session.
        session: String,
        /// Why.
        error: String,
    },
}

/// Where the grid was last drawn, for the mouse and the input method.
#[derive(Debug, Clone, Copy, Default)]
struct Geom {
    /// Where column 0 is: left of the pane while it is panned.
    origin: Point<Pixels>,
    cell: f32,
    line: f32,
    top: usize,
    /// The width the pane has for the grid.
    width: f32,
}

/// The open pane.
#[derive(Debug)]
pub(crate) struct TermPane {
    /// The session's id.
    pub(crate) session: String,
    /// Its handle (`nova@SHOP-42`).
    pub(crate) handle: String,
    /// Its status, as attach said.
    pub(crate) status: String,
    /// The screen; none until attach answers.
    pub(crate) term: Option<Term>,
    /// The grid stream while live.
    pub(crate) subscription: Option<u64>,
    /// Read-only: the program gets no keys and no mouse, only the pane's size.
    pub(crate) watch: bool,
    /// Watch mode: the pane shows what the session did as a page, not its terminal.
    pub(crate) page: bool,
    /// The worktree is gone, so the session can only be watched.
    pub(crate) watch_only: bool,
    /// Insert mode: keys go to the program (after `i`, until ctrl-space).
    pub(crate) insert: bool,
    /// Whether the pane was read-only before its session ended.
    was_watch: bool,
    /// The session ended while you typed: keys are dropped until you pause, so the rest of a
    /// sentence doesn't run Tako's shortcuts.
    lost: Option<Instant>,
    /// Lines scrolled back from the bottom.
    pub(crate) scroll: usize,
    /// Part of a line the wheel or trackpad has moved so far.
    wheel: f32,
    /// When the screen was last asked for again, until it comes.
    reading: Option<Instant>,
    /// The mouse button the program was told is down.
    held: Option<u8>,
    /// The cell of the last mouse report.
    cell: Option<(usize, usize)>,
    /// The mouse selection.
    pub(crate) selection: Option<Selection>,
    /// The search box, while open, with its query.
    pub(crate) search: Option<String>,
    /// The highlighted search hit.
    pub(crate) hit: usize,
    /// What the input method is composing.
    pub(crate) marked: Option<String>,
    /// Why the last call failed.
    pub(crate) error: Option<String>,
    /// The pane wants the live stream: it attaches (which would start a session that has no
    /// program); otherwise it only reads the saved screen.
    pub(crate) live: bool,
    geom: Rc<Cell<Geom>>,
    /// How far the grid is moved left, in pixels: a session watched at its own size can be
    /// wider than the pane, and a sideways scroll shows the rest.
    pan: Rc<Cell<f32>>,
    sent: Rc<Cell<(u16, u16)>>,
}

impl TermPane {
    /// A pane for `session`, before attach answers.
    #[must_use]
    pub(crate) fn new(session: String, handle: String, watch: bool) -> Self {
        Self {
            session,
            handle,
            status: String::new(),
            term: None,
            subscription: None,
            watch,
            page: false,
            watch_only: false,
            insert: false,
            was_watch: watch,
            lost: None,
            scroll: 0,
            wheel: 0.0,
            reading: None,
            held: None,
            cell: None,
            selection: None,
            search: None,
            hit: 0,
            marked: None,
            error: None,
            live: true,
            geom: Rc::new(Cell::new(Geom::default())),
            pan: Rc::new(Cell::new(0.0)),
            sent: Rc::new(Cell::new((0, 0))),
        }
    }

    /// Whether the pane is one of your own shells, not an agent's session.
    #[must_use]
    pub(crate) fn shell(&self) -> bool {
        self.session.starts_with(SHELL_PREFIX)
    }

    /// Whether the pane shows an agent's session that has no program: its last screen is all
    /// there is here, and what it did before is on its page.
    #[must_use]
    pub(crate) fn over(&self) -> bool {
        !self.live && !self.shell()
    }

    /// The call that fills the pane: attach when live, else the saved screen.
    #[must_use]
    pub(crate) fn connect(&self) -> TermRequest {
        if self.live {
            TermRequest::Attach(self.session.clone())
        } else {
            TermRequest::Screen(self.session.clone())
        }
    }

    /// Whether keys go to the program.
    #[must_use]
    pub(crate) fn typing(&self) -> bool {
        self.insert && !self.watch && self.subscription.is_some()
    }

    /// Whether keys are still dropped because the session ended while you typed.
    #[must_use]
    pub(crate) fn lost(&self) -> bool {
        self.lost.is_some()
    }

    /// How much wider the grid is than the pane it was last drawn in, in pixels (0 when it
    /// fits).
    #[must_use]
    pub(crate) fn overflow(&self) -> f32 {
        let g = self.geom.get();
        let cols = self.term.as_ref().map_or(0.0, |t| f32::from(t.cols));
        if g.width <= 0.0 {
            return 0.0;
        }
        (cols * g.cell - g.width).max(0.0)
    }

    /// The search hits for the current query.
    #[must_use]
    pub(crate) fn hits(&self) -> Vec<Hit> {
        match (&self.term, &self.search) {
            (Some(t), Some(q)) => model::search(t, q),
            _ => Vec::new(),
        }
    }

    /// Watches the session read-only, or attaches: it gets the keys and the mouse again.
    pub(crate) fn set_watch(&mut self, on: bool) {
        self.watch = on;
        self.page = on;
        self.insert = false;
        self.marked = None;
        self.held = None;
    }

    /// Shows the session as a page, or its terminal again. A terminal that is read-only as it is
    /// stays so.
    pub(crate) fn show_page(&mut self, on: bool) {
        if self.watch_only || !self.live {
            self.was_watch = on;
            self.page = on;
        } else {
            self.set_watch(on);
        }
    }

    /// Whether the pane may send to the program: attached to a live session, not read-only.
    #[must_use]
    pub(crate) fn attached(&self) -> bool {
        !self.watch && self.subscription.is_some()
    }

    /// What the program asked of keys and the mouse.
    #[must_use]
    pub(crate) fn modes(&self) -> Modes {
        self.term.as_ref().map(|t| t.modes).unwrap_or_default()
    }

    /// Where the wheel goes. In Insert mode, and on a full-screen program, it is the program's
    /// when it takes the mouse; a full-screen program that doesn't gets arrow keys.
    #[must_use]
    fn wheel_to(&self) -> Wheel {
        let m = self.modes();
        if !self.attached() || self.scroll > 0 {
            Wheel::Scrollback
        } else if m.mouse != Mouse::Off && (self.insert || m.alt_screen) {
            Wheel::Reports
        } else if m.alt_screen && m.alternate_scroll {
            Wheel::Arrows
        } else {
            Wheel::Scrollback
        }
    }

    /// Whether clicks and drags are the program's: it asked for them, you type into it and
    /// nothing is scrolled back.
    #[must_use]
    fn mouse_to_program(&self) -> bool {
        self.typing() && self.scroll == 0 && self.modes().mouse != Mouse::Off
    }

    /// The session has no program any more: the pane keeps its last screen to read.
    pub(crate) fn ended(&mut self, status: String) {
        if self.typing() {
            self.lost = Some(Instant::now());
        }
        if self.subscription.is_some() {
            self.was_watch = self.watch;
        }
        self.status = status;
        self.subscription = None;
        self.live = false;
        self.watch = true;
        self.insert = false;
        self.marked = None;
        self.held = None;
        if let Some(t) = &mut self.term {
            t.modes = Modes::default();
        }
    }

    /// The session runs: the pane attaches, read-only when it was before.
    pub(crate) fn revive(&mut self) -> TermRequest {
        self.live = true;
        self.watch = self.was_watch;
        self.error = None;
        self.lost = None;
        self.connect()
    }

    /// Moves the scrollback by `lines` (up is more than 0). Answers whether the screen must be
    /// read again first, because lines are missing.
    fn scroll_by(&mut self, lines: isize) -> bool {
        let Some(t) = &self.term else { return false };
        let max = t.back().len();
        let stale = t.stale && !t.modes.alt_screen && self.subscription.is_some();
        self.scroll = self.scroll.min(max).saturating_add_signed(lines).min(max);
        if stale && lines > 0 {
            // Not at the bottom any more, whatever the fresh screen brings.
            self.scroll = self.scroll.max(1);
        }
        stale && (self.scroll > 0) && self.read_again()
    }

    /// Whether to ask for the screen now: not while an answer is on its way.
    fn read_again(&mut self) -> bool {
        if self.reading.is_some_and(|at| at.elapsed() < READ_EVERY) {
            return false;
        }
        self.reading = Some(Instant::now());
        true
    }

    /// Applies a pane event; answers whether the pane changed. `next` is what the pane has to
    /// ask takod for because of it.
    pub(crate) fn apply(&mut self, event: TermEvent, next: &mut Next) -> bool {
        match event {
            TermEvent::Attached { session, result } if session == self.session => {
                match result {
                    Ok(a) => {
                        self.status = a.status;
                        self.subscription = a.subscription;
                        self.live = a.subscription.is_some();
                        self.watch_only = a.watch_only;
                        if a.watch_only || a.subscription.is_none() {
                            self.watch = true;
                            self.insert = false;
                        }
                        self.term = a.screen.map(|s| {
                            if self.live {
                                Term::new(*s)
                            } else {
                                Term::saved(*s)
                            }
                        });
                        self.sent.set((0, 0));
                        self.reading = None;
                        self.held = None;
                        self.error = None;
                        self.clamp();
                    }
                    Err(e) => self.error = Some(e),
                }
                true
            }
            TermEvent::Grid {
                subscription,
                update,
            } if Some(subscription) == self.subscription => {
                let Some(t) = &mut self.term else {
                    *next = Next::Attach;
                    return true;
                };
                let moved = t.apply(&update);
                if t.modes.alt_screen {
                    self.scroll = 0;
                } else if self.scroll > 0 {
                    // What you read stays put while output goes on below it.
                    self.scroll += moved.added;
                }
                let stale = t.stale && !t.modes.alt_screen;
                self.shift(-(moved.trimmed as isize));
                if !stale {
                    self.clamp();
                } else if (self.scroll > 0 || self.search.is_some()) && self.read_again() {
                    *next = Next::Read;
                }
                true
            }
            TermEvent::Lagged { subscription } if Some(subscription) == self.subscription => {
                *next = Next::Attach;
                false
            }
            TermEvent::Screen { session, screen } if session == self.session => {
                self.reading = None;
                match (&mut self.term, screen) {
                    (Some(t), Some(s)) if self.subscription.is_some() => {
                        let by = t.refresh(*s);
                        self.shift(by);
                    }
                    (_, Some(s)) => self.term = Some(Term::saved(*s)),
                    _ => {}
                }
                self.clamp();
                true
            }
            TermEvent::Stopped { session, result } if session == self.session => {
                match result {
                    Ok(status) => {
                        self.ended(status);
                        self.error = None;
                    }
                    Err(e) => self.error = Some(e),
                }
                true
            }
            TermEvent::Failed { session, error } if session == self.session => {
                self.reading = None;
                self.error = Some(error);
                true
            }
            _ => false,
        }
    }

    /// Moves the selection by `by` lines, as the lines it names moved.
    fn shift(&mut self, by: isize) {
        if by == 0 {
            return;
        }
        if let Some(s) = &mut self.selection {
            s.anchor.row = s.anchor.row.saturating_add_signed(by);
            s.head.row = s.head.row.saturating_add_signed(by);
        }
    }

    fn clamp(&mut self) {
        let max = self.term.as_ref().map_or(0, |t| t.back().len());
        self.scroll = self.scroll.min(max);
    }
}

/// How often a pane that shows its scrollback reads the screen again while output floods past.
const READ_EVERY: Duration = Duration::from_millis(400);
/// How long typing must pause after its session ended before keys are Tako's again.
const LOST_PAUSE: Duration = Duration::from_millis(2000);
/// The most lines one wheel event scrolls a program by.
const MAX_WHEEL: isize = 60;

/// Where the wheel goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Wheel {
    /// The pane's own scrollback.
    Scrollback,
    /// The program, as mouse reports.
    Reports,
    /// The program, as arrow keys.
    Arrows,
}

/// Whole lines to scroll after the wheel moved `by` lines more. A trackpad sends a few pixels
/// at a time, so what is less than a line is kept in `rest` for the next event.
fn wheel_lines(rest: &mut f32, by: f32) -> isize {
    if by * *rest < 0.0 {
        // The other way: what was left over no longer counts.
        *rest = 0.0;
    }
    *rest += by;
    let lines = rest.trunc();
    *rest -= lines;
    lines as isize
}

/// Whether `ks` is the terminal's clipboard key for `key`: ⌘ on a Mac, Ctrl+Shift elsewhere
/// (Ctrl alone is the program's).
fn clipboard(ks: &Keystroke, key: &str) -> bool {
    let m = ks.modifiers;
    ks.key.eq_ignore_ascii_case(key)
        && !m.alt
        && ((m.platform && !m.control && !m.shift && cfg!(target_os = "macos"))
            || (m.control && m.shift && !m.platform))
}

/// A scroll key: up when `true`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Scroll {
    /// One line.
    Line(bool),
    /// Half a screen.
    Half(bool),
    /// A screen, less one line.
    Page(bool),
    /// To the oldest line, or back to the newest.
    End(bool),
}

fn sign(up: bool) -> isize {
    if up { 1 } else { -1 }
}

/// What a pane asks takod for after an event.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Next {
    /// Nothing.
    #[default]
    Nothing,
    /// Attach again: the stream fell behind.
    Attach,
    /// Read the screen: the scrollback misses lines.
    Read,
}

/// What the pane's right-click menu does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MenuAct {
    Copy,
    Paste,
    SelectAll,
    Clear,
}

impl TakoApp {
    pub(crate) fn term_send(&self, request: TermRequest) {
        if let Some(c) = &self.control {
            c.send(Request::Term(request));
        }
    }

    /// Whether the Sessions screen shows a pane.
    #[must_use]
    pub(crate) fn on_terminal(&self) -> bool {
        self.shell.destination == Destination::Sessions
    }

    /// Whether keys go to the pane's program.
    #[must_use]
    pub(crate) fn term_typing(&self) -> bool {
        self.on_terminal() && self.sessions.cur().is_some_and(TermPane::typing)
    }

    /// Opens `session`'s pane on the Sessions screen and focuses it (attach mode), or just
    /// focuses it when it is open already.
    pub(crate) fn open_terminal(
        &mut self,
        session: String,
        handle: String,
        cx: &mut Context<Self>,
    ) {
        self.open_pane(session, handle, false);
        self.go(Destination::Sessions, cx);
    }

    /// Opens a pane (attaching) or focuses the open one; saves the layout.
    pub(crate) fn open_pane(&mut self, session: String, handle: String, watch: bool) {
        self.open_pane_as(session, handle, watch, false);
    }

    /// [`Self::open_pane`]; `closed` when the session is one of an agent's earlier ones, which
    /// is read and never started.
    pub(crate) fn open_pane_as(
        &mut self,
        session: String,
        handle: String,
        watch: bool,
        closed: bool,
    ) {
        if let Some(i) = self.sessions.find(&session) {
            self.focus_pane(i);
        } else {
            let status = self
                .store
                .finder
                .rows
                .iter()
                .find(|r| r.id == session)
                .map(|r| r.status.clone())
                .or_else(|| closed.then(|| "closed".to_owned()));
            let mut p = TermPane::new(session, handle, watch);
            p.page = watch;
            // A session with no program is only read until it is resumed (r): attaching would
            // start it.
            p.live = status.as_deref().is_none_or(sessions::live);
            p.status = status.unwrap_or_default();
            if !p.live {
                p.watch = true;
            }
            self.term_send(p.connect());
            self.sessions.panes.push(p);
            self.focus_pane(self.sessions.panes.len() - 1);
        }
        self.sessions.save();
    }

    /// Detaches and closes pane `i`; saves the layout.
    pub(crate) fn close_pane(&mut self, i: usize) {
        if i >= self.sessions.panes.len() {
            return;
        }
        let p = self.sessions.panes.remove(i);
        if let Some(subscription) = p.subscription {
            self.term_send(TermRequest::Detach {
                session: p.session,
                subscription,
            });
        }
        let s = &mut self.sessions;
        if s.focus > i || s.focus >= s.panes.len() {
            s.focus = s.focus.saturating_sub(1);
        }
        if s.panes.len() < 2 {
            s.zoom = false;
        }
        s.save();
    }

    /// Detaches and closes the focused pane (q).
    pub(crate) fn close_terminal(&mut self, cx: &mut Context<Self>) {
        self.close_pane(self.sessions.focus);
        cx.notify();
    }

    /// Takes a pane event from the connection: to the pane it is about.
    pub(crate) fn term_event(&mut self, event: TermEvent, cx: &mut Context<Self>) {
        let target = match &event {
            TermEvent::Grid { subscription, .. }
            | TermEvent::Lagged { subscription }
            | TermEvent::Ended { subscription } => self
                .sessions
                .panes
                .iter()
                .position(|p| p.subscription == Some(*subscription)),
            TermEvent::Attached { session, .. }
            | TermEvent::Screen { session, .. }
            | TermEvent::Stopped { session, .. }
            | TermEvent::Failed { session, .. } => self.sessions.find(session),
            TermEvent::Done => None,
        };
        let Some(p) = target.and_then(|i| self.sessions.panes.get_mut(i)) else {
            return;
        };
        let over = matches!(
            event,
            TermEvent::Ended { .. } | TermEvent::Stopped { result: Ok(_), .. }
        );
        if over && p.shell() {
            // A shell that ended leaves nothing to resume: its pane goes, as a terminal's does.
            p.subscription = None;
            if let Some(i) = target {
                self.close_pane(i);
            }
            cx.notify();
            return;
        }
        let mut next = Next::Nothing;
        let changed = p.apply(event, &mut next);
        let session = p.session.clone();
        match next {
            Next::Nothing => {}
            Next::Read => self.term_send(TermRequest::Screen(session)),
            Next::Attach => {
                // The old stream ends first, or takod would go on sending both.
                if let Some(subscription) = p.subscription.take() {
                    self.term_send(TermRequest::Detach {
                        session: session.clone(),
                        subscription,
                    });
                }
                self.term_send(TermRequest::Attach(session));
            }
        }
        if changed {
            cx.notify();
        }
    }

    /// Attaches every pane again after the connection came back (their streams ended with it).
    pub(crate) fn term_reconnected(&mut self) {
        let calls: Vec<TermRequest> = self
            .sessions
            .panes
            .iter_mut()
            .map(|p| {
                p.subscription = None;
                p.connect()
            })
            .collect();
        for call in calls {
            self.term_send(call);
        }
    }

    /// `i`: Insert mode, where keys go to the session.
    pub(crate) fn term_insert(&mut self, cx: &mut Context<Self>) {
        let Some(p) = self.sessions.cur_mut() else {
            return;
        };
        if !p.attached() {
            let text = self.why_read_only();
            self.toast(text, cx);
            return;
        }
        p.insert = true;
        p.scroll = 0;
        p.selection = None;
        cx.notify();
    }

    /// Why the focused pane takes no typing, and what changes that.
    pub(crate) fn why_read_only(&self) -> String {
        let Some(p) = self.sessions.cur() else {
            return "Open a session first".into();
        };
        if p.watch_only {
            "This session's worktree is gone, so it can only be read".into()
        } else if p.subscription.is_none() && p.live {
            "Still attaching".into()
        } else if p.subscription.is_none() {
            format!(
                "This session isn't running. Press {} to resume it",
                self.keys_of("session.resume@terminal")
            )
        } else {
            format!(
                "This pane is in Watch mode. Press {} to attach",
                if p.shell() {
                    self.keys_of("pane.read_only@terminal")
                } else {
                    self.keys_of("session.watch@terminal")
                }
            )
        }
    }

    /// ctrl-space: back to Normal mode.
    pub(crate) fn term_leave(&mut self, cx: &mut Context<Self>) {
        if let Some(p) = self.sessions.cur_mut() {
            p.insert = false;
            p.marked = None;
            p.held = None;
            cx.notify();
        }
    }

    /// `w`: the agents on screen switch between Attach and Watch, by the focused one.
    pub(crate) fn panes_watch_key(&mut self, cx: &mut Context<Self>) {
        let on = match self.sessions.cur().filter(|p| !p.shell()) {
            Some(p) => !p.page,
            // With no pane open, the one that opens is watched.
            None => {
                self.sessions.panes.is_empty()
                    || self.sessions.panes.iter().any(|p| !p.shell() && !p.page)
            }
        };
        self.panes_watch(on, cx);
    }

    /// Watches every agent on screen read-only (`on`), or attaches to them all. The panes, their
    /// layout, the focus and what is scrolled back stay; so do your own shells. With no pane open
    /// the selected session's opens. A session that isn't running reads the same way.
    pub(crate) fn panes_watch(&mut self, on: bool, cx: &mut Context<Self>) {
        if self.sessions.panes.is_empty() {
            match self.selected_row() {
                Some((id, handle)) => self.open_pane(id, handle, on),
                None => self.toast("No session to watch yet".into(), cx),
            }
            cx.notify();
            return;
        }
        let (mut agents, mut changed) = (0, 0);
        for p in self.sessions.panes.iter_mut().filter(|p| !p.shell()) {
            agents += 1;
            changed += usize::from(p.page != on);
            p.show_page(on);
        }
        if agents == 0 {
            let text = format!(
                "Only agents have a Watch mode. Press {} to make this terminal read-only",
                self.keys_of("pane.read_only@terminal")
            );
            self.toast(text, cx);
            return;
        }
        self.sessions.save();
        if changed > 0 {
            let who = if agents == 1 {
                String::new()
            } else {
                format!(" {agents} agents")
            };
            let key = self.keys_of("session.watch@terminal");
            let text = match (on, agents) {
                (true, _) => format!("Watching{who}. Press {key} for the terminal"),
                (false, 1) => "Back to the terminal".to_owned(),
                (false, _) => format!("Back to the terminals of{who}"),
            };
            self.toast(text, cx);
        }
        cx.notify();
    }

    /// `W`: switches the focused pane alone between watching and attaching.
    pub(crate) fn term_toggle_watch(&mut self, cx: &mut Context<Self>) {
        let Some(p) = self.sessions.cur_mut() else {
            return;
        };
        if p.watch_only || p.subscription.is_none() {
            if p.shell() {
                let text = self.why_read_only();
                self.toast(text, cx);
                return;
            }
            // Its terminal is read-only as it is: only what the pane shows changes.
            p.page = !p.page;
        } else {
            let on = if p.shell() { !p.watch } else { !p.page };
            p.set_watch(on);
        }
        let text = match (p.shell(), p.page, p.watch) {
            (false, true, _) => "Watching this pane",
            (true, _, true) => "This terminal is read-only",
            (false, false, false) | (true, _, false) => "Attached",
            (false, false, true) => "Back to its terminal, read-only",
        };
        self.sessions.save();
        self.toast(text.into(), cx);
    }

    /// `/`: opens the search box.
    pub(crate) fn term_search(&mut self, cx: &mut Context<Self>) {
        let Some(p) = self.sessions.cur_mut() else {
            return;
        };
        p.search = Some(String::new());
        p.hit = 0;
        p.insert = false;
        let session = p.session.clone();
        self.term_send(TermRequest::Screen(session));
        cx.notify();
    }

    /// Copies the selection.
    pub(crate) fn term_copy(&mut self, cx: &mut Context<Self>) {
        let Some(p) = self.sessions.cur() else { return };
        let Some(text) = p
            .term
            .as_ref()
            .zip(p.selection)
            .map(|(t, s)| s.text(t))
            .filter(|t| !t.is_empty())
        else {
            return;
        };
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.toast("Copied".into(), cx);
    }

    /// Selects everything in the focused pane, scrollback included.
    pub(crate) fn term_select_all(&mut self, cx: &mut Context<Self>) {
        if let Some(p) = self.sessions.cur_mut() {
            p.selection = p.term.as_ref().and_then(Selection::all);
            cx.notify();
        }
    }

    /// Runs a pick from the pane's right-click menu.
    fn term_menu_pick(&mut self, act: MenuAct, cx: &mut Context<Self>) {
        self.sessions.menu = None;
        match act {
            MenuAct::Copy => self.term_copy(cx),
            MenuAct::Paste => self.term_paste(cx),
            MenuAct::SelectAll => self.term_select_all(cx),
            MenuAct::Clear => {
                if let Some(p) = self.sessions.cur_mut() {
                    p.selection = None;
                }
            }
        }
        cx.notify();
    }

    /// Pastes the clipboard into the session (attach mode).
    pub(crate) fn term_paste(&mut self, cx: &mut Context<Self>) {
        let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) else {
            return;
        };
        self.term_paste_text(&text, cx);
    }

    fn term_paste_text(&mut self, text: &str, cx: &mut Context<Self>) {
        if self.sessions.cur().is_some_and(TermPane::attached) {
            self.term_type(text, true, cx);
        } else {
            let text = self.why_read_only();
            self.toast(text, cx);
        }
    }

    /// Sends what nobody typed (a mouse report, a scroll) to pane `i`'s program.
    fn term_report(&self, i: usize, text: String) {
        if let Some(p) = self.sessions.panes.get(i).filter(|_| !text.is_empty()) {
            self.term_send(TermRequest::Input {
                session: p.session.clone(),
                text,
                paste: false,
                quiet: true,
            });
        }
    }

    /// Sends text to the session and follows the bottom again.
    fn term_type(&mut self, text: &str, paste: bool, cx: &mut Context<Self>) {
        let Some(p) = self.sessions.cur_mut() else {
            return;
        };
        p.scroll = 0;
        p.selection = None;
        // takod brackets a paste itself when the program asked for it.
        let text = text.to_owned();
        let session = p.session.clone();
        self.term_send(TermRequest::Input {
            session,
            text,
            paste,
            quiet: false,
        });
        cx.notify();
    }

    /// Scrolls pane `i` by `lines` (up is more than 0), at the cell under the pointer: its
    /// scrollback, or its full-screen program. `own` keeps it to the scrollback. Up from the last
    /// screen of a session that isn't running goes on in its page, in the same pane: a
    /// full-screen program leaves no scrollback.
    fn term_scroll(
        &mut self,
        i: usize,
        lines: isize,
        at: Option<(usize, usize)>,
        own: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(p) = self.sessions.panes.get_mut(i).filter(|_| lines != 0) else {
            return;
        };
        if lines > 0 && p.over() && p.term.as_ref().is_none_or(|t| t.back().is_empty()) {
            p.show_page(true);
            self.sessions.save();
            cx.notify();
            return;
        }
        let modes = p.modes();
        let one = match p.wheel_to() {
            _ if own => None,
            Wheel::Scrollback => None,
            Wheel::Reports => {
                let middle = p.term.as_ref().map_or((0, 0), |t| {
                    (usize::from(t.cols / 2), usize::from(t.rows / 2))
                });
                input::mouse(
                    MouseAct::Wheel(lines > 0),
                    at.unwrap_or(middle),
                    &gpui::Modifiers::default(),
                    &modes,
                )
            }
            Wheel::Arrows => {
                let key = if lines > 0 { "up" } else { "down" };
                Keystroke::parse(key)
                    .ok()
                    .and_then(|ks| input::encode(&ks, &modes))
            }
        };
        if let Some(one) = one {
            let n = lines.unsigned_abs().min(MAX_WHEEL.unsigned_abs());
            self.term_report(i, one.repeat(n));
            return;
        }
        if p.scroll_by(lines) {
            let session = p.session.clone();
            self.term_send(TermRequest::Screen(session));
        }
        cx.notify();
    }

    /// Normal mode's scroll keys, on the focused pane.
    pub(crate) fn term_scroll_key(&mut self, by: Scroll, cx: &mut Context<Self>) {
        if self.wref().is_some() {
            // The pane shows its page: the keys scroll what is on show.
            let sign = |up: bool| if up { -1 } else { 1 };
            match by {
                Scroll::Line(up) => self.watch_move(sign(up), cx),
                Scroll::Half(up) => self.watch_move(sign(up) * crate::watch::HALF, cx),
                Scroll::Page(up) => self.watch_move(sign(up) * crate::watch::PAGE, cx),
                Scroll::End(true) => self.watch_move(crate::keys::FIRST, cx),
                Scroll::End(false) => self.watch_latest(cx),
            }
            return;
        }
        let i = self.sessions.focus;
        let Some(p) = self.sessions.cur() else { return };
        let rows = p
            .term
            .as_ref()
            .map_or(24, |t| isize::try_from(t.rows.max(2)).unwrap_or(24));
        let far = isize::try_from(p.term.as_ref().map_or(0, |t| t.back().len())).unwrap_or(0);
        let ends = p.wheel_to() == Wheel::Scrollback;
        let lines = match by {
            Scroll::Line(up) => sign(up),
            Scroll::Half(up) => sign(up) * (rows / 2).max(1),
            Scroll::Page(up) => sign(up) * (rows - 1),
            // A full-screen program has no top or bottom Tako knows of.
            Scroll::End(_) if !ends => return,
            // Already at the oldest line of a session that is over: its page has its own keys.
            Scroll::End(true) if far == 0 && p.over() => return,
            Scroll::End(true) => far.max(1),
            Scroll::End(false) => -isize::try_from(p.scroll).unwrap_or(isize::MAX),
        };
        self.term_scroll(i, lines, None, false, cx);
    }

    fn term_jump_to_hit(&mut self, step: isize) {
        let Some(p) = self.sessions.cur_mut() else {
            return;
        };
        let hits = p.hits();
        if hits.is_empty() {
            return;
        }
        let n = hits.len();
        p.hit = (p.hit as isize + step).rem_euclid(n as isize) as usize;
        let row = hits[p.hit].at.row;
        if let Some(t) = &p.term {
            let bottom = t.back().len();
            // Scroll so the hit's line is on screen.
            p.scroll = bottom.saturating_sub(row.min(bottom));
        }
    }

    /// The search box's text was replaced: goes to its first hit.
    pub(crate) fn term_search_again(&mut self) {
        if let Some(p) = self.sessions.cur_mut() {
            p.hit = 0;
        }
        self.term_jump_to_hit(0);
    }

    fn term_search_key(&mut self, ks: &Keystroke, cx: &mut Context<Self>) -> bool {
        let Some(p) = self.sessions.cur_mut() else {
            return false;
        };
        let Some(q) = &mut p.search else { return false };
        let m = ks.modifiers;
        match ks.key.as_str() {
            "escape" => p.search = None,
            "enter" if m.shift => self.term_jump_to_hit(-1),
            "enter" => self.term_jump_to_hit(1),
            "backspace" => {
                q.pop();
                p.hit = 0;
            }
            _ if input::is_text(ks) => {
                q.push_str(ks.key_char.as_deref().unwrap_or_default());
                p.hit = 0;
                self.term_jump_to_hit(0);
            }
            _ => return false,
        }
        cx.notify();
        true
    }

    /// The pane's keys ahead of the bindings: the search box; in Insert mode every key; in
    /// Normal mode copying, scrolling and dropping the selection.
    pub(crate) fn terminal_key(&mut self, ks: &Keystroke, cx: &mut Context<Self>) -> bool {
        if !self.on_terminal() {
            return false;
        }
        if self.sessions.menu.take().is_some() {
            cx.notify();
            if ks.key == "escape" {
                return true;
            }
        }
        if self.term_typing() {
            return self.term_insert_key(ks, cx);
        }
        if let Some(p) = self.sessions.cur_mut()
            && let Some(at) = p.lost
        {
            if at.elapsed() < LOST_PAUSE {
                p.lost = Some(Instant::now());
                return true;
            }
            p.lost = None;
        }
        if self.sessions.cur().is_some_and(|p| p.search.is_some()) {
            return self.term_search_key(ks, cx);
        }
        let m = ks.modifiers;
        let key = ks.key.as_str();
        // On the buttons Enter is theirs, whatever the preset binds it to.
        if key == "enter" && !m.modified() && self.sessions.zone == sessions::Zone::Modes {
            self.session_mode_open(cx);
            return true;
        }
        if clipboard(ks, "a") {
            self.term_select_all(cx);
            return true;
        }
        let selected = self.sessions.cur().is_some_and(|p| p.selection.is_some());
        if selected && clipboard(ks, "c") {
            self.term_copy(cx);
            return true;
        }
        if m.shift && !m.control && (key == "pageup" || key == "pagedown") {
            self.term_scroll_key(Scroll::Page(key == "pageup"), cx);
            return true;
        }
        if key == "escape" && selected {
            if let Some(p) = self.sessions.cur_mut() {
                p.selection = None;
            }
            cx.notify();
            return true;
        }
        false
    }

    /// A key in Insert mode. Everything is the program's but the way out (ctrl-space) and what
    /// a terminal window keeps for itself: copy and paste, and on a Mac the system's own ⌘ keys.
    /// Tako's shortcuts never run. False only for keys the platform still has to handle: text
    /// for its input method, and those ⌘ keys.
    fn term_insert_key(&mut self, ks: &Keystroke, cx: &mut Context<Self>) -> bool {
        if self.keymap.is_bound(ks, "terminal", "terminal.leave") {
            self.term_leave(cx);
            return true;
        }
        let m = ks.modifiers;
        if clipboard(ks, "c") {
            // Without a selection it does nothing: as ctrl-c it would interrupt the agent.
            self.term_copy(cx);
            return true;
        }
        if clipboard(ks, "v") || (m.shift && !m.control && !m.alt && ks.key == "insert") {
            self.term_paste(cx);
            return true;
        }
        if m.platform && ks.key == "a" && cfg!(target_os = "macos") {
            self.term_select_all(cx);
            return true;
        }
        if m.platform && matches!(ks.key.as_str(), "q" | "h" | "m" | "`") {
            return !cfg!(target_os = "macos");
        }
        let modes = self.sessions.cur().map(TermPane::modes).unwrap_or_default();
        if input::is_text(ks) && !input::reports_text(&modes) {
            let composing = self.sessions.cur().is_some_and(|p| p.marked.is_some());
            if !cfg!(target_os = "linux") || composing {
                // The input method delivers it (replace_text_in_range), composed or not.
                return false;
            }
            // On Linux the key already holds what it types (dead keys and Compose included),
            // and going around the input handler loses nothing typed before the first frame.
        }
        if let Some(text) = input::encode(ks, &modes) {
            self.term_type(&text, false, cx);
        }
        true
    }

    /// The pane's right-click menu at `at`: Copy, Paste, Select All, Clear Selection.
    fn term_menu(&self, at: Point<Pixels>, p: &TermPane, cx: &mut Context<Self>) -> AnyElement {
        let (copy, paste, all) = if cfg!(target_os = "macos") {
            ("⌘C", "⌘V", "⌘A")
        } else {
            ("⌃⇧C", "⌃⇧V", "⌃⇧A")
        };
        let selected = p.selection.is_some_and(|s| s.anchor != s.head);
        let mut acts: Vec<(MenuItem, MenuAct)> = Vec::new();
        if selected {
            acts.push((MenuItem::with_shortcut("Copy", copy), MenuAct::Copy));
        }
        if p.typing() {
            acts.push((MenuItem::with_shortcut("Paste", paste), MenuAct::Paste));
        }
        acts.push((
            MenuItem::with_shortcut("Select All", all),
            MenuAct::SelectAll,
        ));
        if selected {
            acts.push((MenuItem::action("Clear Selection"), MenuAct::Clear));
        }
        let (items, acts): (Vec<_>, Vec<_>) = acts.into_iter().unzip();
        let this = cx.entity().downgrade();
        let menu = Menu::new(&self.theme, items).on_pick(move |i, _, cx| {
            if let Some(act) = acts.get(i).copied() {
                let _gone = this.update(cx, |app, cx| app.term_menu_pick(act, cx));
            }
        });
        deferred(
            anchored().position(at).snap_to_window().child(
                div()
                    .id("terminal-menu")
                    .occlude()
                    .on_mouse_down_out(cx.listener(|app, _, _, cx| {
                        app.sessions.menu = None;
                        cx.notify();
                    }))
                    .child(menu),
            ),
        )
        .with_priority(1)
        .into_any_element()
    }

    fn term_pos(&self, at: Point<Pixels>) -> Option<Pos> {
        let p = self.sessions.cur()?;
        let g = p.geom.get();
        if g.cell <= 0.0 || g.line <= 0.0 {
            return None;
        }
        let x = f32::from(at.x - g.origin.x).max(0.0);
        let y = f32::from(at.y - g.origin.y).max(0.0);
        Some(Pos {
            row: g.top + (y / g.line) as usize,
            col: (x / g.cell) as usize,
        })
    }

    /// The cell of the focused pane's screen under the pointer, kept inside it.
    fn term_cell(&self, i: usize, at: Point<Pixels>) -> Option<(usize, usize)> {
        let p = self.sessions.panes.get(i)?;
        let t = p.term.as_ref()?;
        let g = p.geom.get();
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

    /// Reports `act` to the focused pane's program, when it asked for it.
    fn term_mouse(&mut self, act: MouseAct, at: Point<Pixels>, m: &gpui::Modifiers) {
        let i = self.sessions.focus;
        let Some(cell) = self.term_cell(i, at) else {
            return;
        };
        let Some(p) = self.sessions.cur_mut() else {
            return;
        };
        if matches!(act, MouseAct::Move(_)) && p.cell == Some(cell) {
            return;
        }
        p.cell = Some(cell);
        match act {
            MouseAct::Press(b) => p.held = Some(b),
            MouseAct::Release(_) => p.held = None,
            _ => {}
        }
        if let Some(text) = input::mouse(act, cell, m, &p.modes()) {
            self.term_report(i, text);
        }
    }

    fn term_mouse_down(&mut self, e: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        let Some(pos) = self.term_pos(e.position) else {
            return;
        };
        self.sessions.menu = None;
        let Some(p) = self.sessions.cur_mut() else {
            return;
        };
        if e.modifiers.secondary(cx)
            && let Some(url) = p
                .term
                .as_ref()
                .and_then(|t| t.row(pos.row))
                .and_then(|l| model::link_at(l, pos.col))
        {
            cx.open_url(&url);
            return;
        }
        // Shift selects text even when the program takes the mouse, as in any terminal.
        if p.mouse_to_program() && !e.modifiers.shift {
            p.selection = None;
            self.term_mouse(MouseAct::Press(0), e.position, &e.modifiers);
            cx.notify();
            return;
        }
        let picked = match (e.click_count, p.term.as_ref()) {
            (2, Some(t)) => Selection::word(t, pos),
            (n, Some(t)) if n >= 3 => Selection::line(t, pos),
            _ => None,
        };
        if let Some(sel) = picked {
            p.selection = Some(sel);
            self.term_copy(cx);
        } else {
            p.selection = Some(Selection {
                anchor: pos,
                head: pos,
            });
        }
        cx.notify();
    }

    /// The middle button: the program's when it takes the mouse, else it pastes the primary
    /// selection, where there is one (Linux).
    fn term_middle_down(&mut self, e: &MouseDownEvent, cx: &mut Context<Self>) {
        if self.sessions.cur().is_some_and(TermPane::mouse_to_program) && !e.modifiers.shift {
            self.term_mouse(MouseAct::Press(1), e.position, &e.modifiers);
            return;
        }
        #[cfg(any(target_os = "linux", target_os = "freebsd"))]
        if self.term_typing()
            && let Some(text) = cx.read_from_primary().and_then(|c| c.text())
        {
            self.term_paste_text(&text, cx);
        }
        cx.notify();
    }

    fn term_mouse_move(&mut self, i: usize, e: &MouseMoveEvent, cx: &mut Context<Self>) {
        if i != self.sessions.focus {
            return;
        }
        let Some(p) = self.sessions.cur() else { return };
        if p.held.is_some() || (p.mouse_to_program() && e.pressed_button.is_none()) {
            let held = p.held;
            self.term_mouse(MouseAct::Move(held), e.position, &e.modifiers);
            return;
        }
        if e.pressed_button != Some(MouseButton::Left) || p.selection.is_none() {
            return;
        }
        let Some(pos) = self.term_pos(e.position) else {
            return;
        };
        if let Some(s) = self.sessions.cur_mut().and_then(|p| p.selection.as_mut())
            && s.head != pos
        {
            s.head = pos;
            cx.notify();
        }
    }

    fn term_mouse_up(&mut self, e: &MouseUpEvent, cx: &mut Context<Self>) {
        if let Some(b) = self.sessions.cur().and_then(|p| p.held) {
            self.term_mouse(MouseAct::Release(b), e.position, &e.modifiers);
            return;
        }
        if e.button != MouseButton::Left || e.click_count > 1 {
            // A double or triple click already selected and copied.
            return;
        }
        let selected = self
            .sessions
            .cur()
            .and_then(|p| p.selection)
            .is_some_and(|s| s.anchor != s.head);
        if selected {
            // A finished selection is copied.
            self.term_copy(cx);
        } else if let Some(p) = self.sessions.cur_mut()
            && p.selection.take().is_some()
        {
            cx.notify();
        }
    }

    /// The wheel or a trackpad over pane `i`, whichever pane has the focus.
    fn term_wheel(&mut self, i: usize, e: &ScrollEvent, cx: &mut Context<Self>) {
        let at = self.term_cell(i, e.position);
        let Some(p) = self.sessions.panes.get_mut(i) else {
            return;
        };
        let line = p.geom.get().line.max(1.0);
        let moved = e.delta.pixel_delta(px(line));
        // Sideways: the rest of a grid wider than its pane.
        let room = p.overflow();
        if room > 0.0 && f32::from(moved.x).abs() > f32::from(moved.y).abs() {
            p.pan
                .set((p.pan.get() - f32::from(moved.x)).clamp(0.0, room));
            cx.notify();
            return;
        }
        let dy = f32::from(moved.y) / line;
        let lines = wheel_lines(&mut p.wheel, dy);
        self.term_scroll(i, lines, at, e.modifiers.shift, cx);
    }

    /// Whether there is no session to show, open or listed.
    pub(crate) fn no_sessions(&self) -> bool {
        self.sessions.cur().is_none() && self.store.finder.rows.is_empty()
    }

    /// The Sessions screen with its pane, or how to open one.
    pub(crate) fn terminal_view(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = std::sync::Arc::clone(&self.theme);
        if self.no_sessions() {
            return crate::components::feedback::StateView::empty(
                &t,
                "No sessions yet",
                "Each agent works in its own terminal. They open here once a task runs.",
            )
            .action(self.first_step(cx))
            .into_any_element();
        }
        let c = &t.c;
        let room = window.viewport_size();
        let fit = chrome::Fit::of(room.width.into(), room.height.into(), self.sides_width());
        self.sessions.tall = f32::from(room.height) > f32::from(room.width) * 1.1;
        let strip = self.session_strip(fit, cx);
        let bar = (!fit.tiny || self.sessions.zone == sessions::Zone::Modes)
            .then(|| self.sessions_toolbar(fit, cx));
        let Some(p) = self.sessions.cur() else {
            return div()
                .flex()
                .flex_col()
                .size_full()
                .child(strip)
                .children(bar)
                .child(div().flex_1().min_h_0().child(
                    crate::components::feedback::StateView::empty(
                        &t,
                        "No pane open",
                        crate::shell::actions::key(
                            "Pick a session above and press Enter, or open one from ⌘K.",
                            "Pick a session above and press Enter, or open one from ⌃P.",
                        ),
                    ),
                ))
                .into_any_element();
        };
        let hint = |keys: &str, what: &str| {
            div()
                .flex()
                .items_center()
                .gap_1()
                .child(Kbd::new(&t, keys.to_owned()))
                .child(div().text_color(hsla(c.fg3)).child(what.to_owned()))
        };
        let insert_key = self
            .key_hint("terminal.insert@terminal")
            .unwrap_or_else(|| "i".into());
        let leave_key = self
            .key_hint("terminal.leave@terminal")
            .unwrap_or_else(|| "⌃Space".into());
        let watch_key = if p.shell() {
            self.keys_of("pane.read_only@terminal")
        } else {
            self.keys_of("session.watch@terminal")
        };
        let detach_key = self
            .key_hint("pane.detach@terminal")
            .unwrap_or_else(|| "x".into());
        let search_key = self
            .key_hint("terminal.search@terminal")
            .unwrap_or_else(|| "/".into());
        let typing = p.typing();
        // Room for the keys' words in this window: the most used first.
        let room = f32::from(room.width);
        let hints = if typing {
            div()
                .flex()
                .flex_none()
                .gap_3()
                .child(hint(&leave_key, "Normal mode"))
        } else {
            div()
                .flex()
                .flex_none()
                .gap_3()
                .when(p.attached(), |d| d.child(hint(&insert_key, "insert")))
                .when(
                    p.over() || (!p.watch_only && p.subscription.is_some()),
                    |d| {
                        d.child(hint(
                            &watch_key,
                            match (p.page || (p.watch && !p.over()), p.shell()) {
                                (true, _) => "attach",
                                (false, true) => "read-only",
                                (false, false) => "watch",
                            },
                        ))
                    },
                )
                .when(room > 620.0, |d| {
                    d.child(hint(&search_key, "search"))
                        .child(hint(&detach_key, "detach"))
                })
        };
        let hits = p.hits();
        let search = p.search.clone().map(|q| {
            let count = if hits.is_empty() {
                if q.is_empty() {
                    String::new()
                } else {
                    "No matches".to_owned()
                }
            } else {
                format!("{} of {}", p.hit.min(hits.len() - 1) + 1, hits.len())
            };
            div()
                .flex()
                .items_center()
                .gap_3()
                .px_3()
                .py_1()
                .border_b_1()
                .border_color(hsla(c.line))
                .text_size(px(t.sizes.small))
                .child(div().text_color(hsla(c.fg3)).child("Find"))
                .child(
                    div()
                        .flex_1()
                        .font(t.fonts.mono.clone())
                        .child(format!("{q}▏")),
                )
                .child(div().text_color(hsla(c.fg3)).child(count))
                .child(hint("↵", "next"))
                .child(hint("⇧↵", "previous"))
                .child(hint("esc", "close"))
        });
        let footer = if let Some(e) = &p.error {
            Some((e.clone(), c.red))
        } else if p.typing() {
            Some((format!("INSERT · every key goes to {}", p.handle), c.green))
        } else if p.page && !p.shell() {
            Some((
                format!(
                    "WATCH · reading {}: {} filter, {} search, {} copy, {} next failure",
                    p.handle,
                    self.page_hint("watch.pick_kinds"),
                    self.page_hint("watch.search"),
                    self.page_hint("watch.copy_entry"),
                    self.page_hint("watch.next_failed"),
                ),
                c.fg3,
            ))
        } else if p.watch_only {
            Some((
                "Read-only: this session's worktree is gone.".to_owned(),
                c.fg3,
            ))
        } else if p.status == "closed" {
            Some(("This session is closed.".to_owned(), c.fg3))
        } else if !p.live && p.subscription.is_none() {
            let resume = self
                .key_hint("session.resume@terminal")
                .unwrap_or_else(|| "r".into());
            Some((
                format!(
                    "This session isn't running. Press {watch_key} or scroll up to read it, {resume} to resume it"
                ),
                c.fg3,
            ))
        } else if p.watch {
            Some((
                "WATCH · read-only: the agent gets no keys or clicks".to_owned(),
                c.fg3,
            ))
        } else if p.subscription.is_none() {
            Some((format!("Attaching to {}…", p.handle), c.fg3))
        } else {
            Some(("NORMAL · keys are Tako's".to_owned(), c.fg3))
        };
        let shell = p.shell();
        let grid = self.panes_view(window, cx);
        let (text, color) = footer.unwrap_or_default();
        let stop_key = self.keys_of("session.stop@terminal");
        let resume_key = self.keys_of("session.resume@terminal");
        let restart_key = self.keys_of("session.restart@terminal");
        let actions = div()
            .flex()
            .gap_3()
            .child(hint(&stop_key, if shell { "end" } else { "stop" }))
            .when(!shell, |d| d.child(hint(&resume_key, "resume")))
            .child(hint(&restart_key, "restart"));
        div()
            .flex()
            .flex_col()
            .size_full()
            .child(strip)
            .children(bar)
            .children(search)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .px(px(if fit.low { 4.0 } else { 12.0 }))
                    .pb(px(if fit.low { 2.0 } else { 8.0 }))
                    .child(grid),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .px(px(18.0))
                    .py(px(6.0))
                    .border_t_1()
                    .border_color(hsla(c.line))
                    .text_size(px(t.sizes.small))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(hsla(if text.is_empty() { c.fg3 } else { color }))
                            .child(text),
                    )
                    .child(hints)
                    .when(!typing && room > 860.0, |d| d.child(actions)),
            )
            .into_any_element()
    }

    fn terminal_grid(
        &mut self,
        i: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = std::sync::Arc::clone(&self.theme);
        let palette = t.terminal.clone();
        let mono = installed(&t.fonts.mono, window);
        let font_size = px(t.sizes.mono);
        let font_id = window.text_system().resolve_font(&mono);
        let cell = window
            .text_system()
            .advance(font_id, font_size, 'm')
            .map_or(t.sizes.mono * 0.6, |a| f32::from(a.width));
        let line = (t.sizes.mono * LINE_HEIGHT).round();
        let entity = cx.entity();
        let focus = self.focus.clone();
        let control = self.control.clone();
        let focused = self.focus.is_focused(window) && i == self.sessions.focus;
        let Some(p) = self.sessions.panes.get(i) else {
            return div().into_any_element();
        };
        let frame = Frame::new(p, &palette);
        let geom = Rc::clone(&p.geom);
        let pan = Rc::clone(&p.pan);
        let grid_cols = p.term.as_ref().map_or(0.0, |t| f32::from(t.cols));
        let sent = Rc::clone(&p.sent);
        let session = p.session.clone();
        let resizes = p.subscription.is_some();
        let typing = p.typing() && i == self.sessions.focus;
        let marked = p.marked.clone().filter(|_| typing);
        let menu = self
            .sessions
            .menu
            .filter(|_| i == self.sessions.focus)
            .map(|at| self.term_menu(at, p, cx));
        div()
            .id(("terminal", i))
            .size_full()
            .p(px(PAD))
            // The pane around it paints the background, so glass isn't tinted twice.
            .cursor_text()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |app, e: &MouseDownEvent, window, cx| {
                    if i != app.sessions.focus {
                        app.focus_pane(i);
                        cx.notify();
                    }
                    app.term_mouse_down(e, window, cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Middle,
                cx.listener(move |app, e: &MouseDownEvent, window, cx| {
                    window.focus(&app.focus, cx);
                    app.focus_pane(i);
                    app.term_middle_down(e, cx);
                }),
            )
            .on_mouse_move(cx.listener(move |app, e: &MouseMoveEvent, _, cx| {
                app.term_mouse_move(i, e, cx);
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|app, e: &MouseUpEvent, _, cx| app.term_mouse_up(e, cx)),
            )
            .on_mouse_up(
                MouseButton::Middle,
                cx.listener(|app, e: &MouseUpEvent, _, cx| app.term_mouse_up(e, cx)),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(move |app, e: &MouseUpEvent, _, cx| {
                    // Let go outside the pane: the program still hears of it.
                    if i == app.sessions.focus
                        && app.sessions.cur().is_some_and(|p| p.held.is_some())
                    {
                        app.term_mouse_up(e, cx);
                    }
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |app, e: &MouseDownEvent, window, cx| {
                    window.focus(&app.focus, cx);
                    app.focus_pane(i);
                    app.sessions.menu = Some(e.position);
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .on_scroll(cx.listener(move |app, e: &ScrollEvent, _, cx| {
                app.term_wheel(i, e, cx);
            }))
            .children(menu)
            .child(
                canvas(
                    move |bounds, _, _| {
                        let cols = (f32::from(bounds.size.width) / cell).floor().max(1.0) as u16;
                        let rows = (f32::from(bounds.size.height) / line).floor().max(1.0) as u16;
                        if resizes && sent.get() != (cols, rows) {
                            sent.set((cols, rows));
                            if let Some(c) = &control {
                                c.send(Request::Term(TermRequest::Resize {
                                    session: session.clone(),
                                    cols,
                                    rows,
                                }));
                            }
                        }
                    },
                    move |bounds, (), window, cx| {
                        // A grid wider than the pane is drawn moved left by its pan, and cut
                        // off at the pane's edges.
                        let width = f32::from(bounds.size.width);
                        let room = (grid_cols * cell - width).max(0.0);
                        let by = pan.get().clamp(0.0, room);
                        pan.set(by);
                        let mut moved = bounds;
                        moved.origin.x -= px(by);
                        moved.size.width += px(by);
                        geom.set(Geom {
                            origin: moved.origin,
                            cell,
                            line,
                            top: frame.top,
                            width,
                        });
                        window.with_content_mask(Some(gpui::ContentMask { bounds }), |window| {
                            frame.paint(
                                &Metrics {
                                    font: &mono,
                                    size: font_size,
                                    cell,
                                    line,
                                },
                                moved,
                                focused && typing,
                                marked.as_deref(),
                                window,
                                cx,
                            );
                        });
                        if typing {
                            window.handle_input(
                                &focus,
                                ElementInputHandler::new(bounds, entity.clone()),
                                cx,
                            );
                        }
                    },
                )
                .size_full(),
            )
            .into_any_element()
    }
}

/// The mono font with a family this machine has: the theme's, else its first installed
/// fallback. Some platforms' text systems swap a missing family for a proportional one, and a
/// grid needs every glyph a cell wide.
fn installed(font: &Font, window: &Window) -> Font {
    thread_local! {
        static NAMES: std::cell::OnceCell<Vec<String>> = const { std::cell::OnceCell::new() };
    }
    let family = NAMES.with(|n| {
        let names = n.get_or_init(|| window.text_system().all_font_names());
        let has = |f: &str| names.iter().any(|n| n == f);
        if has(&font.family) {
            return None;
        }
        font.fallbacks
            .as_ref()
            .and_then(|f| f.fallback_list().iter().find(|f| has(f)).cloned())
    });
    match family {
        Some(family) => Font {
            family: family.into(),
            ..font.clone()
        },
        None => font.clone(),
    }
}

/// The font and cell size the grid is drawn with.
struct Metrics<'a> {
    font: &'a Font,
    size: Pixels,
    cell: f32,
    line: f32,
}

/// One frame's worth of the pane, copied out for the paint closure.
pub(crate) struct Frame {
    /// The visible rows' runs.
    pub(crate) rows: Vec<Vec<model::Seg>>,
    /// The first line shown, of [`Term::total`].
    pub(crate) top: usize,
    /// The cursor's row on screen and column, when shown.
    pub(crate) cursor: Option<(usize, usize)>,
    selection: Option<Selection>,
    hits: Vec<Hit>,
    current: Option<usize>,
    links: Vec<(usize, usize, usize)>,
    /// While scrolled back: where the view starts and ends, as shares of everything.
    bar: Option<(f32, f32)>,
    palette: Palette,
}

impl Frame {
    /// The frame for a pane.
    #[must_use]
    pub(crate) fn new(p: &TermPane, palette: &Palette) -> Self {
        let Some(t) = &p.term else {
            return Self {
                rows: Vec::new(),
                top: 0,
                cursor: None,
                selection: None,
                hits: Vec::new(),
                current: None,
                links: Vec::new(),
                bar: None,
                palette: palette.clone(),
            };
        };
        let top = t.top(p.scroll);
        let count = usize::from(t.rows);
        let lines: Vec<&Line> = (top..top + count).filter_map(|i| t.row(i)).collect();
        let rows = lines.iter().map(|l| model::segments(l)).collect();
        let links = lines
            .iter()
            .enumerate()
            .flat_map(|(r, l)| {
                model::links(l)
                    .into_iter()
                    .map(move |k| (r, k.start, k.end))
            })
            .collect();
        let shown = t.back().len() + usize::from(t.cursor.line);
        let cursor = (t.cursor.visible && (top..top + count).contains(&shown))
            .then(|| (shown - top, usize::from(t.cursor.col)));
        let hits = p.hits();
        let current = (!hits.is_empty()).then(|| p.hit.min(hits.len() - 1));
        Self {
            rows,
            top,
            cursor,
            selection: p.selection,
            hits,
            current,
            links,
            bar: (p.scroll > 0 && t.total() > count).then(|| {
                let total = t.total() as f32;
                (top as f32 / total, (top + count) as f32 / total)
            }),
            palette: palette.clone(),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn paint(
        &self,
        m: &Metrics<'_>,
        bounds: Bounds<Pixels>,
        focused: bool,
        marked: Option<&str>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let lh = px(m.line);
        let at = |row: usize, col: usize| {
            point(
                bounds.origin.x + px(m.cell * col as f32),
                bounds.origin.y + px(m.line * row as f32),
            )
        };
        let quad = |window: &mut Window, row: usize, col: usize, cols: usize, color: Hsla| {
            window.paint_quad(fill(
                Bounds::new(at(row, col), size(px(m.cell * cols as f32), lh)),
                color,
            ));
        };
        let fg: Hsla = self.palette.foreground.into();
        for (r, segs) in self.rows.iter().enumerate() {
            for s in segs {
                if let (_, Some(bg)) = model::colors(&s.style, &self.palette) {
                    quad(window, r, s.col, s.cols(), bg);
                }
            }
            let abs = self.top + r;
            if let Some(sel) = self.selection {
                let (a, b) = sel.range();
                if a != b && (a.row..=b.row).contains(&abs) {
                    let from = if abs == a.row { a.col } else { 0 };
                    let to = if abs == b.row {
                        b.col + 1
                    } else {
                        usize::from(u16::MAX)
                    };
                    let end = to.min((f32::from(bounds.size.width) / m.cell) as usize + 1);
                    // The theme's bright blue, like a system text selection.
                    let mut c: Hsla = self.palette.ansi[12].into();
                    c.a = 0.42;
                    quad(window, r, from, end.saturating_sub(from), c);
                }
            }
            for (i, h) in self
                .hits
                .iter()
                .enumerate()
                .filter(|(_, h)| h.at.row == abs)
            {
                let mut c: Hsla = self.palette.ansi[3].into();
                c.a = if Some(i) == self.current { 0.7 } else { 0.35 };
                quad(window, r, h.at.col, h.cols, c);
            }
        }
        for (r, segs) in self.rows.iter().enumerate() {
            for s in segs.iter().filter(|s| !s.text.trim().is_empty()) {
                let (color, _) = model::colors(&s.style, &self.palette);
                let mut font = m.font.clone();
                if s.style.flags & flags::BOLD != 0 {
                    font = font.bold();
                }
                if s.style.flags & flags::ITALIC != 0 {
                    font = font.italic();
                }
                let linked = self
                    .links
                    .iter()
                    .any(|(lr, a, b)| *lr == r && s.col < *b && s.col + s.cols() > *a);
                let underline =
                    (s.style.flags & flags::UNDERLINE != 0 || linked).then_some(UnderlineStyle {
                        thickness: px(1.0),
                        color: Some(color),
                        wavy: false,
                    });
                let strikethrough =
                    (s.style.flags & flags::STRIKE != 0).then_some(StrikethroughStyle {
                        thickness: px(1.0),
                        color: Some(color),
                    });
                let run = TextRun {
                    len: s.text.len(),
                    font,
                    color,
                    background_color: None,
                    underline,
                    strikethrough,
                };
                let shaped = window.text_system().shape_line(
                    SharedString::from(s.text.clone()),
                    m.size,
                    &[run],
                    // Every glyph on its own cell (two for a wide run), whatever the font.
                    Some(px(m.cell * s.width() as f32)),
                );
                let _ = shaped.paint(at(r, s.col), lh, TextAlign::Left, None, window, cx);
            }
        }
        if let Some((from, to)) = self.bar {
            // A thin overlay scrollbar, like the system's.
            let h = f32::from(bounds.size.height);
            let long = ((to - from) * h).max(24.0);
            let y = (from * h).min(h - long);
            let mut c = fg;
            c.a = 0.35;
            window.paint_quad(
                fill(
                    Bounds::new(
                        point(
                            bounds.origin.x + bounds.size.width + px(PAD - 7.0),
                            bounds.origin.y + px(y),
                        ),
                        size(px(5.0), px(long)),
                    ),
                    c,
                )
                .corner_radii(px(2.5)),
            );
        }
        if let Some((row, col)) = self.cursor {
            let mut c: Hsla = self.palette.cursor.into();
            if !focused {
                c.a = 0.35;
            }
            quad(window, row, col, 1, c);
            // The character under a focused block cursor, in the background colour.
            let under = self.rows.get(row).and_then(|segs| {
                segs.iter().find_map(|s| {
                    let i = col.checked_sub(s.col)? / s.width();
                    (col < s.col + s.cols()).then(|| s.text.chars().nth(i))?
                })
            });
            if let Some(ch) = under.filter(|ch| focused && !ch.is_whitespace()) {
                let text = ch.to_string();
                let run = TextRun {
                    len: text.len(),
                    font: m.font.clone(),
                    color: self.palette.background.into(),
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                };
                let shaped =
                    window
                        .text_system()
                        .shape_line(SharedString::from(text), m.size, &[run], None);
                let _ = shaped.paint(at(row, col), lh, TextAlign::Left, None, window, cx);
            }
            if let Some(text) = marked.filter(|t| !t.is_empty()) {
                // What the input method is composing, underlined at the cursor.
                let run = TextRun {
                    len: text.len(),
                    font: m.font.clone(),
                    color: fg,
                    background_color: Some(self.palette.background.into()),
                    underline: Some(UnderlineStyle {
                        thickness: px(1.0),
                        color: Some(fg),
                        wavy: false,
                    }),
                    strikethrough: None,
                };
                let shaped = window.text_system().shape_line(
                    SharedString::from(text.to_owned()),
                    m.size,
                    &[run],
                    None,
                );
                let _ = shaped.paint(at(row, col), lh, TextAlign::Left, None, window, cx);
            }
        }
    }
}

impl TakoApp {
    /// The pane the input method types into: the editor's while a text field is open in one.
    fn input_pane(&self) -> Option<&TermPane> {
        match self.embedded() {
            Some(e) => Some(e.pane()),
            None => self.sessions.cur(),
        }
    }

    fn input_pane_mut(&mut self) -> Option<&mut TermPane> {
        // Asked first: a borrow returned from one arm would last through the other.
        if self.embedded().is_some() {
            self.embedded_mut().map(embed::Embedded::pane_mut)
        } else {
            self.sessions.cur_mut()
        }
    }
}

/// Typing through the platform's input method: text comes here, composed or not.
impl EntityInputHandler for TakoApp {
    fn text_for_range(
        &mut self,
        _range: Range<usize>,
        _adjusted: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        self.input_pane().and_then(|p| p.marked.clone())
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let len = self
            .input_pane()
            .and_then(|p| p.marked.as_ref())
            .map_or(0, |m| m.encode_utf16().count());
        Some(UTF16Selection {
            range: len..len,
            reversed: false,
        })
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        self.input_pane()
            .and_then(|p| p.marked.as_ref())
            .map(|m| 0..m.encode_utf16().count())
    }

    fn unmark_text(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if let Some(p) = self.input_pane_mut() {
            p.marked = None;
            cx.notify();
        }
    }

    fn replace_text_in_range(
        &mut self,
        _range: Option<Range<usize>>,
        text: &str,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(p) = self.input_pane_mut() {
            p.marked = None;
        }
        if text.is_empty() {
            return;
        }
        if let Some(e) = self.embedded_mut() {
            e.send(text);
            cx.notify();
        } else if self.term_typing() {
            self.term_type(text, false, cx);
        }
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        _range: Option<Range<usize>>,
        text: &str,
        _selected: Option<Range<usize>>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(p) = self.input_pane_mut() {
            p.marked = (!text.is_empty()).then(|| text.to_owned());
            cx.notify();
        }
    }

    fn bounds_for_range(
        &mut self,
        _range: Range<usize>,
        _element_bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        // The input method's window goes at the cursor.
        let p = self.input_pane()?;
        let t = p.term.as_ref()?;
        let g = p.geom.get();
        let row = t.back().len() + usize::from(t.cursor.line);
        let row = row.checked_sub(g.top)?;
        Some(Bounds::new(
            point(
                g.origin.x + px(g.cell * f32::from(t.cursor.col)),
                g.origin.y + px(g.line * row as f32),
            ),
            size(px(g.cell), px(g.line)),
        ))
    }

    fn character_index_for_point(
        &mut self,
        _point: Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use futures::channel::mpsc::UnboundedReceiver;
    use gpui::{Entity, TestAppContext, VisualTestContext};
    use tako_pty::Cursor;

    use super::model::tests::{line, screen, scrolled};
    use super::*;

    fn term_requests(asked: &mut UnboundedReceiver<Request>) -> Vec<TermRequest> {
        let mut out = Vec::new();
        while let Ok(r) = asked.try_recv() {
            if let Request::Term(t) = r {
                out.push(t);
            }
        }
        out
    }

    fn typed(asked: &mut UnboundedReceiver<Request>) -> String {
        term_requests(asked)
            .into_iter()
            .filter_map(|r| match r {
                TermRequest::Input { text, .. } => Some(text),
                _ => None,
            })
            .collect()
    }

    fn draw(cx: &mut VisualTestContext) {
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
    }

    fn attach(view: &Entity<TakoApp>, cx: &mut VisualTestContext, sub: Option<u64>) {
        view.update(cx, |app, cx| {
            app.term_event(
                TermEvent::Attached {
                    session: "s1".into(),
                    result: Ok(Attached {
                        status: "working".into(),
                        screen: Some(Box::new(screen(
                            &["$ make test", "ok: 3 passed"],
                            &["older output"],
                        ))),
                        subscription: sub,
                        watch_only: false,
                    }),
                },
                cx,
            );
        });
        draw(cx);
    }

    fn visible(view: &Entity<TakoApp>, cx: &mut VisualTestContext) -> Vec<String> {
        view.read_with(cx, |app, _| {
            app.sessions
                .cur()
                .and_then(|p| p.term.as_ref())
                .map(|t| t.lines.iter().map(Line::text).collect())
                .unwrap_or_default()
        })
    }

    /// A grid wider than the pane it was drawn in has that much to pan; one that fits has none.
    #[test]
    fn a_grid_wider_than_its_pane_can_be_panned() {
        let mut p = TermPane::new("s1".into(), "nova@SHOP-1".into(), false);
        p.term = Some(Term::new(screen(&["one"], &[])));
        let cols = f32::from(p.term.as_ref().unwrap().cols);
        assert!(p.overflow().abs() < f32::EPSILON, "not drawn yet");
        let geom = |width: f32| Geom {
            cell: 8.0,
            line: 16.0,
            width,
            ..Geom::default()
        };
        p.geom.set(geom(cols * 8.0 - 100.0));
        assert!((p.overflow() - 100.0).abs() < 0.01);
        p.geom.set(geom(cols * 8.0 + 40.0));
        assert!(p.overflow().abs() < f32::EPSILON);
    }

    /// The grid as drawn: the rows shown, the cursor, scrolling into the scrollback and the
    /// search hits.
    #[test]
    fn a_frame_shows_the_visible_rows_with_cursor_and_hits() {
        let mut p = TermPane::new("s1".into(), "nova@SHOP-1".into(), false);
        let mut s = screen(&["one", "two error", "three"], &["back error"]);
        s.cursor = Cursor {
            line: 1,
            col: 4,
            visible: true,
        };
        p.term = Some(Term::new(s));
        let palette = crate::theme::Themes::builtin()
            .resolve(
                &crate::theme::Choice::default(),
                crate::theme::Appearance::Dark,
            )
            .terminal
            .clone();
        let f = Frame::new(&p, &palette);
        assert_eq!(f.top, 1, "the scrollback is above the screen");
        assert_eq!(f.rows.len(), 4);
        assert_eq!(f.rows[1][0].text, "two error");
        assert_eq!(f.cursor, Some((1, 4)));
        p.scroll = 1;
        p.search = Some("ERROR".into());
        let f = Frame::new(&p, &palette);
        assert_eq!(f.top, 0);
        assert_eq!(f.rows[0][0].text, "back error");
        assert_eq!(
            f.cursor,
            Some((2, 4)),
            "the cursor moves down with the scroll"
        );
        assert_eq!(f.hits.len(), 2);
        assert_eq!(f.current, Some(0));
    }

    /// Open a pane, see the screen and its updates, type (keys and text), leave, watch
    /// read-only, search and detach.
    #[gpui::test]
    fn a_pane_attaches_types_watches_and_detaches(cx: &mut TestAppContext) {
        let (view, cx, mut asked) = crate::tasks::tests::open(1, cx);
        view.update(cx, |app, cx| {
            app.open_terminal("s1".into(), "nova@SHOP-1".into(), cx);
        });
        assert_eq!(
            term_requests(&mut asked),
            [TermRequest::Attach("s1".into())]
        );
        attach(&view, cx, Some(7));
        // Drawn: the pane's size goes to the program.
        let sent = term_requests(&mut asked);
        assert!(
            matches!(sent.as_slice(), [TermRequest::Resize { session, cols, rows }]
                if session == "s1" && *cols > 10 && *rows > 3),
            "{sent:?}"
        );
        assert_eq!(visible(&view, cx)[1], "ok: 3 passed");

        // A damage update changes its line.
        view.update(cx, |app, cx| {
            app.term_event(
                TermEvent::Grid {
                    subscription: 7,
                    update: Box::new(GridUpdate {
                        cols: 40,
                        rows: 4,
                        cursor: Cursor {
                            line: 2,
                            col: 2,
                            visible: true,
                        },
                        full: false,
                        lines: vec![(2, line("$ "))],
                        ..scrolled(1, &[])
                    }),
                },
                cx,
            );
        });
        assert_eq!(visible(&view, cx)[2], "$ ");

        // Keys reach the program only after i; ctrl-space stops.
        cx.simulate_keystrokes("l");
        assert_eq!(typed(&mut asked), "");
        cx.simulate_keystrokes("i");
        draw(cx);
        assert!(view.read_with(cx, |app, _| app.term_typing()));
        cx.simulate_keystrokes("l s enter up ctrl-c escape");
        assert_eq!(typed(&mut asked), "ls\r\x1b[A\x03\x1b");
        view.update_in(cx, |app, window, cx| {
            app.replace_and_mark_text_in_range(None, "に", None, window, cx);
            assert_eq!(app.sessions.cur().unwrap().marked.as_deref(), Some("に"));
            app.replace_text_in_range(None, "日本", window, cx);
        });
        assert_eq!(
            typed(&mut asked),
            "日本",
            "composed text is typed when done"
        );
        cx.simulate_keystrokes("ctrl-space");
        assert!(!view.read_with(cx, |app, _| app.term_typing()));

        // Watching is read-only.
        cx.simulate_keystrokes("W");
        draw(cx);
        cx.simulate_keystrokes("i z");
        assert_eq!(typed(&mut asked), "");
        assert!(view.read_with(cx, |app, _| {
            let p = app.sessions.cur().unwrap();
            p.watch && p.page
        }));
        cx.simulate_keystrokes("W");
        assert!(view.read_with(cx, |app, _| {
            let p = app.sessions.cur().unwrap();
            !p.page && p.attached()
        }));

        // Search finds hits in the scrollback too.
        cx.simulate_keystrokes("/");
        draw(cx);
        // The search box takes a row from the grid.
        let sent: Vec<TermRequest> = term_requests(&mut asked)
            .into_iter()
            .filter(|r| !matches!(r, TermRequest::Resize { .. }))
            .collect();
        assert_eq!(sent, [TermRequest::Screen("s1".into())]);
        cx.simulate_keystrokes("o u t");
        let hits = view.read_with(cx, |app, _| app.sessions.cur().unwrap().hits().len());
        assert_eq!(hits, 1);
        cx.simulate_keystrokes("escape");
        draw(cx);
        term_requests(&mut asked);

        // q detaches and closes the pane.
        cx.simulate_keystrokes("q");
        assert_eq!(
            term_requests(&mut asked),
            [TermRequest::Detach {
                session: "s1".into(),
                subscription: 7,
            }]
        );
        assert!(view.read_with(cx, |app, _| app.sessions.panes.is_empty()));
    }

    /// The calls besides resizes.
    fn calls(asked: &mut UnboundedReceiver<Request>) -> Vec<TermRequest> {
        term_requests(asked)
            .into_iter()
            .filter(|r| !matches!(r, TermRequest::Resize { .. }))
            .collect()
    }

    fn row(i: usize) -> crate::store::SessionRow {
        crate::store::SessionRow {
            id: format!("s{i}"),
            handle: format!("agent{i}@SHOP-1"),
            status: "running".into(),
            task_key: "SHOP-1".into(),
            task: "Add CSV export".into(),
            agent: format!("agent{i}"),
        }
    }

    fn attach_live(view: &Entity<TakoApp>, cx: &mut VisualTestContext, i: u64) {
        view.update(cx, |app, cx| {
            app.term_event(
                TermEvent::Attached {
                    session: format!("s{i}"),
                    result: Ok(Attached {
                        status: "running".into(),
                        screen: Some(Box::new(screen(&[&format!("agent {i} >")], &[]))),
                        subscription: Some(i),
                        watch_only: false,
                    }),
                },
                cx,
            );
        });
    }

    /// Four sessions open from the strip, run side by side, move focus, zoom, stop and resume,
    /// and come back with their layout in a new app.
    #[gpui::test]
    fn four_sessions_run_side_by_side_and_survive_a_restart(cx: &mut TestAppContext) {
        use super::layout::Layout;
        use crate::shell::nav::Destination;

        let dir = tempfile::tempdir().unwrap();
        let file = layout::state_file(dir.path());
        let (view, vcx, mut asked) = crate::tasks::tests::open(1, cx);
        view.update(vcx, |app, cx| {
            app.sessions.file = Some(file.clone());
            app.store.finder.rows = (1..=4).map(row).collect();
            app.go(Destination::Sessions, cx);
        });
        vcx.run_until_parked();
        vcx.simulate_keystrokes("enter l enter l enter l enter");
        let attaches: Vec<_> = (1..=4)
            .map(|i| TermRequest::Attach(format!("s{i}")))
            .collect();
        assert_eq!(term_requests(&mut asked), attaches);
        vcx.simulate_keystrokes("L");
        assert_eq!(
            view.read_with(vcx, |app, _| app.sessions.layout),
            Layout::Columns
        );
        for i in 1..=4 {
            attach_live(&view, vcx, i);
        }
        draw(vcx);
        // Side by side: each pane sends its own, equal, quarter-wide size.
        let sizes: Vec<(String, u16)> = term_requests(&mut asked)
            .into_iter()
            .filter_map(|r| match r {
                TermRequest::Resize { session, cols, .. } => Some((session, cols)),
                _ => None,
            })
            .collect();
        assert_eq!(sizes.len(), 4, "{sizes:?}");
        assert!(
            sizes.iter().all(|(_, c)| *c == sizes[0].1 && *c > 5),
            "{sizes:?}"
        );
        let full = view.read_with(vcx, |app, _| app.sessions.panes.len());
        assert_eq!(full, 4);

        // The leader moves focus; typing goes to the focused pane only.
        assert_eq!(view.read_with(vcx, |app, _| app.sessions.focus), 3);
        vcx.simulate_keystrokes("space w h");
        assert_eq!(view.read_with(vcx, |app, _| app.sessions.focus), 2);
        vcx.simulate_keystrokes("i x ctrl-space");
        draw(vcx);
        view.update_in(vcx, |app, window, cx| {
            app.replace_text_in_range(None, "y", window, cx);
        });
        // Not typing any more: nothing goes out.
        assert!(term_requests(&mut asked).iter().all(|r| !matches!(
            r,
            TermRequest::Input { session, .. } if session != "s3"
        )));

        // Zoom fills the screen with the focused pane; Z again goes back.
        vcx.simulate_keystrokes("Z");
        assert_eq!(view.read_with(vcx, |app, _| app.sessions.rects().len()), 1);
        vcx.simulate_keystrokes("Z");
        assert_eq!(view.read_with(vcx, |app, _| app.sessions.rects().len()), 4);

        // Stop, resume and restart the focused session, each only after the popup.
        vcx.simulate_keystrokes("s");
        assert_eq!(
            view.read_with(vcx, |app, _| app.confirm.as_ref().unwrap().title.clone()),
            "Stop agent3@SHOP-1?"
        );
        vcx.simulate_keystrokes("escape");
        assert!(calls(&mut asked).is_empty(), "Esc leaves it running");
        // The popup's session stops, even when the focus has moved.
        vcx.simulate_keystrokes("s");
        view.update(vcx, |app, _| app.focus_pane(0));
        vcx.simulate_keystrokes("enter");
        view.update(vcx, |app, _| app.focus_pane(2));
        assert_eq!(calls(&mut asked), [TermRequest::Stop("s3".into())]);
        view.update(vcx, |app, cx| {
            app.term_event(
                TermEvent::Stopped {
                    session: "s3".into(),
                    result: Ok("stopped".into()),
                },
                cx,
            );
        });
        assert!(view.read_with(vcx, |app, _| app.sessions.cur().unwrap().watch));
        vcx.simulate_keystrokes("r");
        assert!(calls(&mut asked).is_empty(), "r asks first");
        vcx.simulate_keystrokes("enter");
        assert_eq!(calls(&mut asked), [TermRequest::Attach("s3".into())]);
        attach_live(&view, vcx, 3);
        assert!(view.read_with(vcx, |app, _| !app.sessions.cur().unwrap().watch));
        vcx.simulate_keystrokes("R");
        assert!(calls(&mut asked).is_empty(), "R asks first");
        vcx.simulate_keystrokes("enter");
        assert_eq!(calls(&mut asked), [TermRequest::Restart("s3".into())]);
        attach_live(&view, vcx, 3);

        // > moves the focused pane later.
        vcx.simulate_keystrokes(">");
        let order = view.read_with(vcx, |app, _| {
            app.sessions
                .panes
                .iter()
                .map(|p| p.session.clone())
                .collect::<Vec<_>>()
        });
        assert_eq!(order, ["s1", "s2", "s4", "s3"]);

        // A new app restores the four panes, the layout and the focus, and attaches them.
        let (tx, rx) = futures::channel::mpsc::unbounded();
        let (view2, vcx2) =
            cx.add_window_view(move |window, cx| TakoApp::new(rx, None, window, cx));
        let (control, mut asked2) = crate::connection::Control::for_test();
        view2.update(vcx2, |app, _| {
            app.control = Some(control);
            app.sessions = super::sessions::Sessions::restore(file.clone());
        });
        tx.unbounded_send(crate::store::Update::Connected {
            daemon_version: "0.1.0".into(),
            counts: tako_proto::setup::Counts::default(),
        })
        .unwrap();
        vcx2.run_until_parked();
        let again: Vec<_> = ["s1", "s2", "s4", "s3"]
            .iter()
            .map(|s| TermRequest::Attach((*s).into()))
            .collect();
        assert_eq!(term_requests(&mut asked2), again);
        view2.read_with(vcx2, |app, _| {
            assert_eq!(app.sessions.layout, Layout::Columns);
            assert_eq!(app.sessions.focus, 3);
            assert!(!app.sessions.zoom);
        });
    }

    /// h and l go round the session cards, j and k go to Attach, Watch and Terminal and back, and
    /// Enter there opens the button for the selected session.
    #[gpui::test]
    fn h_and_l_pick_a_session_and_j_and_k_jump_to_its_buttons(cx: &mut TestAppContext) {
        use super::sessions::{Mode, Zone};
        use crate::shell::nav::Destination;

        let (view, cx, mut asked) = crate::tasks::tests::open(1, cx);
        view.update(cx, |app, cx| {
            app.store.finder.rows = (1..=3).map(row).collect();
            app.store.finder.rows[2].task_key = "SHOP-2".into();
            app.go(Destination::Sessions, cx);
        });
        cx.run_until_parked();
        let at = |cx: &mut VisualTestContext| {
            view.read_with(cx, |app, _| {
                (app.sessions.zone, app.sessions.cursor, app.sessions.mode)
            })
        };
        cx.simulate_keystrokes("l l");
        assert_eq!(at(cx).1, 2);
        cx.simulate_keystrokes("l");
        assert_eq!(at(cx).1, 0, "after the last card comes the first");
        cx.simulate_keystrokes("h");
        assert_eq!(at(cx).1, 2, "before the first card comes the last");

        // j goes to the buttons and on to the cards again, and so does k.
        for keys in ["j", "k"] {
            cx.simulate_keystrokes(keys);
            assert_eq!(at(cx), (Zone::Modes, 2, Mode::Attach));
            cx.simulate_keystrokes(keys);
            assert_eq!(at(cx).0, Zone::Strip);
        }
        cx.simulate_keystrokes("j h");
        assert_eq!(at(cx), (Zone::Modes, 2, Mode::Terminal));
        cx.simulate_keystrokes("l");
        assert_eq!(at(cx).2, Mode::Attach);

        // Enter attaches to the selected session, and a second time leaves it attached.
        cx.simulate_keystrokes("enter");
        assert_eq!(calls(&mut asked), [TermRequest::Attach("s3".into())]);
        attach_live(&view, cx, 3);
        cx.simulate_keystrokes("enter");
        assert!(view.read_with(cx, |app, _| {
            app.sessions.panes.len() == 1 && app.sessions.panes[0].attached()
        }));
        // Read-only, it takes the keys again.
        cx.simulate_keystrokes("W enter");
        assert!(view.read_with(cx, |app, _| app.sessions.panes[0].attached()));

        // Terminal is for the selected card's task, not the open pane's.
        cx.simulate_keystrokes("k h j h enter");
        assert_eq!(at(cx), (Zone::Modes, 1, Mode::Terminal));
        let mut shells = Vec::new();
        while let Ok(r) = asked.try_recv() {
            if let Request::Shells(task) = r {
                shells.push(task);
            }
        }
        assert_eq!(shells, ["SHOP-1"]);
        let shell = |code: &str| tako_proto::session::ShellInfo {
            session: format!("{SHELL_PREFIX}SHOP-1:{code}"),
            handle: format!("terminal@SHOP-1.{code}"),
            workspace: code.into(),
            path: "/shop".into(),
            worktree: false,
            running: false,
        };
        view.update(cx, |app, cx| {
            app.shells_listed("SHOP-1", Ok(vec![shell("be"), shell("fe")]), cx);
            assert!(app.picker.take().is_some());
        });

        // Watch opens it too, read-only.
        cx.simulate_keystrokes("h enter");
        attach_live(&view, cx, 2);
        view.read_with(cx, |app, _| {
            assert!(app.on_terminal());
            let p = app.sessions.cur().unwrap();
            assert_eq!((p.session.as_str(), p.watch), ("s2", true));
        });
    }

    /// w and the Watch button switch every agent on screen between Attach and Watch where it is:
    /// no pane, size, focus or stream changes.
    #[gpui::test]
    fn w_watches_the_same_panes_and_attaches_again(cx: &mut TestAppContext) {
        use super::layout::Layout;
        use crate::shell::nav::Destination;

        let (view, cx, mut asked) = crate::tasks::tests::open(1, cx);
        view.update(cx, |app, cx| {
            app.store.finder.rows = (1..=3).map(row).collect();
            app.go(Destination::Sessions, cx);
            let picked: Vec<_> = (1..=2)
                .map(|i| (format!("s{i}"), format!("agent{i}@SHOP-1")))
                .collect();
            app.attach_sessions(&picked, false, cx);
            app.open_pane(
                format!("{SHELL_PREFIX}SHOP-1:be"),
                "terminal@SHOP-1.be".into(),
                false,
            );
            app.sessions.layout = Layout::Rows;
            app.focus_pane(1);
        });
        for i in 1..=2 {
            attach_live(&view, cx, i);
        }
        draw(cx);
        term_requests(&mut asked);
        let screen = |cx: &mut VisualTestContext| {
            view.read_with(cx, |app, _| {
                assert!(app.on_terminal());
                let s = &app.sessions;
                let panes: Vec<_> = s
                    .panes
                    .iter()
                    .map(|p| (p.session.clone(), p.subscription, p.scroll))
                    .collect();
                (panes, s.focus, s.layout, s.zoom)
            })
        };
        let watch = |cx: &mut VisualTestContext| {
            view.read_with(cx, |app, _| {
                app.sessions
                    .panes
                    .iter()
                    .map(|p| p.watch)
                    .collect::<Vec<_>>()
            })
        };
        let before = screen(cx);

        cx.simulate_keystrokes("w");
        draw(cx);
        assert_eq!(watch(cx), [true, true, false], "your shell stays yours");
        assert_eq!(screen(cx), before);
        assert_eq!(calls(&mut asked), [], "nothing attaches or detaches");
        cx.simulate_keystrokes("i");
        assert!(!view.read_with(cx, |app, _| app.term_typing()));
        cx.simulate_keystrokes("w");
        draw(cx);
        assert_eq!(watch(cx), [false; 3]);
        assert_eq!(screen(cx), before);

        // W is the focused pane alone; w then goes by the focused one.
        cx.simulate_keystrokes("W");
        assert_eq!(watch(cx), [false, true, false]);
        cx.simulate_keystrokes("w");
        assert_eq!(watch(cx), [false; 3]);

        // The buttons do the same, from Insert mode too.
        let click = |cx: &mut VisualTestContext, id: &'static str| {
            draw(cx);
            let at = cx.debug_bounds(id).expect(id).center();
            cx.simulate_click(at, gpui::Modifiers::none());
        };
        cx.simulate_keystrokes("i");
        click(cx, "mode-watch");
        assert_eq!(watch(cx), [true, true, false]);
        click(cx, "mode-watch");
        assert_eq!(watch(cx), [true, true, false], "Watch stays Watch");
        click(cx, "mode-attach");
        assert_eq!(watch(cx), [false; 3]);
        assert_eq!(screen(cx), before);
    }

    /// With no pane open, w opens the selected session in Watch mode; one that isn't running is
    /// read the same way, in its pane, without resuming it.
    #[gpui::test]
    fn a_session_that_is_not_running_is_watched_without_resuming(cx: &mut TestAppContext) {
        let (view, cx, mut asked) = crate::tasks::tests::open(1, cx);
        view.update(cx, |app, cx| {
            app.store.finder.rows = vec![row(1)];
            app.go(crate::shell::nav::Destination::Sessions, cx);
        });
        cx.run_until_parked();
        cx.simulate_keystrokes("w");
        attach_live(&view, cx, 1);
        assert!(view.read_with(cx, |app, _| {
            let p = &app.sessions.panes[0];
            p.watch && p.page
        }));
        cx.simulate_keystrokes("w");
        assert!(view.read_with(cx, |app, _| {
            let p = &app.sessions.panes[0];
            !p.page && p.attached()
        }));
        // Stopped: w, W and the button read it as a page in its pane, and w or W brings its
        // last screen back; scrolling that screen up goes on in the page. Nothing starts it.
        view.update(cx, |app, cx| {
            app.store.finder.rows[0].status = "completed".into();
            app.sessions_sync(cx);
        });
        term_requests(&mut asked);
        for (open, back) in [("w", "w"), ("W", "W"), ("click", "w")] {
            draw(cx);
            if open == "click" {
                let at = cx.debug_bounds("mode-watch").expect(open).center();
                cx.simulate_click(at, gpui::Modifiers::none());
            } else {
                cx.simulate_keystrokes(open);
            }
            draw(cx);
            view.read_with(cx, |app, _| {
                assert!(app.on_terminal(), "{open}");
                assert!(app.sessions.panes[0].page, "{open}");
                assert!(app.sessions.reads.contains_key("s1"), "{open}");
            });
            cx.simulate_keystrokes(back);
            view.read_with(cx, |app, _| {
                assert_eq!(app.sessions.panes.len(), 1);
                assert!(!app.sessions.panes[0].page, "{open}");
            });
        }
        for open in ["ctrl-u", "wheel"] {
            draw(cx);
            match open {
                "wheel" => view.update(cx, |app, cx| app.term_scroll(0, 1, None, false, cx)),
                keys => cx.simulate_keystrokes(keys),
            }
            draw(cx);
            view.read_with(cx, |app, _| {
                let w = app.wref().expect(open);
                assert_eq!(w.session().unwrap().id, "s1", "{open}");
            });
            cx.simulate_keystrokes("w");
            view.read_with(cx, |app, _| {
                assert!(app.on_terminal(), "{open}");
                assert_eq!(app.sessions.panes.len(), 1);
            });
        }
        // Its oldest line shows already: g g stays there, and opens nothing.
        cx.simulate_keystrokes("g g");
        assert!(view.read_with(cx, |app, _| app.wref().is_none()));
        // The same with no pane open yet.
        cx.simulate_keystrokes("q w");
        assert!(view.read_with(cx, |app, _| {
            app.on_terminal() && app.sessions.panes[0].page
        }));
        let asked = term_requests(&mut asked);
        assert!(
            !asked.iter().any(|r| matches!(r, TermRequest::Attach(_))),
            "{asked:?}"
        );
    }

    /// The panes' Watch queries the app last sent, if it sent any.
    fn pane_queries(
        asked: &mut UnboundedReceiver<Request>,
    ) -> Option<Vec<tako_proto::transcript::QueryParams>> {
        let mut last = None;
        while let Ok(r) = asked.try_recv() {
            if let Request::PaneWatch(q) = r {
                last = Some(q);
            }
        }
        last
    }

    /// `w` reads the agent's session as a page in its own pane and brings its terminal back;
    /// the page folds the work, counts what came while it was paused, finds failures, takes
    /// an answer for the agent, and is as it was left when `w` shows it again.
    #[gpui::test]
    fn w_reads_the_session_as_a_page_in_its_pane_and_back(cx: &mut TestAppContext) {
        use crate::watch::model::{Kind, Kinds, tests::item};
        use tako_proto::transcript::{Item, QueryResult};

        let (view, cx, mut asked) = crate::tasks::tests::open(1, cx);
        view.update(cx, |app, cx| {
            app.store.finder.rows = vec![row(1), row(2)];
            app.go(crate::shell::nav::Destination::Sessions, cx);
            app.open_pane("s1".into(), "agent1@SHOP-1".into(), false);
            app.open_pane("s2".into(), "agent2@SHOP-1".into(), false);
            app.focus_pane(0);
        });
        attach_live(&view, cx, 1);
        attach_live(&view, cx, 2);
        draw(cx);
        assert_eq!(pane_queries(&mut asked), None, "attached panes ask nothing");

        // w: both agents are watched where they are; nothing closes, nothing moves.
        cx.simulate_keystrokes("w");
        draw(cx);
        let queries = pane_queries(&mut asked).expect("the pages' queries");
        assert_eq!(
            queries
                .iter()
                .map(|q| q.session.as_deref())
                .collect::<Vec<_>>(),
            [Some("s1"), Some("s2")]
        );
        view.read_with(cx, |app, _| {
            assert!(app.on_terminal());
            assert_eq!(app.sessions.panes.len(), 2);
            assert!(app.sessions.panes.iter().all(|p| p.page && p.watch));
            let w = app.wref().expect("the focused pane's page");
            assert!(w.follow && w.filters.kinds == Kinds::default());
        });

        // Its entries: the gist, with the work between folded into one strip.
        let mut entries = vec![
            item(0, "user_input", "Add the CSV export"),
            Item {
                tool_name: Some("Bash".into()),
                ..item(1, "tool_call", "Bash: cargo test")
            },
            item(2, "error", "test failed"),
            item(3, "assistant_text", "One test fails."),
            item(4, "permission", "Skip the flaky test?"),
        ];
        let answer = |view: &Entity<TakoApp>, cx: &mut VisualTestContext, entries: &[Item]| {
            let q = queries[0].clone();
            let result = QueryResult {
                entries: entries.to_vec(),
                sessions: Vec::new(),
            };
            view.update(cx, |app, cx| app.watch_result(&q, Ok(result), cx));
            draw(cx);
        };
        let looks = |view: &Entity<TakoApp>, cx: &mut VisualTestContext| {
            view.read_with(cx, |app, _| {
                let w = app.wref().unwrap();
                w.rows().iter().map(|r| r.kind).collect::<Vec<_>>()
            })
        };
        answer(&view, cx, &entries);
        assert_eq!(
            looks(&view, cx),
            ["Prompt", "Folded", "Reply", "Permission"]
        );
        view.read_with(cx, |app, _| {
            let w = app.wref().unwrap();
            assert_eq!(w.rows()[1].summary, "1 command · 1 failed");
            assert_eq!(w.counts.get(Kind::Error), 1);
            assert!(
                app.sessions.reads["s2"].rows().is_empty(),
                "the other page is its own"
            );
        });

        // e goes to the failure, enter opens the strip and folds it again.
        cx.simulate_keystrokes("e");
        assert_eq!(view.read_with(cx, |app, _| app.wref().unwrap().sel), 1);
        cx.simulate_keystrokes("enter");
        assert_eq!(looks(&view, cx).len(), 6);
        cx.simulate_keystrokes("enter");
        assert_eq!(looks(&view, cx).len(), 4);

        // Paused (e stopped following), what comes is counted, not jumped to; G follows again.
        entries.push(item(5, "assistant_text", "Still waiting."));
        answer(&view, cx, &entries);
        view.read_with(cx, |app, _| {
            let w = app.wref().unwrap();
            assert!(!w.follow);
            assert_eq!((w.unseen, w.sel), (1, 1));
        });
        cx.simulate_keystrokes("$");
        view.read_with(cx, |app, _| {
            let w = app.wref().unwrap();
            assert!(w.follow);
            assert_eq!(w.unseen, 0);
        });

        // n: the answer goes to the agent's terminal, though the pane is only being read.
        term_requests(&mut asked);
        cx.simulate_keystrokes("n y e s space w enter");
        let sent = term_requests(&mut asked);
        assert!(
            matches!(
                sent.as_slice(),
                [
                    TermRequest::Input { session, text, paste: true, .. },
                    TermRequest::Input { session: again, text: enter, paste: false, .. },
                ] if session == "s1" && text == "yes w" && again == "s1" && enter == "\r"
            ),
            "{sent:?}"
        );
        assert!(view.read_with(cx, |app, _| app.wref().unwrap().answer.is_none()));

        // m shows everything; w brings the terminals back, and w again the pages as they were.
        cx.simulate_keystrokes("m w");
        draw(cx);
        view.read_with(cx, |app, _| {
            assert!(app.sessions.panes.iter().all(|p| !p.page && p.attached()));
            assert!(app.wref().is_none());
        });
        assert_eq!(
            pane_queries(&mut asked),
            Some(Vec::new()),
            "nothing is read now"
        );
        cx.simulate_keystrokes("w");
        draw(cx);
        view.read_with(cx, |app, _| {
            let w = app.wref().unwrap();
            assert_eq!(w.filters.kinds, Kinds::ALL);
            assert_eq!(w.rows().len(), 6);
        });
        assert_eq!(pane_queries(&mut asked).map(|q| q.len()), Some(2));

        // The page's keys are the Watch keys of Settings: bound to another key, the command
        // moves there, and the old key is the Sessions screen's again.
        view.update(cx, |app, cx| {
            let rows: Vec<_> = app
                .keymap
                .bindings()
                .iter()
                .cloned()
                .map(|mut b| {
                    if b.context == "watch" && b.command == "watch.next_failed" {
                        b.keys = "N".into();
                    }
                    b
                })
                .collect();
            app.set_keymap(crate::keys::bindings::Keymap::load(rows, "space"), cx);
            app.wmut().unwrap().sel = 0;
        });
        cx.simulate_keystrokes("e");
        assert_eq!(view.read_with(cx, |app, _| app.wref().unwrap().sel), 0);
        cx.simulate_keystrokes("N");
        assert_eq!(view.read_with(cx, |app, _| app.wref().unwrap().sel), 2);
        draw(cx);
    }

    /// The pane's screen and a stream whose program asked for `modes`.
    fn with_modes(view: &Entity<TakoApp>, cx: &mut VisualTestContext, modes: Modes) {
        view.update(cx, |app, cx| {
            app.term_event(
                TermEvent::Grid {
                    subscription: 7,
                    update: Box::new(GridUpdate {
                        modes,
                        ..scrolled(1, &[])
                    }),
                },
                cx,
            );
        });
        draw(cx);
    }

    /// What the program got that nobody typed.
    fn reported(asked: &mut UnboundedReceiver<Request>) -> String {
        term_requests(asked)
            .into_iter()
            .filter_map(|r| match r {
                TermRequest::Input {
                    text, quiet: true, ..
                } => Some(text),
                _ => None,
            })
            .collect()
    }

    fn one_pane(
        cx: &mut TestAppContext,
    ) -> (
        Entity<TakoApp>,
        &mut VisualTestContext,
        UnboundedReceiver<Request>,
    ) {
        let (view, cx, mut asked) = crate::tasks::tests::open(1, cx);
        view.update(cx, |app, cx| {
            app.store.finder.rows = vec![crate::store::SessionRow {
                id: "s1".into(),
                handle: "nova@SHOP-1".into(),
                status: "running".into(),
                ..Default::default()
            }];
            app.open_terminal("s1".into(), "nova@SHOP-1".into(), cx);
        });
        attach(&view, cx, Some(7));
        term_requests(&mut asked);
        (view, cx, asked)
    }

    /// In Insert mode Tako's own shortcuts go to the program like any other key.
    #[gpui::test]
    fn insert_mode_gives_the_program_every_key(cx: &mut TestAppContext) {
        let (view, cx, mut asked) = one_pane(cx);
        cx.simulate_keystrokes("i");
        draw(cx);
        cx.simulate_keystrokes("escape tab shift-tab ctrl-c ctrl-g ctrl-w ctrl-q");
        assert_eq!(typed(&mut asked), "\x1b\t\x1b[Z\x03\x07\x17\x11");
        // The palette, the screens, the sidebar, back, the leader.
        cx.simulate_keystrokes("ctrl-k ctrl-1 ctrl-, ctrl-b alt-left space f5");
        assert_eq!(typed(&mut asked), "\x0b1,\x02\x1b[1;3D \x1b[15~");
        view.read_with(cx, |app, _| {
            assert!(app.term_typing() && app.palette.is_none() && app.leader.is_none());
        });
        // Copying with nothing selected must not interrupt the agent.
        let (copy, paste) = if cfg!(target_os = "macos") {
            ("cmd-c", "cmd-v")
        } else {
            ("ctrl-shift-c", "ctrl-shift-v")
        };
        cx.simulate_keystrokes(copy);
        assert_eq!(typed(&mut asked), "");
        cx.update(|_, cx| cx.write_to_clipboard(ClipboardItem::new_string("two\nlines".into())));
        cx.simulate_keystrokes(paste);
        assert!(matches!(
            term_requests(&mut asked).as_slice(),
            [TermRequest::Input { text, paste: true, quiet: false, .. }] if text == "two\nlines"
        ));
        // The right-click menu goes away with the next key; Escape only closes it.
        view.update(cx, |app, _| app.sessions.menu = Some(Point::default()));
        cx.simulate_keystrokes("escape");
        assert_eq!(typed(&mut asked), "");
        assert!(view.read_with(cx, |app, _| app.sessions.menu.is_none()));
        // ctrl-space is the one way out; then keys are Tako's again.
        cx.simulate_keystrokes("ctrl-space v");
        assert_eq!(typed(&mut asked), "");
        // A program in application mode gets the arrows it asked for.
        with_modes(
            &view,
            cx,
            Modes {
                app_cursor: true,
                ..Modes::default()
            },
        );
        cx.simulate_keystrokes("i");
        draw(cx);
        cx.simulate_keystrokes("up");
        assert_eq!(typed(&mut asked), "\x1bOA");
    }

    #[test]
    fn small_trackpad_moves_add_up_to_lines() {
        let mut rest = 0.0;
        let moved: Vec<isize> = (0..10).map(|_| wheel_lines(&mut rest, 0.3)).collect();
        assert_eq!(moved.iter().sum::<isize>(), 3, "{moved:?}");
        // Turning around doesn't first undo what was left over.
        assert_eq!(wheel_lines(&mut rest, -0.9), 0);
        assert_eq!(wheel_lines(&mut rest, -0.2), -1);
        assert_eq!(wheel_lines(&mut rest, 3.0), 3, "a wheel's notch");
    }

    /// Scrolled back, the text stays put while output goes on, and typing goes to the bottom.
    #[gpui::test]
    fn the_scrollback_stays_put_while_output_goes_on(cx: &mut TestAppContext) {
        let (view, cx, mut asked) = one_pane(cx);
        let grid = |n: u64, history: &[&str]| TermEvent::Grid {
            subscription: 7,
            update: Box::new(scrolled(n, history)),
        };
        let top = |view: &Entity<TakoApp>, cx: &VisualTestContext| {
            view.read_with(cx, |app, _| {
                let p = app.sessions.cur().unwrap();
                let t = p.term.as_ref().unwrap();
                (t.row(t.top(p.scroll)).unwrap().text(), p.scroll)
            })
        };
        view.update(cx, |app, cx| {
            app.term_event(grid(4, &["l2", "l3", "l4"]), cx);
        });
        cx.simulate_keystrokes("up up");
        assert_eq!(top(&view, cx), ("l3".into(), 2));
        assert!(
            term_requests(&mut asked).is_empty(),
            "nothing to read again"
        );
        view.update(cx, |app, cx| app.term_event(grid(5, &["l5"]), cx));
        assert_eq!(top(&view, cx), ("l3".into(), 3));
        // The keys: top, bottom, a screen.
        cx.simulate_keystrokes("g g");
        assert_eq!(top(&view, cx).0, "older output");
        cx.simulate_keystrokes("G");
        assert_eq!(top(&view, cx).1, 0);
        cx.simulate_keystrokes("pageup");
        assert_eq!(top(&view, cx).1, 3);
        // A flood leaves a gap, which a fresh screen fills.
        view.update(cx, |app, cx| app.term_event(grid(400, &["l400"]), cx));
        assert_eq!(
            term_requests(&mut asked),
            [TermRequest::Screen("s1".into())]
        );
        cx.simulate_keystrokes("i");
        assert_eq!(top(&view, cx).1, 0);
    }

    /// A full-screen program is scrolled, not its (missing) scrollback: by mouse reports when it
    /// takes the mouse, else by arrow keys. A read-only pane sends nothing.
    #[gpui::test]
    fn full_screen_programs_get_the_wheel(cx: &mut TestAppContext) {
        let (view, cx, mut asked) = one_pane(cx);
        let alt = Modes {
            alt_screen: true,
            alternate_scroll: true,
            ..Modes::default()
        };
        with_modes(&view, cx, alt);
        term_requests(&mut asked);
        let wheel = |view: &Entity<TakoApp>, cx: &mut VisualTestContext, lines| {
            view.update(cx, |app, cx| {
                app.term_scroll(0, lines, Some((2, 1)), false, cx);
            });
        };
        wheel(&view, cx, -2);
        assert_eq!(reported(&mut asked), "\x1b[B\x1b[B");
        with_modes(
            &view,
            cx,
            Modes {
                mouse: Mouse::Click,
                sgr_mouse: true,
                ..alt
            },
        );
        term_requests(&mut asked);
        wheel(&view, cx, 2);
        assert_eq!(reported(&mut asked), "\x1b[<64;3;2M\x1b[<64;3;2M");
        // Normal mode's keys scroll it too.
        cx.simulate_keystrokes("down");
        assert!(reported(&mut asked).starts_with("\x1b[<65;"));
        cx.simulate_keystrokes("W");
        wheel(&view, cx, 2);
        assert_eq!(reported(&mut asked), "");
    }

    /// A session that ends while you type stops taking keys without running shortcuts; when it
    /// runs again, or its conversation was cleared, the pane follows.
    #[gpui::test]
    fn panes_follow_their_sessions(cx: &mut TestAppContext) {
        let (view, cx, mut asked) = one_pane(cx);
        let status = |view: &Entity<TakoApp>, cx: &mut VisualTestContext, id: &str, s: &str| {
            view.update(cx, |app, cx| {
                app.store.finder.rows[0].id = id.into();
                app.store.finder.rows[0].status = s.into();
                app.sessions_sync(cx);
            });
        };
        cx.simulate_keystrokes("i");
        draw(cx);
        status(&view, cx, "s1", "completed");
        view.read_with(cx, |app, _| {
            let p = app.sessions.cur().unwrap();
            assert!(!app.term_typing() && p.subscription.is_none());
            assert_eq!(p.status, "completed");
        });
        // The rest of the word: q would detach the pane, s stop it.
        cx.simulate_keystrokes("q s");
        assert!(term_requests(&mut asked).is_empty());
        assert_eq!(
            visible(&view, cx)[1],
            "ok: 3 passed",
            "its last screen stays"
        );
        // It runs again (resumed elsewhere): the pane attaches as before.
        status(&view, cx, "s1", "running");
        assert_eq!(
            term_requests(&mut asked),
            [TermRequest::Attach("s1".into())]
        );
        attach(&view, cx, Some(8));
        assert!(view.read_with(cx, |app, _| app.sessions.cur().unwrap().attached()));
        term_requests(&mut asked);
        // Cleared: the same agent goes on in a new session.
        status(&view, cx, "s2", "running");
        assert_eq!(
            term_requests(&mut asked),
            [
                TermRequest::Detach {
                    session: "s1".into(),
                    subscription: 8
                },
                TermRequest::Attach("s2".into())
            ]
        );
        assert_eq!(
            view.read_with(cx, |app, _| app.sessions.cur().unwrap().session.clone()),
            "s2"
        );
    }

    /// A stopped session with nothing live shows its saved screen, watch only.
    #[gpui::test]
    fn a_session_with_no_stream_is_watched(cx: &mut TestAppContext) {
        let (view, cx, mut asked) = crate::tasks::tests::open(1, cx);
        view.update(cx, |app, cx| {
            app.open_terminal("s1".into(), "nova@SHOP-1".into(), cx);
        });
        attach(&view, cx, None);
        let sent = term_requests(&mut asked);
        assert_eq!(sent, [TermRequest::Attach("s1".into())], "no resize");
        cx.simulate_keystrokes("i a");
        assert_eq!(typed(&mut asked), "");
        assert_eq!(visible(&view, cx)[0], "$ make test");
    }
}
