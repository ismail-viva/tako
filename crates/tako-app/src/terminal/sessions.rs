//! The Sessions screen (step 7.7): a strip of sessions by task and agent with their status and
//! filters, open panes side by side in one of four layouts, zoom, focus moves (the leader's
//! `w h/j/k/l`), stop, resume and restart, and the layout saved between runs.

use std::path::PathBuf;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement, Styled as _, div, px,
};

use tako_proto::session::SHELL_PREFIX;

use super::layout::{self, Direction, Layout, Rect, Saved, SavedPane};
use super::{Scroll, TermPane, TermRequest};
use crate::app::TakoApp;
use crate::components::badge::{Kbd, StatusBadge};
use crate::components::hsla;
use crate::components::icon::{Icon, path};
use crate::confirm::{Confirm, ConfirmAction, SessionAct};
use crate::parts::Part;
use crate::refs::Ref;
use crate::selection::SelectText as _;
use crate::shell::actions::{
    LayoutCycle, PaneDown, PaneEarlier, PaneLater, PaneLeft, PaneRight, PaneUp, PaneZoom,
    RestartSession, ResumeSession, ScrollBottom, ScrollDown, ScrollHalfDown, ScrollHalfUp,
    ScrollPageDown, ScrollPageUp, ScrollTop, ScrollUp, SessionFilter, SessionNext, SessionOnly,
    SessionPrev, SessionToggle, StopSession,
};
use crate::store::SessionRow;

/// Whether a session with `status` has a program running.
#[must_use]
pub(crate) fn live(status: &str) -> bool {
    matches!(status, "starting" | "running" | "idle" | "waiting_approval")
}

/// The strip's status filters (`f` cycles them).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Filter {
    /// Every open session.
    #[default]
    All,
    /// Starting, running or idle.
    Running,
    /// Waiting on an approval.
    NeedsYou,
    /// No program: stopped, interrupted, completed or failed.
    Stopped,
}

impl Filter {
    /// Every filter, in the order `f` cycles them.
    pub(crate) const ALL: [Self; 4] = [Self::All, Self::Running, Self::NeedsYou, Self::Stopped];

    /// Whether a session with `status` passes.
    #[must_use]
    pub(crate) fn passes(self, status: &str) -> bool {
        match self {
            Self::All => true,
            Self::Running => matches!(status, "starting" | "running" | "idle"),
            Self::NeedsYou => status == "waiting_approval",
            Self::Stopped => matches!(status, "interrupted" | "stopped" | "completed" | "failed"),
        }
    }

    /// The chip's label.
    #[must_use]
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Running => "Running",
            Self::NeedsYou => "Needs you",
            Self::Stopped => "Stopped",
        }
    }

    /// The next filter.
    #[must_use]
    pub(crate) fn next(self) -> Self {
        let i = Self::ALL.iter().position(|f| *f == self).unwrap_or(0);
        Self::ALL[(i + 1) % Self::ALL.len()]
    }
}

/// The part of the Sessions screen h and l move in; j and k go from one to the other.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Zone {
    /// The strip of session cards.
    #[default]
    Strip,
    /// Attach, Watch and Terminal, over the panes.
    Modes,
}

/// What Enter opens for the selected session, from the buttons over the panes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Mode {
    /// Its terminal.
    #[default]
    Attach,
    /// Its terminal, read-only.
    Watch,
    /// Your shell in its task's workspaces.
    Terminal,
}

impl Mode {
    /// Every mode, left to right.
    pub(crate) const ALL: [Self; 3] = [Self::Attach, Self::Watch, Self::Terminal];
}

/// The Sessions screen's state.
#[derive(Debug, Default)]
pub(crate) struct Sessions {
    /// The open panes, in layout order.
    pub(crate) panes: Vec<TermPane>,
    /// The focused pane.
    pub(crate) focus: usize,
    /// How the panes share the screen.
    pub(crate) layout: Layout,
    /// The window is taller than wide, so Auto stacks panes first.
    pub(crate) tall: bool,
    /// The focused pane fills the screen.
    pub(crate) zoom: bool,
    /// Where h and l move.
    pub(crate) zone: Zone,
    /// The button h and l are on, in [`Zone::Modes`].
    pub(crate) mode: Mode,
    /// The strip's selected row (of the filtered rows).
    pub(crate) cursor: usize,
    /// The strip's status filter.
    pub(crate) filter: Filter,
    /// Where the layout is saved.
    pub(crate) file: Option<PathBuf>,
    /// The strip's scroll, kept on the selected card.
    pub(crate) strip: gpui::ScrollHandle,
    /// The focused pane's right-click menu, where it opened (window coordinates).
    pub(crate) menu: Option<gpui::Point<gpui::Pixels>>,
    /// The Watch pages of the panes that show their session as one, by session. A page stays
    /// when its pane goes back to the terminal, so it is as it was left.
    pub(crate) reads: std::collections::HashMap<String, crate::watch::WatchState>,
    /// The screen a page was opened from: Escape goes back there.
    pub(crate) from: Option<crate::shell::nav::Destination>,
    /// The queries last sent to takod for those pages.
    pub(crate) asked: Vec<tako_proto::transcript::QueryParams>,
}

impl Sessions {
    /// The panes and layout saved in `file`, before they attach (the connection attaches them
    /// once it is up).
    #[must_use]
    pub(crate) fn restore(file: PathBuf) -> Self {
        let saved = Saved::load(&file);
        let mut panes: Vec<TermPane> = Vec::new();
        for p in saved.panes {
            if !panes.iter().any(|q| q.session == p.id) {
                let page = p.watch;
                let mut pane = TermPane::new(p.id, p.handle, p.watch || !p.live);
                pane.page = page;
                pane.was_watch = p.watch;
                pane.live = p.live;
                panes.push(pane);
            }
        }
        Self {
            focus: saved.focus.min(panes.len().saturating_sub(1)),
            zoom: saved.zoom && !panes.is_empty(),
            panes,
            layout: saved.layout,
            file: Some(file),
            ..Self::default()
        }
    }

    /// The focused pane.
    #[must_use]
    pub(crate) fn cur(&self) -> Option<&TermPane> {
        self.panes.get(self.focus)
    }

    /// The focused pane, to change.
    pub(crate) fn cur_mut(&mut self) -> Option<&mut TermPane> {
        self.panes.get_mut(self.focus)
    }

    /// The pane showing `session`.
    #[must_use]
    pub(crate) fn find(&self, session: &str) -> Option<usize> {
        self.panes.iter().position(|p| p.session == session)
    }

    /// What gets saved.
    #[must_use]
    pub(crate) fn saved(&self) -> Saved {
        Saved {
            panes: self
                .panes
                .iter()
                .map(|p| SavedPane {
                    id: p.session.clone(),
                    handle: p.handle.clone(),
                    watch: p.page || (p.watch && !p.watch_only && p.subscription.is_some()),
                    live: p.live,
                })
                .collect(),
            layout: self.layout,
            zoom: self.zoom,
            focus: self.focus,
        }
    }

    /// Saves the layout (best effort: a failed write only loses it for the next run).
    pub(crate) fn save(&self) {
        if let Some(file) = &self.file
            && let Err(e) = self.saved().save(file)
        {
            tracing::warn!(error = %e, "can't save the sessions layout");
        }
    }

    /// The layout's rects, unzoomed.
    #[must_use]
    pub(crate) fn split(&self) -> Vec<Rect> {
        layout::rects(self.panes.len(), self.layout, self.tall)
    }

    /// The panes' rects: the layout's, or the focused pane alone when zoomed.
    #[must_use]
    pub(crate) fn rects(&self) -> Vec<(usize, Rect)> {
        let all = self.split();
        if self.zoom {
            all.into_iter()
                .enumerate()
                .filter(|(i, _)| *i == self.focus)
                .map(|(i, _)| {
                    (
                        i,
                        Rect {
                            x: 0.0,
                            y: 0.0,
                            w: 1.0,
                            h: 1.0,
                        },
                    )
                })
                .collect()
        } else {
            all.into_iter().enumerate().collect()
        }
    }
}

impl TakoApp {
    /// Follows what takod says of the open panes' sessions: a session whose program ended keeps
    /// its last screen, one that runs again attaches again, and a conversation that was cleared
    /// goes on in the session that took over its program.
    pub(crate) fn sessions_sync(&mut self, cx: &mut Context<Self>) {
        let typed_to = self
            .sessions
            .cur()
            .filter(|p| p.typing() && !p.shell())
            .map(|p| p.handle.clone());
        let rows = &self.store.finder.rows;
        let open: Vec<String> = self
            .sessions
            .panes
            .iter()
            .map(|p| p.session.clone())
            .collect();
        let mut calls = Vec::new();
        let mut moved = Vec::new();
        for p in self.sessions.panes.iter_mut().filter(|p| !p.shell()) {
            match rows.iter().find(|r| r.id == p.session) {
                Some(r) if live(&r.status) => {
                    p.status.clone_from(&r.status);
                    if p.subscription.is_none() && !p.live {
                        calls.push(p.revive());
                    }
                }
                Some(r) if p.subscription.is_some() => p.ended(r.status.clone()),
                Some(r) => p.status.clone_from(&r.status),
                None => {
                    let next = rows
                        .iter()
                        .find(|r| r.handle == p.handle && live(&r.status) && !open.contains(&r.id));
                    if let Some(next) = next {
                        if let Some(subscription) = p.subscription.take() {
                            calls.push(TermRequest::Detach {
                                session: p.session.clone(),
                                subscription,
                            });
                        } else {
                            p.watch = p.was_watch;
                        }
                        let was = std::mem::replace(&mut p.session, next.id.clone());
                        moved.push((was, next.clone()));
                        p.status.clone_from(&next.status);
                        p.live = true;
                        calls.push(p.connect());
                    } else if p.subscription.is_some() {
                        p.ended("closed".into());
                    }
                }
            }
        }
        for (was, next) in moved {
            let next = tako_proto::transcript::SessionInfo {
                id: next.id,
                handle: next.handle,
                seq: 0,
                status: next.status,
            };
            self.page_moved(&was, &next);
        }
        if !calls.is_empty() {
            self.sessions.save();
        }
        for call in calls {
            self.term_send(call);
        }
        if let Some(handle) = typed_to
            && self
                .sessions
                .cur()
                .is_some_and(|p| p.subscription.is_none() && !p.live)
        {
            self.toast(format!("{handle} ended. You're back in Normal mode"), cx);
        }
    }

    /// Shows exactly `picked` (session and handle) side by side, attached; panes of other
    /// sessions detach. `start` also attaches to sessions with no program, which starts them.
    pub(crate) fn attach_sessions(
        &mut self,
        picked: &[(String, String)],
        start: bool,
        cx: &mut Context<Self>,
    ) {
        self.side_by_side(picked, |app| {
            let Some(p) = app.sessions.cur_mut() else {
                return;
            };
            if p.subscription.is_some() && p.watch {
                // It was open read-only: attaching takes the keys again.
                p.set_watch(false);
            } else if start && !p.live {
                p.was_watch = false;
                p.page = false;
                let call = p.revive();
                app.term_send(call);
            }
        });
        self.go(crate::shell::nav::Destination::Sessions, cx);
    }

    /// Shows exactly `picked` side by side as pages (Watch mode); Escape goes back to the
    /// screen they were opened from.
    pub(crate) fn watch_sessions(&mut self, picked: &[(String, String)], cx: &mut Context<Self>) {
        self.side_by_side(picked, |app| {
            if let Some(p) = app.sessions.cur_mut() {
                p.show_page(true);
            }
        });
        let from = self.shell.destination;
        let to = crate::shell::nav::Destination::Sessions;
        self.go(to, cx);
        self.sessions.from = (from != to).then_some(from);
    }

    /// Opens panes for exactly `picked`, in that order, and runs `each` with each one focused;
    /// the first ends up focused.
    fn side_by_side(&mut self, picked: &[(String, String)], each: impl Fn(&mut Self)) {
        while let Some(i) = self
            .sessions
            .panes
            .iter()
            .position(|p| !picked.iter().any(|(id, _)| *id == p.session))
        {
            self.close_pane(i);
        }
        for (at, (id, handle)) in picked.iter().enumerate() {
            self.open_pane(id.clone(), handle.clone(), false);
            let i = self.sessions.focus;
            self.sessions.panes.swap(i, at);
            self.sessions.focus = at;
            each(self);
        }
        self.sessions.focus = 0;
        self.sessions.zone = Zone::Strip;
        self.sessions.zoom = false;
        self.sessions.save();
    }

    /// The task of the focused pane, else of the strip's selection, by key.
    pub(crate) fn pane_task(&self) -> Option<String> {
        let row = |id: &str| self.store.finder.rows.iter().find(|r| r.id == id);
        if let Some(p) = self.sessions.cur() {
            if let Some(rest) = p.session.strip_prefix(SHELL_PREFIX) {
                return rest.rsplit_once(':').map(|(key, _)| key.to_owned());
            }
            if let Some(r) = row(&p.session) {
                return Some(r.task_key.clone());
            }
        }
        let (id, _) = self.selected_row()?;
        row(&id).map(|r| r.task_key.clone())
    }

    /// The strip's rows that pass the filter.
    fn session_rows(&self) -> Vec<&SessionRow> {
        let f = self.sessions.filter;
        self.store
            .finder
            .rows
            .iter()
            .filter(|r| f.passes(&r.status))
            .collect()
    }

    /// Selects `id`'s card in the strip, when the filter shows it.
    pub(crate) fn session_select(&mut self, id: &str) {
        self.sessions.zone = Zone::Strip;
        if let Some(i) = self.session_rows().iter().position(|r| r.id == id) {
            self.sessions.cursor = i;
            self.sessions.strip.scroll_to_item(i);
        }
    }

    pub(crate) fn selected_row(&self) -> Option<(String, String)> {
        let rows = self.session_rows();
        let r = rows.get(self.sessions.cursor.min(rows.len().saturating_sub(1)))?;
        Some((r.id.clone(), r.handle.clone()))
    }

    /// The side panel: the focused pane's session (or the strip's selection) with its
    /// task, agent, status and the keys that act on it.
    pub(crate) fn sessions_panel(&self) -> AnyElement {
        let t = std::sync::Arc::clone(&self.theme);
        let c = &t.c;
        let id = self
            .sessions
            .cur()
            .map(|p| p.session.clone())
            .or_else(|| self.selected_row().map(|(id, _)| id));
        if let Some(p) = self.sessions.cur().filter(|p| p.shell()) {
            return self.shell_panel(p);
        }
        let rows = &self.store.finder.rows;
        let row = id.and_then(|id| rows.iter().find(|r| r.id == id));
        let Some(row) = row else {
            return div()
                .text_size(px(t.sizes.small))
                .text_color(hsla(c.fg3))
                .child("Open a session with Enter to see it here.")
                .into_any_element();
        };
        let field = |label: &'static str, value: String, mono: bool, to: Option<Ref>| {
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .min_h(px(26.0))
                .border_b_1()
                .border_color(hsla(c.line))
                .child(
                    div()
                        .w(px(64.0))
                        .flex_none()
                        .text_size(px(t.sizes.small))
                        .text_color(hsla(c.fg3))
                        .child(label),
                )
                .child(
                    match to {
                        Some(to) => self.link(format!("session-{label}"), to),
                        None => div().id(label),
                    }
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(12.0))
                    .when(mono, |d| d.font(t.fonts.mono.clone()))
                    .child(value),
                )
        };
        let task = if row.task.is_empty() {
            row.task_key.clone()
        } else {
            format!("{} · {}", row.task_key, row.task)
        };
        let to = (!row.task_key.is_empty()).then(|| Ref::Task(row.task_key.clone()));
        let hint = |id: &str, or: &str| self.hint_or(id, or);
        let keys = [
            (
                hint("terminal.insert@terminal", "i"),
                "Insert mode: type to the agent",
            ),
            (hint("session.watch@terminal", "w"), "Watch or attach"),
            (hint("session.stop@terminal", "s"), "Stop"),
            (hint("session.resume@terminal", "r"), "Resume"),
        ];
        div()
            .flex()
            .flex_col()
            .gap(px(14.0))
            .w_full()
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(9.0))
                    .child(self.agent_avatar(&row.handle, 26.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .font_weight(FontWeight::MEDIUM)
                            .child(crate::components::look::handle(self, &row.handle)),
                    )
                    .child(StatusBadge::new(&t, row.status.clone())),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(field("Task", task, false, to))
                    .child(field("Agent", row.agent.clone(), false, None))
                    .child(field("Session", row.id.clone(), true, None)),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .children(keys.into_iter().map(|(k, what)| {
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(8.0))
                            .text_size(px(12.0))
                            .text_color(hsla(c.fg2))
                            .child(Kbd::new(&t, k))
                            .child(what)
                    })),
            )
            .into_any_element()
    }

    /// The side panel for one of your shells.
    fn shell_panel(&self, p: &TermPane) -> AnyElement {
        let t = std::sync::Arc::clone(&self.theme);
        let c = &t.c;
        let hint = |id: &str, or: &str| self.hint_or(id, or);
        let keys = [
            (hint("terminal.insert@terminal", "i"), "Insert mode: type"),
            (hint("session.attach@terminal", "a"), "The task's agents"),
            (
                hint("pane.detach@terminal", "x"),
                "Close the pane, keep it running",
            ),
            (hint("session.stop@terminal", "s"), "End it"),
        ];
        div()
            .flex()
            .flex_col()
            .gap(px(14.0))
            .w_full()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(9.0))
                    .child(Icon::new(path::SESSIONS, self.handle_color(&p.handle)).size(20.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .font_weight(FontWeight::MEDIUM)
                            .child(crate::components::look::handle(self, &p.handle)),
                    ),
            )
            .child(
                div()
                    .text_size(px(12.0))
                    .text_color(hsla(c.fg2))
                    .child("Your own shell in this workspace of the task. Agents don't use it."),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .children(keys.into_iter().map(|(k, what)| {
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .text_size(px(12.0))
                            .text_color(hsla(c.fg2))
                            .child(Kbd::new(&t, k))
                            .child(what)
                    })),
            )
            .into_any_element()
    }

    /// h/l: the card, or the button, to the left or right.
    pub(crate) fn sessions_move(&mut self, step: isize, cx: &mut Context<Self>) {
        if self.sessions.zone == Zone::Modes {
            let at = Mode::ALL
                .iter()
                .position(|m| *m == self.sessions.mode)
                .unwrap_or(0);
            self.sessions.mode = Mode::ALL[crate::keys::wrap(at, step, Mode::ALL.len())];
            cx.notify();
            return;
        }
        let n = self.session_rows().len();
        if n == 0 {
            return;
        }
        self.sessions.cursor = crate::keys::wrap(self.sessions.cursor, step, n);
        self.sessions.strip.scroll_to_item(self.sessions.cursor);
        cx.notify();
    }

    /// j/k: from the cards to Attach, Watch and Terminal, or back. There are only the two, so
    /// both keys do the same.
    pub(crate) fn sessions_jump(&mut self, cx: &mut Context<Self>) {
        self.sessions.zone = match self.sessions.zone {
            Zone::Strip => {
                self.sessions.mode = self.pane_mode();
                Zone::Modes
            }
            Zone::Modes => Zone::Strip,
        };
        if matches!(self.parts.on, Some(Part::Strip | Part::Modes)) {
            self.parts.on = Some(match self.sessions.zone {
                Zone::Strip => Part::Strip,
                Zone::Modes => Part::Modes,
            });
        }
        cx.notify();
    }

    /// The mode the focused pane is in; Attach with none open.
    pub(crate) fn pane_mode(&self) -> Mode {
        match self.sessions.cur() {
            Some(p) if p.shell() => Mode::Terminal,
            Some(p) if p.page => Mode::Watch,
            _ => Mode::Attach,
        }
    }

    /// The selected session's task, by key, while the keys are on Attach, Watch and Terminal.
    pub(crate) fn mode_task(&self) -> Option<String> {
        if !self.on_terminal() || self.sessions.zone != Zone::Modes {
            return None;
        }
        let (id, _) = self.selected_row()?;
        let row = self.store.finder.rows.iter().find(|r| r.id == id)?;
        Some(row.task_key.clone())
    }

    /// Enter on Attach, Watch or Terminal: opens it for the selected session.
    pub(crate) fn session_mode_open(&mut self, cx: &mut Context<Self>) {
        let picked = self.selected_row();
        match (self.sessions.mode, picked) {
            (_, None) => self.toast("Pick a session first".into(), cx),
            (Mode::Attach, Some((id, handle))) => {
                self.open_pane(id, handle, false);
                // Open read-only: attaching takes the keys again.
                if self
                    .sessions
                    .cur()
                    .is_some_and(|p| p.watch && !p.watch_only && p.subscription.is_some())
                {
                    self.term_toggle_watch(cx);
                }
                cx.notify();
            }
            (Mode::Watch, Some((id, handle))) => {
                self.open_pane(id, handle, true);
                if self
                    .sessions
                    .cur()
                    .is_some_and(|p| p.attached() || p.over())
                {
                    self.term_toggle_watch(cx);
                }
                cx.notify();
            }
            (Mode::Terminal, Some(_)) => {
                let task = self.mode_task();
                self.open_shells(task, cx);
            }
        }
    }

    /// enter: opens the selected session's pane, or closes it when open.
    pub(crate) fn session_toggle(&mut self, cx: &mut Context<Self>) {
        let Some((id, handle)) = self.selected_row() else {
            return;
        };
        match self.sessions.find(&id) {
            Some(i) => self.close_pane(i),
            None => self.open_pane(id, handle, false),
        }
        cx.notify();
    }

    /// o: the selected session alone.
    pub(crate) fn session_only(&mut self, cx: &mut Context<Self>) {
        let Some((id, handle)) = self.selected_row() else {
            return;
        };
        self.open_pane(id.clone(), handle, false);
        while let Some(i) = self.sessions.panes.iter().position(|p| p.session != id) {
            self.close_pane(i);
        }
        self.sessions.zoom = false;
        self.sessions.save();
        cx.notify();
    }

    /// f: the next status filter.
    pub(crate) fn session_filter(&mut self, cx: &mut Context<Self>) {
        self.sessions.filter = self.sessions.filter.next();
        self.sessions.cursor = 0;
        self.sessions.strip.scroll_to_item(0);
        cx.notify();
    }

    /// L: the next layout.
    pub(crate) fn layout_cycle(&mut self, cx: &mut Context<Self>) {
        self.sessions.layout = self.sessions.layout.next();
        self.sessions.zoom = false;
        self.sessions.save();
        let text = format!("Layout: {}", self.sessions.layout.label());
        self.toast(text, cx);
    }

    pub(crate) fn set_layout(&mut self, layout: Layout, cx: &mut Context<Self>) {
        self.sessions.layout = layout;
        self.sessions.zoom = false;
        self.sessions.save();
        cx.notify();
    }

    /// Z: zooms the focused pane, or goes back to the split.
    pub(crate) fn pane_zoom(&mut self, cx: &mut Context<Self>) {
        if self.sessions.panes.is_empty() {
            return;
        }
        self.sessions.zoom = !self.sessions.zoom;
        self.sessions.save();
        cx.notify();
    }

    /// Focuses pane `i` (typing stays with the pane that had it).
    pub(crate) fn focus_pane(&mut self, i: usize) {
        if i == self.sessions.focus || i >= self.sessions.panes.len() {
            return;
        }
        if let Some(p) = self.sessions.cur_mut() {
            p.insert = false;
            p.marked = None;
        }
        self.sessions.focus = i;
        self.sessions.save();
    }

    /// < and >: moves the focused pane in the layout order.
    pub(crate) fn pane_move(&mut self, step: isize, cx: &mut Context<Self>) {
        let s = &mut self.sessions;
        let n = s.panes.len();
        let Some(to) = s.focus.checked_add_signed(step).filter(|t| *t < n) else {
            return;
        };
        s.panes.swap(s.focus, to);
        s.focus = to;
        s.save();
        cx.notify();
    }

    /// s, r and R: asks before the focused pane's session stops, resumes or restarts.
    pub(crate) fn session_ask(&mut self, act: SessionAct, cx: &mut Context<Self>) {
        let Some(p) = self.sessions.cur() else {
            return;
        };
        if act == SessionAct::Resume && p.subscription.is_some() {
            self.toast("This session is running".into(), cx);
            return;
        }
        let (verb, body) = match (act, p.shell()) {
            (SessionAct::Stop, true) => (
                "End",
                "Its shell and anything running in it end now. This can't be undone.",
            ),
            (SessionAct::Stop, false) => (
                "Stop",
                "The agent ends now, even in the middle of a step. You can resume the session later.",
            ),
            (SessionAct::Resume, _) => ("Resume", "The agent's CLI starts again in this session."),
            (SessionAct::Restart, true) => (
                "Restart",
                "Its shell and anything running in it end now, then a new shell starts.",
            ),
            (SessionAct::Restart, false) => (
                "Restart",
                "The agent ends now, even in the middle of a step, then its CLI starts again.",
            ),
        };
        let confirm = Confirm {
            title: format!("{verb} {}?", p.handle).into(),
            body: body.into(),
            label: verb.into(),
            danger: act != SessionAct::Resume,
            action: ConfirmAction::Session {
                act,
                id: p.session.clone(),
            },
        };
        self.ask(confirm, cx);
    }

    /// Does what [`Self::session_ask`] asked about, to the session it named.
    pub(crate) fn session_run(&mut self, act: SessionAct, id: &str, cx: &mut Context<Self>) {
        let Some(p) = self
            .sessions
            .find(id)
            .and_then(|i| self.sessions.panes.get_mut(i))
        else {
            self.toast("That session's pane has closed".into(), cx);
            return;
        };
        let what = if p.shell() { "terminal" } else { "session" };
        let (call, text) = match act {
            SessionAct::Stop => {
                let verb = if p.shell() { "Ending" } else { "Stopping" };
                (
                    TermRequest::Stop(id.to_owned()),
                    format!("{verb} the {what}"),
                )
            }
            // It may have started while the popup was open; an attach that failed may be retried.
            SessionAct::Resume if p.subscription.is_some() || (p.live && p.error.is_none()) => {
                self.toast("This session is running".into(), cx);
                return;
            }
            SessionAct::Resume => {
                p.was_watch = false;
                (p.revive(), format!("Resuming the {what}"))
            }
            SessionAct::Restart => {
                p.watch = false;
                p.insert = false;
                p.error = None;
                p.subscription = None;
                p.live = true;
                (
                    TermRequest::Restart(id.to_owned()),
                    format!("Restarting the {what}"),
                )
            }
        };
        self.term_send(call);
        self.sessions.save();
        self.toast(text, cx);
    }

    /// The Sessions screen's actions.
    pub(crate) fn session_actions(
        &self,
        root: gpui::Stateful<gpui::Div>,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        macro_rules! act {
            ($root:expr, $action:ty, $run:expr) => {
                $root.on_action(cx.listener(|app, _: &$action, _, cx| {
                    if app.on_terminal() {
                        let run: fn(&mut TakoApp, &mut Context<TakoApp>) = $run;
                        run(app, cx);
                    }
                }))
            };
        }
        let root = act!(root, SessionToggle, |a, cx| a.session_toggle(cx));
        let root = act!(root, SessionPrev, |a, cx| a.sessions_move(-1, cx));
        let root = act!(root, SessionNext, |a, cx| a.sessions_move(1, cx));
        let root = act!(root, SessionOnly, |a, cx| a.session_only(cx));
        let root = act!(root, SessionFilter, |a, cx| a.session_filter(cx));
        let root = act!(root, LayoutCycle, |a, cx| a.layout_cycle(cx));
        let root = act!(root, PaneZoom, |a, cx| a.pane_zoom(cx));
        let root = act!(root, PaneEarlier, |a, cx| a.pane_move(-1, cx));
        let root = act!(root, PaneLater, |a, cx| a.pane_move(1, cx));
        let root = act!(root, StopSession, |a, cx| a
            .session_ask(SessionAct::Stop, cx));
        let root = act!(root, ResumeSession, |a, cx| a
            .session_ask(SessionAct::Resume, cx));
        let root = act!(root, ScrollUp, |a, cx| a
            .term_scroll_key(Scroll::Line(true), cx));
        let root = act!(root, ScrollDown, |a, cx| a
            .term_scroll_key(Scroll::Line(false), cx));
        let root = act!(root, ScrollHalfUp, |a, cx| a
            .term_scroll_key(Scroll::Half(true), cx));
        let root = act!(root, ScrollHalfDown, |a, cx| a
            .term_scroll_key(Scroll::Half(false), cx));
        let root = act!(root, ScrollPageUp, |a, cx| a
            .term_scroll_key(Scroll::Page(true), cx));
        let root = act!(root, ScrollPageDown, |a, cx| a
            .term_scroll_key(Scroll::Page(false), cx));
        let root = act!(root, ScrollTop, |a, cx| a
            .term_scroll_key(Scroll::End(true), cx));
        let root = act!(root, ScrollBottom, |a, cx| a
            .term_scroll_key(Scroll::End(false), cx));
        // From any part of any screen.
        let root = root
            .on_action(cx.listener(|a, _: &PaneLeft, _, cx| a.part_move(Direction::Left, cx)))
            .on_action(cx.listener(|a, _: &PaneDown, _, cx| a.part_move(Direction::Down, cx)))
            .on_action(cx.listener(|a, _: &PaneUp, _, cx| a.part_move(Direction::Up, cx)))
            .on_action(cx.listener(|a, _: &PaneRight, _, cx| a.part_move(Direction::Right, cx)));
        act!(root, RestartSession, |a, cx| a
            .session_ask(SessionAct::Restart, cx))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_sort_statuses_and_cycle() {
        assert!(Filter::All.passes("closed"));
        assert!(Filter::Running.passes("idle"));
        assert!(!Filter::Running.passes("stopped"));
        assert!(Filter::NeedsYou.passes("waiting_approval"));
        assert!(Filter::Stopped.passes("failed"));
        assert_eq!(Filter::Stopped.next(), Filter::All);
    }

    #[test]
    fn a_saved_layout_restores_its_panes_and_drops_duplicates() {
        let dir = tempfile::tempdir().unwrap();
        let file = layout::state_file(dir.path());
        let pane = |id: &str| SavedPane {
            id: id.into(),
            handle: format!("{id}@A-1"),
            watch: false,
            live: id != "s2",
        };
        Saved {
            panes: vec![pane("s1"), pane("s2"), pane("s1")],
            layout: Layout::Rows,
            zoom: true,
            focus: 7,
        }
        .save(&file)
        .unwrap();
        let s = Sessions::restore(file);
        assert_eq!(s.panes.len(), 2);
        assert_eq!(s.focus, 1);
        assert_eq!(s.layout, Layout::Rows);
        assert!(s.zoom);
        assert_eq!(s.rects().len(), 1);
        // The session that wasn't live is read, not attached (which would start it).
        assert_eq!(s.panes[1].connect(), TermRequest::Screen("s2".into()));
        assert!(s.panes[1].watch);
        assert_eq!(s.panes[0].connect(), TermRequest::Attach("s1".into()));
    }
}
