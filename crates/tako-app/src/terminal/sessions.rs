//! The Sessions screen (step 7.7): a strip of sessions by task and agent with their status and
//! filters, open panes side by side in one of four layouts, zoom, focus moves (the leader's
//! `w h/j/k/l`), stop, resume and restart, and the layout saved between runs.

use std::path::PathBuf;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement, MouseButton,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, Window, div, px, relative,
};

use super::layout::{self, Direction, Layout, Rect, Saved, SavedPane};
use super::{TermPane, TermRequest};
use crate::app::TakoApp;
use crate::components::badge::{Kbd, StatusBadge};
use crate::components::hsla;
use crate::shell::actions::{
    LayoutCycle, PaneDown, PaneEarlier, PaneLater, PaneLeft, PaneRight, PaneUp, PaneZoom,
    RestartSession, ResumeSession, SessionFilter, SessionOnly, SessionToggle, StopSession,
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

/// The Sessions screen's state.
#[derive(Debug, Default)]
pub(crate) struct Sessions {
    /// The open panes, in layout order.
    pub(crate) panes: Vec<TermPane>,
    /// The focused pane.
    pub(crate) focus: usize,
    /// How the panes share the screen.
    pub(crate) layout: Layout,
    /// The focused pane fills the screen.
    pub(crate) zoom: bool,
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
                let mut pane = TermPane::new(p.id, p.handle, p.watch || !p.live);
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
                    watch: p.watch && !p.watch_only && p.subscription.is_some(),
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

    /// The panes' rects: the layout's, or the focused pane alone when zoomed.
    #[must_use]
    pub(crate) fn rects(&self) -> Vec<(usize, Rect)> {
        let all = layout::rects(self.panes.len(), self.layout);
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
        let row = id.and_then(|id| self.store.finder.rows.iter().find(|r| r.id == id));
        let Some(row) = row else {
            return div()
                .text_size(px(t.sizes.small))
                .text_color(hsla(c.fg3))
                .child("Open a session with Enter to see it here.")
                .into_any_element();
        };
        let field = |label: &'static str, value: String, mono: bool| {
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
                    div()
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
        let keys = [
            ("i", "Type in the session"),
            ("s", "Stop"),
            ("r", "Resume"),
            ("w", "Watch mode"),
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
                    .child(crate::dashboard::initial(&t, &row.agent).size(px(28.0)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font(t.fonts.mono.clone())
                            .text_size(px(t.sizes.mono))
                            .font_weight(FontWeight::MEDIUM)
                            .child(row.handle.clone()),
                    )
                    .child(StatusBadge::new(&t, row.status.clone())),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(field("Task", task, false))
                    .child(field("Agent", row.agent.clone(), false))
                    .child(field("Session", row.id.clone(), true)),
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

    /// j/k: moves the strip's selection.
    pub(crate) fn sessions_move(&mut self, step: isize, cx: &mut Context<Self>) {
        let n = self.session_rows().len();
        if n == 0 {
            return;
        }
        let at = self.sessions.cursor.min(n - 1);
        self.sessions.cursor = at.saturating_add_signed(step).min(n - 1);
        self.sessions.strip.scroll_to_item(self.sessions.cursor);
        cx.notify();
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

    fn set_layout(&mut self, layout: Layout, cx: &mut Context<Self>) {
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

    /// The leader's `w h/j/k/l`: focuses the neighbouring pane.
    pub(crate) fn pane_focus(&mut self, direction: Direction, cx: &mut Context<Self>) {
        let rects = layout::rects(self.sessions.panes.len(), self.sessions.layout);
        if let Some(i) = layout::neighbor(&rects, self.sessions.focus, direction) {
            self.focus_pane(i);
            cx.notify();
        }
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

    /// s: stops the focused pane's session.
    pub(crate) fn session_stop(&mut self, cx: &mut Context<Self>) {
        let Some(p) = self.sessions.cur() else {
            return;
        };
        let session = p.session.clone();
        self.term_send(TermRequest::Stop(session));
        self.toast("Stopping the session".into(), cx);
    }

    /// r: resumes the focused pane's session (attaching starts a session with no program).
    pub(crate) fn session_resume(&mut self, cx: &mut Context<Self>) {
        let Some(p) = self.sessions.cur_mut() else {
            return;
        };
        if p.subscription.is_some() {
            self.toast("This session is running".into(), cx);
            return;
        }
        p.watch = false;
        p.error = None;
        p.live = true;
        let session = p.session.clone();
        self.term_send(TermRequest::Attach(session));
        self.sessions.save();
        self.toast("Resuming the session".into(), cx);
    }

    /// R: stops the focused pane's session and starts it again.
    pub(crate) fn session_restart(&mut self, cx: &mut Context<Self>) {
        let Some(p) = self.sessions.cur_mut() else {
            return;
        };
        p.watch = false;
        p.insert = false;
        p.error = None;
        p.subscription = None;
        p.live = true;
        let session = p.session.clone();
        self.term_send(TermRequest::Restart(session));
        self.sessions.save();
        self.toast("Restarting the session".into(), cx);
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
        let root = act!(root, SessionOnly, |a, cx| a.session_only(cx));
        let root = act!(root, SessionFilter, |a, cx| a.session_filter(cx));
        let root = act!(root, LayoutCycle, |a, cx| a.layout_cycle(cx));
        let root = act!(root, PaneZoom, |a, cx| a.pane_zoom(cx));
        let root = act!(root, PaneEarlier, |a, cx| a.pane_move(-1, cx));
        let root = act!(root, PaneLater, |a, cx| a.pane_move(1, cx));
        let root = act!(root, PaneLeft, |a, cx| a.pane_focus(Direction::Left, cx));
        let root = act!(root, PaneDown, |a, cx| a.pane_focus(Direction::Down, cx));
        let root = act!(root, PaneUp, |a, cx| a.pane_focus(Direction::Up, cx));
        let root = act!(root, PaneRight, |a, cx| a.pane_focus(Direction::Right, cx));
        let root = act!(root, StopSession, |a, cx| a.session_stop(cx));
        let root = act!(root, ResumeSession, |a, cx| a.session_resume(cx));
        act!(root, RestartSession, |a, cx| a.session_restart(cx))
    }

    /// The strip: filter chips and a card per session, by task then agent.
    pub(crate) fn session_strip(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let t = std::sync::Arc::clone(&self.theme);
        let c = &t.c;
        let all = &self.store.finder.rows;
        let rows = self.session_rows();
        let cursor = self.sessions.cursor.min(rows.len().saturating_sub(1));
        let filter = self.sessions.filter;
        let chips = Filter::ALL.iter().map(|f| {
            let count = all.iter().filter(|r| f.passes(&r.status)).count();
            let on = *f == filter;
            div()
                .px_2()
                .rounded(px(t.radii.chip))
                .when(on, |d| d.bg(hsla(c.raised2)).text_color(hsla(c.fg)))
                .when(!on, |d| d.text_color(hsla(c.fg3)))
                .child(format!("{} {count}", f.label()))
        });
        let cards: Vec<AnyElement> = rows
            .iter()
            .enumerate()
            .map(|(i, r)| {
                let open = self.sessions.find(&r.id).is_some();
                let task = if r.task.is_empty() {
                    r.task_key.clone()
                } else {
                    format!("{} · {}", r.task_key, r.task)
                };
                div()
                    .id(("session-card", i))
                    .flex_none()
                    .w(px(220.0))
                    .p_2()
                    .gap_1()
                    .flex()
                    .flex_col()
                    .rounded(px(t.radii.control))
                    .border_1()
                    .border_color(hsla(if i == cursor { c.accent } else { c.line }))
                    .when(open, |d| d.bg(hsla(c.raised2)))
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |app, _, _, cx| {
                            app.sessions.cursor = i;
                            app.session_toggle(cx);
                        }),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .truncate()
                                    .font(t.fonts.mono.clone())
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(r.handle.clone()),
                            )
                            .child(StatusBadge::new(&t, r.status.clone())),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(px(t.sizes.small))
                            .text_color(hsla(c.fg2))
                            .child(task),
                    )
                    .child(
                        div()
                            .text_size(px(t.sizes.small))
                            .text_color(hsla(c.fg3))
                            .child(if open {
                                format!("{} · open", r.agent)
                            } else {
                                r.agent.clone()
                            }),
                    )
                    .into_any_element()
            })
            .collect();
        let count = format!("{} of {} sessions", rows.len(), all.len());
        div()
            .flex()
            .flex_col()
            .gap_2()
            .px_3()
            .py_2()
            .border_b_1()
            .border_color(hsla(c.line))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_size(px(t.sizes.small))
                    .children(chips)
                    .child(div().flex_1())
                    .child(div().text_color(hsla(c.fg3)).child(count)),
            )
            .child(if cards.is_empty() {
                div()
                    .text_size(px(t.sizes.small))
                    .text_color(hsla(c.fg3))
                    .child(if all.is_empty() {
                        "No sessions yet. They start with a task's agents."
                    } else {
                        "No sessions match this filter."
                    })
                    .into_any_element()
            } else {
                div()
                    .id("session-strip")
                    .track_scroll(&self.sessions.strip)
                    .flex()
                    .gap_2()
                    .overflow_x_scroll()
                    .children(cards)
                    .into_any_element()
            })
            .into_any_element()
    }

    /// The layout bar: the layout segment, zoom and the session actions' keys.
    pub(crate) fn layout_bar(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let t = std::sync::Arc::clone(&self.theme);
        let c = &t.c;
        let current = self.sessions.layout;
        let zoom = self.sessions.zoom;
        let hint = |id: &str, fallback: &str, what: &str| {
            let keys = self.key_hint(id).unwrap_or_else(|| fallback.into());
            div()
                .flex()
                .items_center()
                .gap_1()
                .child(Kbd::new(&t, keys))
                .child(div().text_color(hsla(c.fg3)).child(what.to_owned()))
        };
        let segment = Layout::ALL.iter().map(|l| {
            let l = *l;
            let on = l == current && !zoom;
            div()
                .id(("layout", l as usize))
                .px_2()
                .rounded(px(t.radii.chip))
                .cursor_pointer()
                .when(on, |d| d.bg(hsla(c.raised2)).text_color(hsla(c.fg)))
                .when(!on, |d| d.text_color(hsla(c.fg3)))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |app, _, _, cx| app.set_layout(l, cx)),
                )
                .child(l.label())
        });
        div()
            .flex()
            .items_center()
            .gap_3()
            .px_3()
            .py_1()
            .border_b_1()
            .border_color(hsla(c.line))
            .text_size(px(t.sizes.small))
            .child(div().flex().items_center().gap_1().children(segment))
            .child(hint("layout.cycle@terminal", "L", "layout"))
            .child(hint(
                "pane.zoom@terminal",
                "Z",
                if zoom { "back to split" } else { "zoom" },
            ))
            .child(div().flex_1())
            .child(hint("session.toggle@terminal", "↵", "open or close"))
            .child(hint("session.stop@terminal", "s", "stop"))
            .child(hint("session.resume@terminal", "r", "resume"))
            .child(hint("session.restart@terminal", "R", "restart"))
            .into_any_element()
    }

    /// The open panes in their layout, each with its title; the focused one is outlined.
    pub(crate) fn panes_view(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let t = std::sync::Arc::clone(&self.theme);
        let c = &t.c;
        let rects = self.sessions.rects();
        let many = self.sessions.panes.len() > 1;
        let focus = self.sessions.focus;
        let mut out = Vec::new();
        for (i, r) in rects {
            let grid = self.terminal_grid(i, window, cx);
            let Some(p) = self.sessions.panes.get(i) else {
                continue;
            };
            let status = self
                .store
                .finder
                .rows
                .iter()
                .find(|row| row.id == p.session)
                .map_or_else(|| p.status.clone(), |row| row.status.clone());
            let title = many.then(|| {
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_2()
                    .py(px(2.0))
                    .text_size(px(t.sizes.small))
                    .border_b_1()
                    .border_color(hsla(c.line))
                    .child(
                        div()
                            .font(t.fonts.mono.clone())
                            .when(i == focus, |d| d.font_weight(FontWeight::SEMIBOLD))
                            .child(p.handle.clone()),
                    )
                    .when(!status.is_empty(), |d| {
                        d.child(
                            div()
                                .text_color(hsla(c.fg3))
                                .child(crate::components::badge::status_label(&status)),
                        )
                    })
            });
            out.push(
                div()
                    .absolute()
                    .left(relative(r.x))
                    .top(relative(r.y))
                    .w(relative(r.w))
                    .h(relative(r.h))
                    .p(px(2.0))
                    .child(
                        div()
                            .size_full()
                            .flex()
                            .flex_col()
                            .overflow_hidden()
                            .rounded(px(t.radii.chip))
                            .border_1()
                            .border_color(hsla(if many && i == focus { c.accent } else { c.line }))
                            .children(title)
                            .child(div().flex_1().min_h_0().child(grid)),
                    ),
            );
        }
        div()
            .relative()
            .size_full()
            .children(out)
            .into_any_element()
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
