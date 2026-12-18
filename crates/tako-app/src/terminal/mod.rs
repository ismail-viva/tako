//! The terminal pane (step 7.6): one session's terminal on the Sessions screen, drawn from
//! takod's attach stream with the theme's mono font and terminal colours. It has a cursor,
//! mouse selection with copy and paste, scrollback, search, links and input-method typing,
//! and follows the pane's size. Attach types into the session (after `i`, until ctrl-space);
//! watch is read-only and leaves the program's size alone. `x` detaches.

#[cfg(test)]
mod bench;
pub(crate) mod layout;
pub(crate) mod model;
pub(crate) mod sessions;

use std::cell::Cell;
use std::ops::Range;
use std::rc::Rc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, Bounds, ClipboardItem, Context, ElementInputHandler, EntityInputHandler, Font,
    FontWeight, Hsla, InteractiveElement as _, IntoElement, Keystroke, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, ParentElement as _, Pixels, Point, ScrollEvent, SharedString,
    StrikethroughStyle, Styled as _, TextAlign, TextRun, UTF16Selection, UnderlineStyle, Window,
    anchored, canvas, deferred, div, fill, point, px, size,
};
use tako_pty::{Line, Screen, Update as GridUpdate};

use self::model::{Hit, Pos, Selection, Term, flags};
use crate::app::TakoApp;
use crate::components::badge::Kbd;
use crate::components::hsla;
use crate::components::menu::{Menu, MenuItem};
use crate::connection::Request;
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
    origin: Point<Pixels>,
    cell: f32,
    line: f32,
    top: usize,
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
    /// Read-only: keys and size stay with the program.
    pub(crate) watch: bool,
    /// The worktree is gone, so the session can only be watched.
    pub(crate) watch_only: bool,
    /// Keys go to the program (after `i`, until ctrl-space).
    pub(crate) insert: bool,
    /// Lines scrolled back from the bottom.
    pub(crate) scroll: usize,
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
            watch_only: false,
            insert: false,
            scroll: 0,
            selection: None,
            search: None,
            hit: 0,
            marked: None,
            error: None,
            live: true,
            geom: Rc::new(Cell::new(Geom::default())),
            sent: Rc::new(Cell::new((0, 0))),
        }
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

    /// Whether keys and the size go to the program.
    #[must_use]
    pub(crate) fn typing(&self) -> bool {
        self.insert && !self.watch && self.subscription.is_some()
    }

    /// The search hits for the current query.
    #[must_use]
    pub(crate) fn hits(&self) -> Vec<Hit> {
        match (&self.term, &self.search) {
            (Some(t), Some(q)) => model::search(t, q),
            _ => Vec::new(),
        }
    }

    /// Applies a pane event; answers whether the pane changed. `again` is set when the pane
    /// has to attach again (its stream fell behind).
    pub(crate) fn apply(&mut self, event: TermEvent, again: &mut bool) -> bool {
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
                        self.term = a.screen.map(|s| Term::new(*s));
                        self.sent.set((0, 0));
                        self.error = None;
                    }
                    Err(e) => self.error = Some(e),
                }
                true
            }
            TermEvent::Grid {
                subscription,
                update,
            } if Some(subscription) == self.subscription => {
                if let Some(t) = &mut self.term {
                    t.apply(&update);
                } else {
                    *again = true;
                }
                true
            }
            TermEvent::Lagged { subscription } if Some(subscription) == self.subscription => {
                *again = true;
                false
            }
            TermEvent::Screen { session, screen } if session == self.session => {
                match (&mut self.term, screen) {
                    (Some(t), Some(s)) => t.refresh(*s),
                    (None, Some(s)) => self.term = Some(Term::new(*s)),
                    _ => {}
                }
                true
            }
            TermEvent::Stopped { session, result } if session == self.session => {
                match result {
                    Ok(status) => {
                        self.status = status;
                        self.subscription = None;
                        self.live = false;
                        self.watch = true;
                        self.insert = false;
                        self.error = None;
                    }
                    Err(e) => self.error = Some(e),
                }
                true
            }
            TermEvent::Failed { session, error } if session == self.session => {
                self.error = Some(error);
                true
            }
            _ => false,
        }
    }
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
        self.shell.destination == Destination::Sessions && !self.on_watch()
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
        if let Some(i) = self.sessions.find(&session) {
            self.sessions.focus = i;
        } else {
            let status = self
                .store
                .finder
                .rows
                .iter()
                .find(|r| r.id == session)
                .map(|r| r.status.clone());
            let mut p = TermPane::new(session, handle, watch);
            // A session with no program is only read until it is resumed (r): attaching would
            // start it.
            p.live = status.as_deref().is_none_or(sessions::live);
            p.status = status.unwrap_or_default();
            if !p.live {
                p.watch = true;
            }
            self.term_send(p.connect());
            self.sessions.panes.push(p);
            self.sessions.focus = self.sessions.panes.len() - 1;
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

    /// Detaches and closes the focused pane (x).
    pub(crate) fn close_terminal(&mut self, cx: &mut Context<Self>) {
        self.close_pane(self.sessions.focus);
        cx.notify();
    }

    /// Takes a pane event from the connection: to the pane it is about.
    pub(crate) fn term_event(&mut self, event: TermEvent, cx: &mut Context<Self>) {
        let target = match &event {
            TermEvent::Grid { subscription, .. } | TermEvent::Lagged { subscription } => self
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
        let mut again = false;
        let changed = p.apply(event, &mut again);
        if again {
            let session = p.session.clone();
            p.subscription = None;
            self.term_send(TermRequest::Attach(session));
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

    /// `i`: types into the session.
    pub(crate) fn term_insert(&mut self, cx: &mut Context<Self>) {
        let Some(p) = self.sessions.cur_mut() else {
            return;
        };
        if p.watch {
            let text = if p.watch_only {
                "This session's worktree is gone, so it can only be watched"
            } else {
                "Read-only pane. Press w for attach mode"
            };
            self.toast(text.into(), cx);
            return;
        }
        p.insert = true;
        p.scroll = 0;
        cx.notify();
    }

    /// ctrl-space: stops typing into the session.
    pub(crate) fn term_leave(&mut self, cx: &mut Context<Self>) {
        if let Some(p) = self.sessions.cur_mut() {
            p.insert = false;
            p.marked = None;
            cx.notify();
        }
    }

    /// `w`: switches between watching and attaching.
    pub(crate) fn term_toggle_watch(&mut self, cx: &mut Context<Self>) {
        let Some(p) = self.sessions.cur_mut() else {
            return;
        };
        if p.watch_only || p.subscription.is_none() {
            let text = if p.watch_only {
                "This session's worktree is gone, so it can only be watched"
            } else {
                "This session isn't running, so it can only be watched"
            };
            self.toast(text.into(), cx);
            return;
        }
        p.watch = !p.watch;
        p.insert = false;
        // Attaching takes the pane's size again.
        p.sent.set((0, 0));
        let text = if p.watch {
            "Watching (read-only)"
        } else {
            "Attached"
        };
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
        let Some(p) = self.sessions.cur() else { return };
        if p.watch || p.subscription.is_none() {
            self.toast("Read-only pane. Press w for attach mode".into(), cx);
            return;
        }
        self.term_type(&text, true, cx);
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
        });
        cx.notify();
    }

    fn term_scroll(&mut self, lines: isize, cx: &mut Context<Self>) {
        let Some(p) = self.sessions.cur_mut() else {
            return;
        };
        let max = p.term.as_ref().map_or(0, |t| t.scrollback.len());
        let was = p.scroll;
        p.scroll = p.scroll.saturating_add_signed(lines).min(max);
        if was == 0 && lines > 0 {
            // The stream has no scrollback: read it when scrolling starts.
            let session = p.session.clone();
            self.term_send(TermRequest::Screen(session));
            if let Some(p) = self.sessions.cur_mut() {
                p.scroll = p.scroll.max(1);
            }
        }
        cx.notify();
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
            let bottom = t.scrollback.len();
            // Scroll so the hit's line is on screen.
            p.scroll = bottom.saturating_sub(row.min(bottom));
        }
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
            _ if model::is_text(ks) => {
                q.push_str(ks.key_char.as_deref().unwrap_or_default());
                p.hit = 0;
                self.term_jump_to_hit(0);
            }
            _ => return false,
        }
        cx.notify();
        true
    }

    /// The pane's keys ahead of the bindings: the search box, copy and paste, scrolling and,
    /// while typing, every key the program takes. Plain text is left to the input method.
    pub(crate) fn terminal_key(&mut self, ks: &Keystroke, cx: &mut Context<Self>) -> bool {
        if !self.on_terminal() {
            return false;
        }
        if self.sessions.cur().is_some_and(|p| p.search.is_some()) {
            return self.term_search_key(ks, cx);
        }
        let m = ks.modifiers;
        let key = ks.key.as_str();
        let copy = (m.platform && key == "c") || (m.control && m.shift && key == "c");
        let paste = (m.platform && key == "v") || (m.control && m.shift && key == "v");
        let select_all = (m.platform && key == "a") || (m.control && m.shift && key == "a");
        if select_all {
            self.term_select_all(cx);
            return true;
        }
        if copy && self.sessions.cur().is_some_and(|p| p.selection.is_some()) {
            self.term_copy(cx);
            return true;
        }
        if paste && self.term_typing() {
            self.term_paste(cx);
            return true;
        }
        if m.shift && !m.control && (key == "pageup" || key == "pagedown") {
            let rows = self
                .sessions
                .cur()
                .and_then(|p| p.term.as_ref())
                .map_or(10, |t| isize::try_from(t.rows.max(2)).unwrap_or(24) - 1);
            self.term_scroll(if key == "pageup" { rows } else { -rows }, cx);
            return true;
        }
        if !self.term_typing() {
            if key == "escape" && self.sessions.cur().is_some_and(|p| p.selection.is_some()) {
                if let Some(p) = self.sessions.cur_mut() {
                    p.selection = None;
                }
                cx.notify();
                return true;
            }
            return false;
        }
        if self.keymap.is_bound(ks, "terminal", "terminal.leave") {
            self.term_leave(cx);
            return true;
        }
        if model::is_text(ks) {
            // The input method delivers it (replace_text_in_range), composed or not.
            return false;
        }
        match model::encode(ks) {
            Some(text) => {
                self.term_type(&text, false, cx);
                true
            }
            None => false,
        }
    }

    /// The pane's right-click menu at `at`: Copy, Paste, Select All, Clear Selection.
    fn term_menu(&self, at: Point<Pixels>, p: &TermPane, cx: &mut Context<Self>) -> AnyElement {
        let (copy, paste, all) = if cfg!(target_os = "macos") {
            ("⌘C", "⌘V", "⌘A")
        } else {
            ("Ctrl+Shift+C", "Ctrl+Shift+V", "Ctrl+Shift+A")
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

    fn term_mouse_down(&mut self, e: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        let Some(pos) = self.term_pos(e.position) else {
            return;
        };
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
        let picked = match (e.click_count, p.term.as_ref()) {
            (2, Some(t)) => Selection::word(t, pos),
            (n, Some(t)) if n >= 3 => Selection::line(t, pos),
            _ => None,
        };
        self.sessions.menu = None;
        if let Some(sel) = picked {
            if let Some(p) = self.sessions.cur_mut() {
                p.selection = Some(sel);
            }
            self.term_copy(cx);
        } else if let Some(p) = self.sessions.cur_mut() {
            p.selection = Some(Selection {
                anchor: pos,
                head: pos,
            });
        }
        cx.notify();
    }

    fn term_mouse_move(&mut self, e: &MouseMoveEvent, cx: &mut Context<Self>) {
        if e.pressed_button != Some(MouseButton::Left) {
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

    fn term_mouse_up(&mut self, clicks: usize, cx: &mut Context<Self>) {
        if clicks > 1 {
            // A double or triple click already selected and copied.
            return;
        }
        let selected = self
            .sessions
            .cur()
            .and_then(|p| p.selection)
            .is_some_and(|s| s.anchor != s.head);
        if selected {
            // terminal.copy_on_select is on by default.
            self.term_copy(cx);
        } else if let Some(p) = self.sessions.cur_mut() {
            p.selection = None;
            cx.notify();
        }
    }

    fn term_wheel(&mut self, e: &ScrollEvent, cx: &mut Context<Self>) {
        let line = self
            .sessions
            .cur()
            .map_or(16.0, |p| p.geom.get().line.max(1.0));
        let dy = f32::from(e.delta.pixel_delta(px(line)).y);
        let lines = (dy / line).round() as isize;
        if lines != 0 {
            self.term_scroll(lines, cx);
        }
    }

    /// The Sessions screen with its pane, or how to open one.
    pub(crate) fn terminal_view(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = std::sync::Arc::clone(&self.theme);
        let c = &t.c;
        let strip = self.session_strip(cx);
        let bar = self.layout_bar(cx);
        let Some(p) = self.sessions.cur() else {
            return div()
                .flex()
                .flex_col()
                .size_full()
                .child(strip)
                .child(div().flex_1().min_h_0().child(
                    crate::components::feedback::StateView::empty(
                        &t,
                        "No pane open",
                        crate::shell::actions::key(
                            "Pick a session above and press Enter, or open one from ⌘K.",
                            "Pick a session above and press Enter, or open one from Ctrl+K.",
                        ),
                    ),
                ))
                .into_any_element();
        };
        let mode = if p.watch_only {
            "Watch only"
        } else if p.watch || p.subscription.is_none() {
            "Watching"
        } else if p.insert {
            "Typing"
        } else {
            "Attached"
        };
        let title = p
            .term
            .as_ref()
            .and_then(|t| t.title.clone())
            .unwrap_or_default();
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
        let watch_key = self
            .key_hint("pane.read_only@terminal")
            .unwrap_or_else(|| "W".into());
        let detach_key = self
            .key_hint("pane.detach@terminal")
            .unwrap_or_else(|| "x".into());
        let search_key = self
            .key_hint("terminal.search@terminal")
            .unwrap_or_else(|| "/".into());
        let hints = if p.typing() {
            div().flex().gap_3().child(hint(&leave_key, "stop typing"))
        } else {
            div()
                .flex()
                .gap_3()
                .when(!p.watch, |d| d.child(hint(&insert_key, "type")))
                .when(!p.watch_only && p.subscription.is_some(), |d| {
                    d.child(hint(&watch_key, if p.watch { "attach" } else { "watch" }))
                })
                .child(hint(&search_key, "search"))
                .child(hint(
                    &detach_key,
                    if p.watch { "stop watching" } else { "detach" },
                ))
        };
        let header = div()
            .flex()
            .items_center()
            .justify_between()
            .gap_3()
            .px_3()
            .py_2()
            .border_b_1()
            .border_color(hsla(c.line))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .min_w_0()
                    .child(
                        div()
                            .font(t.fonts.mono.clone())
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(p.handle.clone()),
                    )
                    .child(
                        div()
                            .px_2()
                            .rounded(px(t.radii.chip))
                            .bg(hsla(c.raised2))
                            .text_size(px(t.sizes.small))
                            .text_color(hsla(c.fg2))
                            .child(mode),
                    )
                    .when(!p.status.is_empty(), |d| {
                        d.child(
                            div()
                                .text_size(px(t.sizes.small))
                                .text_color(hsla(c.fg3))
                                .child(crate::components::badge::status_label(&p.status)),
                        )
                    })
                    .when(!title.is_empty(), |d| {
                        d.child(
                            div()
                                .truncate()
                                .text_size(px(t.sizes.small))
                                .text_color(hsla(c.fg3))
                                .child(title),
                        )
                    }),
            )
            .child(hints.text_size(px(t.sizes.small)));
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
            Some((
                format!("INSERT · keys go to the session · {leave_key} to stop"),
                c.accent,
            ))
        } else if p.watch_only {
            Some((
                "Watch only: this session's worktree is gone.".to_owned(),
                c.fg3,
            ))
        } else if p.status == "closed" {
            Some(("This session is closed.".to_owned(), c.fg3))
        } else if !p.live && p.subscription.is_none() {
            let resume = self
                .key_hint("session.resume@terminal")
                .unwrap_or_else(|| "r".into());
            Some((
                format!("This session isn't running. Press {resume} to resume it"),
                c.fg3,
            ))
        } else if p.watch {
            Some((
                format!("Read-only pane. Press {watch_key} for attach mode"),
                c.fg3,
            ))
        } else if p.scroll > 0 {
            Some((format!("Scrolled back {} lines", p.scroll), c.fg3))
        } else {
            None
        };
        let grid = self.panes_view(window, cx);
        div()
            .flex()
            .flex_col()
            .size_full()
            .child(strip)
            .child(bar)
            .child(header)
            .children(search)
            .child(div().flex_1().min_h_0().child(grid))
            .children(footer.map(|(text, color)| {
                div()
                    .px_3()
                    .py_1()
                    .border_t_1()
                    .border_color(hsla(c.line))
                    .text_size(px(t.sizes.small))
                    .text_color(hsla(color))
                    .child(text)
            }))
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
        let sent = Rc::clone(&p.sent);
        let session = p.session.clone();
        let resizes = !p.watch && p.subscription.is_some();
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
            .bg(hsla(palette.background))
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
            .on_mouse_move(cx.listener(|app, e: &MouseMoveEvent, _, cx| app.term_mouse_move(e, cx)))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|app, e: &MouseUpEvent, _, cx| app.term_mouse_up(e.click_count, cx)),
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
                app.focus_pane(i);
                app.term_wheel(e, cx);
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
                        geom.set(Geom {
                            origin: bounds.origin,
                            cell,
                            line,
                            top: frame.top,
                        });
                        frame.paint(
                            &Metrics {
                                font: &mono,
                                size: font_size,
                                cell,
                                line,
                            },
                            bounds,
                            focused && typing,
                            marked.as_deref(),
                            window,
                            cx,
                        );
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
        let shown = t.scrollback.len() + usize::from(t.cursor.line);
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

/// Typing through the platform's input method: text comes here, composed or not.
impl EntityInputHandler for TakoApp {
    fn text_for_range(
        &mut self,
        _range: Range<usize>,
        _adjusted: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        self.sessions.cur().and_then(|p| p.marked.clone())
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let len = self
            .sessions
            .cur()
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
        self.sessions
            .cur()
            .and_then(|p| p.marked.as_ref())
            .map(|m| 0..m.encode_utf16().count())
    }

    fn unmark_text(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if let Some(p) = self.sessions.cur_mut() {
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
        if let Some(p) = self.sessions.cur_mut() {
            p.marked = None;
        }
        if self.term_typing() && !text.is_empty() {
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
        if let Some(p) = self.sessions.cur_mut() {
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
        let p = self.sessions.cur()?;
        let t = p.term.as_ref()?;
        let g = p.geom.get();
        let row = t.scrollback.len() + usize::from(t.cursor.line);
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

    use super::model::tests::{line, screen};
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
        cx.simulate_keystrokes("i a");
        assert_eq!(typed(&mut asked), "");
        assert!(view.read_with(cx, |app, _| app.sessions.cur().unwrap().watch));
        cx.simulate_keystrokes("W");

        // Search finds hits in the scrollback too (read fresh with session.screen).
        cx.simulate_keystrokes("/");
        draw(cx);
        // Attaching again sent the size again; the search box takes a row from the grid.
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

        // x detaches and closes the pane.
        cx.simulate_keystrokes("x");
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
        vcx.simulate_keystrokes("enter j enter j enter j enter");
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

        // Stop, resume and restart the focused session.
        vcx.simulate_keystrokes("s");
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
        assert_eq!(calls(&mut asked), [TermRequest::Attach("s3".into())]);
        attach_live(&view, vcx, 3);
        assert!(view.read_with(vcx, |app, _| !app.sessions.cur().unwrap().watch));
        vcx.simulate_keystrokes("R");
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
