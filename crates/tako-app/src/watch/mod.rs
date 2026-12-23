//! Watch mode (step 7.8): a session's saved transcript, read-only, from `transcript_entry`
//! through takod's `transcript.query`. It opens over the Sessions screen: `w` on the Dashboard,
//! Tasks or a task's detail watches that task's sessions (a tab for each agent, and under it one for
//! each of its sessions; with several agents running, `crate::picker` asks which), and `w` on Sessions watches the focused or selected session. It reads takod, never
//! the worktree, so a finished session reads the same after its worktree is gone.
//!
//! The transcript reads as one page (`flow`): j/k scroll it and the selection follows.
//!
//! Keys (watch context): j/k scroll, enter or `z a` show or fold the entry, m minimal or
//! everything, f kind, t tool and p file filters, / search (FTS5 in takod), F follow live
//! entries, `g t` next session tab, o open the edited file, y copy, w back to the terminals,
//! Escape back to where it opened from.

mod flow;
pub(crate) mod model;
mod text;

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Instant;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, ClipboardItem, Context, FollowMode, FontWeight, InteractiveElement as _,
    IntoElement, Keystroke, ListAlignment, ListOffset, ListState, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window, div, list, px,
};
use tako_proto::transcript::{Item, QueryParams, QueryResult, SessionInfo};

use self::model::{Filters, Row, View};
use self::text::Content;
use crate::app::TakoApp;
use crate::components::badge::{Kbd, StatusBadge};
use crate::components::feedback::StateView;
use crate::components::hsla;
use crate::connection::{Request, WatchQuery};
use crate::keys::{FIRST, LAST};
use crate::refs::with_app;
use crate::selection::SelectText as _;
use crate::session_tabs;
use crate::shell::nav::Destination;
use crate::theme::Theme;

/// How far j and k scroll: three lines.
const STEP: f32 = 3.0 * flow::LINE;
/// How soon a scroll has mostly settled, in seconds.
const SETTLE: f32 = 0.045;
/// Drawn above and below what shows, so a scroll never reaches a row that isn't measured yet.
const OVERDRAW: f32 = 900.0;
/// Rows whose text is kept laid out as blocks; past it they are read again.
const PARSED: usize = 2000;

/// What Watch mode was opened on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Target {
    /// Every session of a task, by key.
    Task(String),
    /// One session.
    Session {
        /// Its id.
        id: String,
        /// Its handle.
        handle: String,
    },
}

/// The open Watch mode.
#[derive(Debug, Clone)]
pub(crate) struct WatchState {
    /// What it was opened on.
    pub(crate) target: Target,
    /// The task's sessions to show, by id: the picked agents' tabs. One alone only picks the
    /// tab on show, and none shows them all, the newest first.
    pub(crate) picked: Vec<String>,
    /// The screen it opened from; Escape goes back there.
    pub(crate) from: Destination,
    /// It shows an earlier session of a terminal pane: the current session's tab goes back.
    pub(crate) pane: bool,
    /// The sessions, one tab each: by handle, each handle's oldest first.
    pub(crate) sessions: Vec<SessionInfo>,
    /// The tab on show.
    pub(crate) tab: usize,
    /// The filters.
    pub(crate) filters: Filters,
    /// Ask again when the session stores entries, and keep the newest selected.
    pub(crate) follow: bool,
    /// Keys go to the search box.
    pub(crate) typing: bool,
    /// The rows on show, oldest first.
    rows: Vec<Row>,
    /// Entries takod answered with.
    answered: usize,
    /// Whether the first answer came.
    pub(crate) loaded: bool,
    /// Why takod refused the query.
    pub(crate) error: Option<String>,
    /// Tools and files seen in the tab, for t and p.
    pub(crate) tools: Vec<String>,
    /// Files seen in the tab.
    pub(crate) paths: Vec<String>,
    /// The selected row.
    pub(crate) sel: usize,
    /// Entries shown open.
    pub(crate) open: HashSet<String>,
    /// The query the screen waits on; other answers are stale.
    pub(crate) pending: Option<QueryParams>,
    /// The page, which measures and draws only the rows near what shows.
    list: ListState,
    /// The next answer is to another question, so the page starts at its top.
    fresh: bool,
    /// What is left to scroll of j's and k's moves, in pixels, and when it last moved.
    glide: Cell<(f32, Option<Instant>)>,
    /// The rows' blocks, by id and whether open, once drawn.
    parsed: RefCell<HashMap<(String, bool), Arc<Content>>>,
}

impl WatchState {
    /// `known` are the sessions the app knows of the target's handle.
    fn new(
        target: Target,
        picked: Vec<String>,
        from: Destination,
        known: Vec<SessionInfo>,
    ) -> Self {
        let sessions = match &target {
            Target::Session { id, .. } if known.iter().any(|s| s.id == *id) => known,
            Target::Session { id, handle } => vec![SessionInfo {
                id: id.clone(),
                handle: handle.clone(),
                seq: 1,
                status: String::new(),
            }],
            Target::Task(_) => Vec::new(),
        };
        let tab = match &target {
            Target::Session { id, .. } => sessions.iter().position(|s| s.id == *id),
            Target::Task(_) => None,
        };
        Self {
            target,
            picked,
            from,
            pane: false,
            sessions,
            tab: tab.unwrap_or(0),
            filters: Filters::default(),
            follow: true,
            typing: false,
            rows: Vec::new(),
            answered: 0,
            loaded: false,
            error: None,
            tools: Vec::new(),
            paths: Vec::new(),
            sel: 0,
            open: HashSet::new(),
            pending: None,
            list: ListState::new(0, ListAlignment::Top, px(OVERDRAW)),
            fresh: true,
            glide: Cell::new((0.0, None)),
            parsed: RefCell::new(HashMap::new()),
        }
    }

    /// The session on show.
    #[must_use]
    pub(crate) fn session(&self) -> Option<&SessionInfo> {
        self.sessions.get(self.tab)
    }

    /// Shows `entries`, keeping the page where it is, or at its end while following.
    fn show(&mut self, entries: &[Item]) {
        let rows = model::rows(entries, &self.filters);
        let (gone, same) = model::kept(&self.rows, &rows);
        self.list
            .splice(gone + same..self.rows.len(), rows.len() - same);
        self.list.splice(0..gone, 0);
        let last = rows.len().saturating_sub(1);
        let sel = self.rows.get(self.sel).map(|r| r.id.as_str());
        self.sel = if self.follow {
            last
        } else if self.fresh {
            0
        } else {
            rows.iter()
                .position(|r| Some(r.id.as_str()) == sel)
                .unwrap_or(0)
        };
        if self.follow {
            self.list.set_follow_mode(FollowMode::Tail);
        } else if self.fresh {
            self.list.scroll_to(ListOffset::default());
        }
        self.fresh = false;
        self.rows = rows;
        self.answered = entries.len();
    }

    /// Follows the end of the page, or stays put.
    fn set_follow(&mut self, on: bool) {
        self.follow = on;
        self.glide.take();
        self.list.set_follow_mode(if on {
            self.sel = self.rows.len().saturating_sub(1);
            FollowMode::Tail
        } else {
            FollowMode::Normal
        });
    }

    /// What to draw for `r`.
    fn content(&self, r: &Row, open: bool) -> Arc<Content> {
        let key = (r.id.clone(), open);
        let mut parsed = self.parsed.borrow_mut();
        if let Some(c) = parsed.get(&key) {
            return Arc::clone(c);
        }
        if parsed.len() >= PARSED {
            parsed.clear();
        }
        let c = Arc::new(text::content(r, open));
        parsed.insert(key, Arc::clone(&c));
        c
    }

    /// Scrolls three lines (`by` 1 or -1) and moves the selection along.
    fn scroll(&mut self, by: isize, at_once: bool) {
        let view = self.list.viewport_bounds();
        let (left, last_frame) = self.glide.get();
        // Where a row will be once the scroll under way is done.
        let place = |ix: usize| {
            self.list.bounds_for_item(ix).map(|b| {
                (
                    f32::from(b.top() - view.top()) - left,
                    f32::from(b.bottom() - view.top()) - left,
                )
            })
        };
        let height = f32::from(view.size.height);
        let down = by > 0;
        let room = if down {
            place(self.rows.len().saturating_sub(1)).is_none_or(|(_, end)| end > height + 1.0)
        } else {
            place(0).is_none_or(|(top, _)| top < -1.0)
        };
        let last_row = self.rows.len().saturating_sub(1);
        if !room && self.sel == if down { last_row } else { 0 } {
            self.go_round(down);
            return;
        }
        let go = if room {
            STEP.copysign(if down { 1.0 } else { -1.0 })
        } else {
            0.0
        };
        let (mut at, mut first, mut last) = (self.sel, None, self.sel);
        for ix in self.list.logical_scroll_top().item_ix.saturating_sub(40)..self.rows.len() {
            let Some((top, end)) = place(ix) else {
                if first.is_some() {
                    break;
                }
                continue;
            };
            let (top, end) = (top - go, end - go);
            if end <= 0.0 {
                continue;
            }
            if top >= height {
                break;
            }
            first.get_or_insert(ix);
            last = ix;
            if top <= height * 0.4 {
                at = ix;
            }
        }
        let seen = first.map_or((0, self.rows.len().saturating_sub(1)), |f| (f, last));
        self.sel = model::step(self.sel, down, room, at, seen);
        if at_once {
            self.list.scroll_by(px(go));
        } else {
            self.glide.set((
                (left + go).clamp(-height.max(STEP), height.max(STEP)),
                last_frame,
            ));
        }
    }

    /// From the last entry to the first (`down`), or from the first to the last.
    fn go_round(&mut self, down: bool) {
        self.set_follow(false);
        if down {
            self.sel = 0;
            self.list.scroll_to(ListOffset::default());
        } else {
            self.sel = self.rows.len().saturating_sub(1);
            self.list.scroll_to_end();
        }
    }

    /// Moves the page one frame closer to where j and k sent it.
    fn animate(&self, window: &Window) {
        let (left, last) = self.glide.get();
        if left == 0.0 {
            return;
        }
        let now = Instant::now();
        // The first frame moves as one frame at 60 Hz, so a key shows at once.
        let dt = last.map_or(1.0 / 60.0, |l| (now - l).as_secs_f32());
        let step = left * (1.0 - (-dt / SETTLE).exp());
        if (left - step).abs() < 0.5 {
            self.list.scroll_by(px(left));
            self.glide.take();
        } else {
            self.list.scroll_by(px(step));
            self.glide.set((left - step, Some(now)));
            window.request_animation_frame();
        }
    }

    /// The query for what the screen wants now: the task's sessions first, then the tab's
    /// entries.
    fn query(&self) -> Option<QueryParams> {
        match (self.session(), &self.target) {
            (Some(s), _) => Some(self.filters.params(&s.id)),
            (None, Target::Task(key)) => Some(QueryParams {
                task: Some(key.clone()),
                limit: Some(1),
                ..QueryParams::default()
            }),
            (None, Target::Session { .. }) => None,
        }
    }
}

impl TakoApp {
    /// Whether Watch mode is what shows.
    pub(crate) fn on_watch(&self) -> bool {
        self.watch.is_some() && self.shell.destination == Destination::Sessions
    }

    /// Leaves Watch mode, if it is open, for another view of the Sessions screen.
    pub(crate) fn drop_watch(&mut self) {
        if self.watch.take().is_some()
            && let Some(c) = &self.control
        {
            c.send(Request::Watch(None));
        }
    }

    /// Opens Watch mode on `target`, over the Sessions screen, with the `picked` sessions of a
    /// task (see [`WatchState::picked`]).
    pub(crate) fn open_watch(
        &mut self,
        target: Target,
        picked: Vec<String>,
        cx: &mut Context<Self>,
    ) {
        let from = match &self.watch {
            Some(w) if self.on_watch() => w.from,
            _ => self.shell.destination,
        };
        let known = match &target {
            Target::Session { handle, .. } => {
                session_tabs::lineage(self.store.work.as_deref(), handle)
            }
            Target::Task(_) => Vec::new(),
        };
        let state = WatchState::new(target, picked, from, known);
        // Scrolling back with the wheel pauses following, as k does.
        let (app, page) = (cx.entity().downgrade(), state.list.clone());
        state.list.set_scroll_handler(move |e, _, cx| {
            let following = e.is_following_tail;
            let _ = app.update(cx, |app, _| {
                if let Some(w) = app.watch.as_mut() {
                    w.glide.take();
                    w.follow &= following;
                }
            });
            if !following {
                // The page is in use until this returns.
                let page = page.clone();
                cx.defer(move |_| page.set_follow_mode(FollowMode::Normal));
            }
        });
        self.watch = Some(state);
        self.go(Destination::Sessions, cx);
        self.watch_send(cx);
    }

    /// Back to the screen it opened from (Escape), stopping the query.
    pub(crate) fn close_watch(&mut self, cx: &mut Context<Self>) {
        let Some(w) = self.watch.take() else {
            return;
        };
        if let Some(c) = &self.control {
            c.send(Request::Watch(None));
        }
        self.go(w.from, cx);
        cx.notify();
    }

    /// w: Watch mode for what the screen has selected: a session, or a task's agents.
    pub(crate) fn watch_key(&mut self, cx: &mut Context<Self>) {
        if self.shell.destination == Destination::Sessions {
            self.go_watch(cx);
        } else if let Some(task) = self.current_task() {
            self.watch_task(&task, cx);
        } else {
            self.toast("Pick a task or a session to watch".into(), cx);
        }
    }

    /// Leader g w: Watch mode for the focused or selected session.
    pub(crate) fn go_watch(&mut self, cx: &mut Context<Self>) {
        // A shell has no transcript: its task's agents do.
        if self
            .sessions
            .cur()
            .is_some_and(crate::terminal::TermPane::shell)
        {
            if let Some(task) = self.pane_task() {
                self.watch_task(&task, cx);
            }
            return;
        }
        let target = self
            .sessions
            .cur()
            .map(|p| (p.session.clone(), p.handle.clone()))
            .or_else(|| self.selected_row());
        match target {
            Some((id, handle)) => {
                self.open_watch(Target::Session { id, handle }, Vec::new(), cx);
            }
            None => self.toast("No session to watch yet".into(), cx),
        }
    }

    /// w in Watch mode: the tab's session as a terminal pane.
    pub(crate) fn watch_attach_key(&mut self, cx: &mut Context<Self>) {
        let Some(w) = self.watch.as_ref() else {
            return;
        };
        let Some(on) = w.session() else {
            return;
        };
        // A closed session has no terminal: its agent's current one opens instead.
        let live = w
            .sessions
            .iter()
            .find(|s| s.handle == on.handle && session_tabs::current(s))
            .cloned();
        match live {
            Some(s) => self.watch_attach(s, cx),
            None => {
                let text = format!("{}'s sessions are all closed", on.handle);
                self.toast(text, cx);
            }
        }
    }

    fn watch_attach(&mut self, s: SessionInfo, cx: &mut Context<Self>) {
        self.open_terminal(s.id, s.handle, cx);
    }

    /// Sends the query the screen wants and waits for its answer.
    fn watch_send(&mut self, cx: &mut Context<Self>) {
        let Some(w) = self.watch.as_mut() else {
            return;
        };
        let Some(params) = w.query() else {
            return;
        };
        w.pending = Some(params.clone());
        let follow = w.follow;
        let sent = self.control.as_ref().is_some_and(|c| {
            c.send(Request::Watch(Some(WatchQuery {
                params: params.clone(),
                follow,
            })))
        });
        if !sent {
            self.toast("Can't reach takod".into(), cx);
        }
        cx.notify();
    }

    /// takod's answer to a query; answers to an older query are dropped.
    pub(crate) fn watch_result(
        &mut self,
        params: &QueryParams,
        result: Result<QueryResult, String>,
        cx: &mut Context<Self>,
    ) {
        let Some(w) = self.watch.as_mut() else {
            return;
        };
        if w.pending.as_ref() != Some(params) {
            return;
        }
        let r = match result {
            Ok(r) => r,
            Err(e) => {
                w.error = Some(e);
                w.loaded = true;
                cx.notify();
                return;
            }
        };
        w.error = None;
        // A session's status and number come with every answer.
        for info in &r.sessions {
            if let Some(s) = w.sessions.iter_mut().find(|s| s.id == info.id) {
                s.clone_from(info);
            }
        }
        if params.session.is_none() {
            // The task's sessions: one tab each, the newest current one on show. With agents
            // picked, only theirs, the first on show; one agent opens on its tab among the rest.
            let show = w
                .picked
                .iter()
                .find(|id| r.sessions.iter().any(|s| s.id == **id))
                .cloned()
                .or_else(|| {
                    r.sessions
                        .get(session_tabs::newest(&r.sessions))
                        .map(|s| s.id.clone())
                });
            let handles: Vec<String> = r
                .sessions
                .iter()
                .filter(|s| w.picked.len() < 2 || w.picked.contains(&s.id))
                .map(|s| s.handle.clone())
                .collect();
            w.sessions = r.sessions;
            if !handles.is_empty() {
                w.sessions.retain(|s| handles.contains(&s.handle));
                // An agent's sessions sit together, agents in the order they started.
                w.sessions
                    .sort_by_key(|s| handles.iter().position(|h| *h == s.handle));
            }
            w.tab = w
                .sessions
                .iter()
                .position(|s| Some(&s.id) == show.as_ref())
                .unwrap_or(0);
            if w.sessions.is_empty() {
                w.loaded = true;
                cx.notify();
                return;
            }
            self.watch_send(cx);
            return;
        }
        w.loaded = true;
        for t in model::options(r.entries.iter().map(|e| &e.tool_name)) {
            if !w.tools.contains(&t) {
                w.tools.push(t);
            }
        }
        for p in model::options(r.entries.iter().map(|e| &e.file_path)) {
            if !w.paths.contains(&p) {
                w.paths.push(p);
            }
        }
        w.tools.sort_unstable();
        w.paths.sort_unstable();
        w.show(&r.entries);
        cx.notify();
    }

    /// Changes the filters or tab with `f` and asks takod again.
    pub(crate) fn watch_change(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut WatchState)) {
        let Some(w) = self.watch.as_mut() else {
            return;
        };
        f(w);
        w.sel = 0;
        w.fresh = true;
        w.glide.take();
        self.watch_send(cx);
    }

    /// Shows tab `i` (past the last is the first again), with its own tools and files.
    fn watch_tab(&mut self, i: usize, cx: &mut Context<Self>) {
        self.watch_change(cx, |w| {
            if !w.sessions.is_empty() {
                w.tab = i % w.sessions.len();
                w.rows.clear();
                w.answered = 0;
                w.list.reset(0);
                w.parsed.take();
                w.tools.clear();
                w.paths.clear();
                w.filters.tool = None;
                w.filters.path = None;
            }
        });
    }

    /// l and h: the next or previous session tab.
    fn watch_tab_step(&mut self, by: isize, cx: &mut Context<Self>) {
        let (at, n) = self
            .watch
            .as_ref()
            .map_or((0, 0), |w| (w.tab, w.sessions.len()));
        if n > 1 {
            self.watch_tab(crate::keys::wrap(at, by, n), cx);
        }
    }

    /// A click on `s`'s tab: its transcript, or its terminal when Watch opened from there and
    /// `s` is the current session.
    fn watch_pick(&mut self, s: &SessionInfo, cx: &mut Context<Self>) {
        let Some(w) = self.watch.as_ref() else {
            return;
        };
        if w.pane && session_tabs::current(s) {
            self.watch_attach(s.clone(), cx);
        } else if let Some(i) = w.sessions.iter().position(|x| x.id == s.id) {
            self.watch_tab(i, cx);
        }
    }

    /// A click on `s`'s tab in a terminal pane. An earlier session has no program and its screen
    /// was cleared, so its transcript shows, with the same tabs.
    pub(crate) fn pane_tab(&mut self, s: &SessionInfo, cx: &mut Context<Self>) {
        if session_tabs::current(s) {
            return;
        }
        let target = Target::Session {
            id: s.id.clone(),
            handle: s.handle.clone(),
        };
        self.open_watch(target, Vec::new(), cx);
        if let Some(w) = self.watch.as_mut() {
            w.pane = true;
        }
    }

    /// Follows the sessions takod lists: new tabs show, and when the one on show closes for a
    /// newer one (its conversation was cleared) Watch goes on there while it follows.
    pub(crate) fn watch_sync(&mut self, cx: &mut Context<Self>) {
        let work = self.store.work.as_deref();
        let Some(w) = self.watch.as_mut() else {
            return;
        };
        let Some(on) = w.session().cloned() else {
            return;
        };
        let mut handles: Vec<&str> = w.sessions.iter().map(|s| s.handle.as_str()).collect();
        handles.dedup();
        let mut next: Vec<SessionInfo> = Vec::new();
        for h in handles {
            let known = session_tabs::lineage(work, h);
            if known.is_empty() {
                next.extend(w.sessions.iter().filter(|s| s.handle == h).cloned());
            } else {
                next.extend(known);
            }
        }
        if next == w.sessions {
            return;
        }
        let Some(at) = next.iter().position(|s| s.id == on.id) else {
            return;
        };
        let moved = w.follow && session_tabs::current(&on) && !session_tabs::current(&next[at]);
        let newer = next
            .iter()
            .position(|s| moved && s.handle == on.handle && session_tabs::current(s));
        w.sessions = next;
        w.tab = at;
        if let Some(i) = newer {
            self.watch_tab(i, cx);
        }
        cx.notify();
    }

    /// The tabs above the transcript: one per agent when there are several, then the sessions
    /// of the agent on show when it had more than one.
    fn watch_tabs(&self, w: &WatchState) -> Option<AnyElement> {
        let on = w.session()?;
        if w.sessions.len() < 2 {
            return None;
        }
        let t = &self.theme;
        let mut handles: Vec<&str> = w.sessions.iter().map(|s| s.handle.as_str()).collect();
        handles.dedup();
        let agents = handles.iter().map(|h| {
            let shown = *h == on.handle;
            let own: Vec<SessionInfo> = w
                .sessions
                .iter()
                .filter(|s| s.handle == *h)
                .cloned()
                .collect();
            let first = own.get(session_tabs::newest(&own)).cloned();
            div()
                .id(SharedString::from(format!("watch-agent-{h}")))
                .flex()
                .items_center()
                .gap(px(7.0))
                .px(px(10.0))
                .py(px(6.0))
                .cursor_pointer()
                .border_b_2()
                .border_color(if shown {
                    hsla(t.c.accent)
                } else {
                    gpui::transparent_black()
                })
                .when(!shown, |d| d.opacity(0.7).hover(|s| s.bg(hsla(t.c.hover))))
                .on_click(with_app(move |app, _: &gpui::ClickEvent, cx| {
                    if let Some(s) = &first {
                        app.watch_pick(s, cx);
                    }
                }))
                .child(self.agent_avatar(h, 18.0))
                .child(crate::components::look::handle(self, h))
        });
        let agents = (handles.len() > 1).then(|| {
            div()
                .flex()
                .flex_row()
                .flex_wrap()
                .gap(px(4.0))
                .border_b_1()
                .border_color(hsla(t.c.line))
                .children(agents)
        });
        let own: Vec<SessionInfo> = w
            .sessions
            .iter()
            .filter(|s| s.handle == on.handle)
            .cloned()
            .collect();
        let sessions = self.session_tabs("watch", &own, &on.id, |app, s, cx| {
            app.watch_pick(s, cx);
        });
        let hint = self
            .key_hint("watch.next_tab@watch")
            .unwrap_or_else(|| "g t".into());
        Some(
            div()
                .flex()
                .flex_col()
                .gap(px(8.0))
                .children(agents)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.0))
                        .children(sessions.map(|s| s.flex_shrink(1.0).min_w_0().rounded(px(8.0))))
                        .child(div().flex_1())
                        .child(
                            div()
                                .flex_none()
                                .text_size(px(t.sizes.small))
                                .text_color(hsla(t.c.fg3))
                                .child(format!("{hint} next tab")),
                        ),
                )
                .into_any_element(),
        )
    }

    /// j and k: scroll the page, and take the selection along.
    pub(crate) fn watch_move(&mut self, by: isize, cx: &mut Context<Self>) {
        let still = self.prefs.reduce_motion;
        let Some(w) = self.watch.as_mut() else {
            return;
        };
        if w.rows.is_empty() {
            return;
        }
        if matches!(by, FIRST | LAST) {
            // Going round from the last entry shows the first, and the other way about.
            if by == FIRST || !w.follow {
                w.go_round(by == FIRST);
            }
            cx.notify();
            return;
        }
        // Moving up reads back, so it pauses following.
        if by < 0 && w.follow {
            w.set_follow(false);
        }
        w.scroll(by, still);
        cx.notify();
    }

    /// Selects row `ix` (a click on it).
    fn watch_select(&mut self, ix: usize, cx: &mut Context<Self>) {
        if let Some(w) = self.watch.as_mut() {
            w.sel = ix.min(w.rows.len().saturating_sub(1));
            cx.notify();
        }
    }

    fn watch_selected(&self) -> Option<Row> {
        let w = self.watch.as_ref()?;
        w.rows.get(w.sel).cloned()
    }

    /// enter or z a: show or fold the selected entry's body.
    pub(crate) fn watch_fold(&mut self, cx: &mut Context<Self>) {
        let Some(row) = self.watch_selected() else {
            return;
        };
        let Some(w) = self.watch.as_mut() else {
            return;
        };
        if !w.open.remove(&row.id) {
            if w.content(&row, false).hidden == 0 {
                // It already shows all it has.
                return;
            }
            w.open.insert(row.id);
        }
        w.list.remeasure_items(w.sel..w.sel + 1);
        cx.notify();
    }

    /// o: opens the selected entry's file with the system's app, while it is still there.
    pub(crate) fn watch_open_file(&mut self, cx: &mut Context<Self>) {
        let Some(row) = self.watch_selected() else {
            return;
        };
        let Some(file) = row.file else {
            self.toast("This entry has no file".into(), cx);
            return;
        };
        let path = std::path::Path::new(&file);
        if path.is_absolute() && path.exists() {
            cx.open_with_system(path);
            self.toast(format!("Opened {file}"), cx);
        } else if path.is_absolute() {
            self.toast(
                format!("{file} is gone (its worktree was removed); the transcript keeps the edit"),
                cx,
            );
        } else {
            // A relative path is relative to a worktree takod doesn't name here.
            self.watch_change(cx, |w| w.filters.path = Some(file.clone()));
            self.toast(format!("Showing the entries for {file}"), cx);
        }
    }

    /// y: copies the selected entry.
    pub(crate) fn watch_copy(&mut self, cx: &mut Context<Self>) {
        let Some(row) = self.watch_selected() else {
            return;
        };
        cx.write_to_clipboard(ClipboardItem::new_string(row.body.unwrap_or(row.summary)));
        self.toast("Copied the entry".into(), cx);
    }

    /// A keystroke while typing a search; true when it was used.
    pub(crate) fn watch_search_key(&mut self, ks: &Keystroke, cx: &mut Context<Self>) -> bool {
        let Some(key) = crate::keys::plain_key(ks) else {
            return false;
        };
        if self.watch.is_none() {
            return false;
        }
        match key.as_str() {
            "escape" => {
                let empty = self.watch.as_mut().is_none_or(|w| {
                    w.typing = false;
                    w.filters.search.is_empty()
                });
                if empty {
                    cx.notify();
                } else {
                    self.watch_change(cx, |w| w.filters.search.clear());
                }
            }
            "enter" => {
                if let Some(w) = self.watch.as_mut() {
                    w.typing = false;
                }
                cx.notify();
            }
            "backspace" => self.watch_change(cx, |w| {
                w.filters.search.pop();
            }),
            k if k.chars().count() == 1 || k == "space" => {
                let text = if k == "space" { " " } else { k }.to_owned();
                self.watch_change(cx, |w| w.filters.search.push_str(&text));
            }
            _ => return false,
        }
        true
    }

    /// Watch mode's actions.
    pub(crate) fn watch_actions(
        &self,
        root: gpui::Stateful<gpui::Div>,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        use crate::shell::actions::{
            GoWatch, WatchAttach, WatchCopy, WatchFold, WatchFollow, WatchKinds, WatchNextTab,
            WatchOpenFile, WatchPath, WatchPrevTab, WatchSearch, WatchToggleView, WatchTool,
        };
        macro_rules! act {
            ($root:expr, $action:ty, $run:expr) => {
                $root.on_action(cx.listener(|app, _: &$action, _, cx| {
                    if app.on_watch() {
                        let run: fn(&mut TakoApp, &mut Context<TakoApp>) = $run;
                        run(app, cx);
                    }
                }))
            };
        }
        let root = root.on_action(cx.listener(|app, _: &GoWatch, _, cx| app.go_watch(cx)));
        let root = act!(root, WatchToggleView, |a, cx| a.watch_change(cx, |w| {
            w.filters.view = match w.filters.view {
                View::Everything => View::Minimal,
                View::Minimal => View::Everything,
            };
            w.filters.group = None;
        }));
        let root = act!(root, WatchNextTab, |a, cx| a.watch_tab_step(1, cx));
        let root = act!(root, WatchPrevTab, |a, cx| a.watch_tab_step(-1, cx));
        let root = act!(root, WatchFold, |a, cx| a.watch_fold(cx));
        let root = act!(root, WatchFollow, |a, cx| {
            let follow = a.watch.as_mut().map(|w| {
                w.set_follow(!w.follow);
                w.follow
            });
            a.watch_send(cx);
            let text = if follow == Some(true) {
                "Following new entries"
            } else {
                "Paused: new entries wait until you follow again (F)"
            };
            a.toast(text.into(), cx);
        });
        let root = act!(root, WatchSearch, |a, cx| {
            if let Some(w) = a.watch.as_mut() {
                w.typing = true;
            }
            cx.notify();
        });
        let root = act!(root, WatchKinds, |a, cx| a
            .watch_change(cx, |w| w.filters.cycle_group()));
        let root = act!(root, WatchTool, |a, cx| a.watch_change(cx, |w| {
            w.filters.tool = model::next_option(&w.tools, w.filters.tool.as_deref());
        }));
        let root = act!(root, WatchPath, |a, cx| a.watch_change(cx, |w| {
            w.filters.path = model::next_option(&w.paths, w.filters.path.as_deref());
        }));
        let root = act!(root, WatchOpenFile, |a, cx| a.watch_open_file(cx));
        let root = act!(root, WatchCopy, |a, cx| a.watch_copy(cx));
        act!(root, WatchAttach, |a, cx| a.watch_attach_key(cx))
    }

    /// The screen.
    pub(crate) fn watch_view(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let t = Arc::clone(&self.theme);
        let Some(w) = &self.watch else {
            return div().into_any_element();
        };
        if !w.loaded {
            return StateView::loading(&t, "Reading the transcript…").into_any_element();
        }
        if let Some(e) = &w.error {
            return StateView::error(
                &t,
                "Can't read the transcript",
                format!("{e}. Press Escape to go back."),
            )
            .into_any_element();
        }
        let Some(s) = w.session() else {
            let what = match &w.target {
                Target::Task(k) => k.clone(),
                Target::Session { handle, .. } => handle.clone(),
            };
            return StateView::empty(
                &t,
                format!("{what} has no sessions yet"),
                "Agents' sessions show here once they start. Press Escape to go back.",
            )
            .into_any_element();
        };
        w.animate(window);
        let hint = |id: &str, fallback: &str| self.key_hint(id).unwrap_or_else(|| fallback.into());
        let header = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(10.0))
            .child(
                div()
                    .font(t.fonts.mono.clone())
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(s.handle.clone()),
            )
            .when(!s.status.is_empty(), |d| {
                d.child(StatusBadge::new(&t, s.status.clone()))
            })
            .child(pill(&t, "Read-only"))
            .child(div().flex_1())
            .child(chip(
                &t,
                if w.follow { "Following" } else { "Paused" },
                &hint("watch.follow_live@watch", "F"),
                w.follow,
            ))
            .child(chip(
                &t,
                match w.filters.view {
                    View::Minimal => "Minimal",
                    View::Everything => "Everything",
                },
                &hint("watch.toggle_view@watch", "m"),
                w.filters.view == View::Minimal,
            ));
        let tabs = self.watch_tabs(w);
        let search_label: SharedString = if w.typing {
            format!("Search: {}▏", w.filters.search).into()
        } else if w.filters.search.is_empty() {
            "Search".into()
        } else {
            format!("Search: {}", w.filters.search).into()
        };
        let filters = div()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(px(8.0))
            .child(chip(
                &t,
                &format!(
                    "Kinds: {}",
                    w.filters.group.map_or("all", model::Group::label)
                ),
                &hint("watch.pick_kinds@watch", "f"),
                w.filters.group.is_some(),
            ))
            .child(chip(
                &t,
                &format!("Tool: {}", w.filters.tool.as_deref().unwrap_or("any")),
                &hint("watch.filter_tool@watch", "t"),
                w.filters.tool.is_some(),
            ))
            .child(chip(
                &t,
                &format!("File: {}", w.filters.path.as_deref().unwrap_or("any")),
                &hint("watch.filter_path@watch", "p"),
                w.filters.path.is_some(),
            ))
            .child(chip(
                &t,
                &search_label,
                &hint("watch.search@watch", "/"),
                w.typing || !w.filters.search.is_empty(),
            ))
            .child(div().flex_1())
            .child(
                div()
                    .text_size(px(t.sizes.small))
                    .text_color(hsla(t.c.fg3))
                    .child(model::count_line(w.rows.len(), w.answered, w.filters.any())),
            );
        let list = if w.rows.is_empty() {
            div()
                .p(px(40.0))
                .text_color(hsla(t.c.fg3))
                .child(if w.filters.any() {
                    "No entries match these filters. Press f, t, p or m to show more, or Escape in the search box to clear it."
                } else {
                    "No entries yet."
                })
                .into_any_element()
        } else {
            let handle = s.handle.clone();
            // The status that came with the entries is as old as they are; the Sessions
            // screen's is live.
            let status = self.store.finder.rows.iter().find(|r| r.id == s.id);
            let working = matches!(
                status.map_or(s.status.as_str(), |r| r.status.as_str()),
                "starting" | "running" | "waiting_approval"
            );
            list(
                w.list.clone(),
                cx.processor(move |app: &mut Self, ix: usize, _, cx| {
                    let Some((w, r)) = app.watch.as_ref().and_then(|w| Some((w, w.rows.get(ix)?)))
                    else {
                        return div().into_any_element();
                    };
                    let open = w.open.contains(&r.id);
                    let place = flow::Place {
                        ix,
                        above: ix
                            .checked_sub(1)
                            .and_then(|i| w.rows.get(i))
                            .map(|r| r.look),
                        joined_below: w.rows.get(ix + 1).is_some_and(|r| r.joined),
                        last: ix + 1 == w.rows.len(),
                        selected: ix == w.sel,
                        open,
                        working,
                    };
                    flow::row(app, r, &w.content(r, open), &place, &handle, cx)
                }),
            )
            .flex_1()
            .min_h_0()
            .w_full()
            .into_any_element()
        };
        let footer = div()
            .flex()
            .flex_row()
            .gap(px(12.0))
            .text_size(px(t.sizes.small))
            .text_color(hsla(t.c.fg3))
            .child(format!(
                "{} show · {} open the file · {} copy · {} terminals · esc back",
                hint("watch.toggle_fold@watch", "z a"),
                hint("watch.open_file@watch", "o"),
                hint("watch.copy_entry@watch", "y"),
                hint("session.attach@watch", "w"),
            ));
        div()
            .id("watch")
            .size_full()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .p(px(16.0))
            .child(header)
            .children(tabs)
            .child(filters)
            .child(list)
            .child(footer)
            .on_click(cx.listener(|_, _, _, _| {}))
            .into_any_element()
    }
}

fn pill(t: &Arc<Theme>, text: &'static str) -> impl IntoElement {
    div()
        .px(px(8.0))
        .py(px(1.0))
        .rounded(px(8.0))
        .bg(hsla(t.c.raised2))
        .text_size(px(t.sizes.small))
        .text_color(hsla(t.c.fg2))
        .child(text)
}

fn chip(t: &Arc<Theme>, label: &str, key: &str, on: bool) -> impl IntoElement {
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .px(px(9.0))
        .py(px(3.0))
        .rounded(px(12.0))
        .border_1()
        .border_color(hsla(if on { t.c.accent_ring } else { t.c.line2 }))
        .when(on, |d| d.bg(hsla(t.c.accent_soft)))
        .text_size(px(t.sizes.small))
        .text_color(hsla(if on { t.c.accent_fg } else { t.c.fg2 }))
        .child(label.to_owned())
        .child(Kbd::new(t, key.to_owned()))
}

#[cfg(test)]
mod tests;
