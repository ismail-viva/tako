//! Attach, Watch and Terminal from a task (Dashboard, Tasks, task detail, Sessions): which of
//! its agents, or workspaces, to open. One running agent opens at once. With more, a picker
//! lists them, all selected, for the keyboard (j/k move, Space picks, `*` all or none, 1 to 9,
//! Enter opens, Escape cancels) and the mouse. Attach also lists the task's stopped agents, not
//! selected: picking one resumes its conversation. With none running it says so: Attach then
//! offers the stopped ones alone, and Watch opens what they did. Terminal asks the same
//! way for the task's workspaces and opens your shell in each.

use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement, Keystroke, MouseButton,
    ScrollHandle, StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use tako_proto::session::ShellInfo;

use crate::app::TakoApp;
use crate::components::badge::{Kbd, StatusBadge};
use crate::components::button::{Button, ButtonKind};
use crate::components::icon::{Icon, path};
use crate::components::{hsla, look, pop_shadow};
use crate::connection::Request;
use crate::selection::SelectText as _;
use crate::shell::nav::Destination;
use crate::store::SessionRow;
use crate::terminal::sessions::live;

/// What the picked agents (or workspaces) are opened for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Purpose {
    /// Terminals of running agents.
    Attach,
    /// Terminals of agents that have no program: attaching starts it again.
    Resume,
    /// What running agents do, as pages.
    Watch,
    /// Your shell in the task's workspaces.
    Terminal,
}

/// A workspace's shell in the picker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Place {
    /// The workspace's name.
    name: String,
    /// The folder.
    path: String,
    /// It is the task's worktree, not the repo.
    worktree: bool,
    /// The shell runs already.
    running: bool,
}

/// One agent or workspace in the picker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Pick {
    /// Its session.
    pub(crate) session: String,
    /// The session's handle.
    pub(crate) handle: String,
    /// Selected.
    pub(crate) on: bool,
    /// The agent has no program: picking it resumes it.
    pub(crate) stopped: bool,
    /// The workspace, for a shell.
    pub(crate) place: Option<Place>,
}

/// The open picker.
#[derive(Debug, Clone)]
pub(crate) struct AgentPicker {
    /// What for.
    pub(crate) purpose: Purpose,
    /// The task's key.
    pub(crate) task: String,
    /// Its agents.
    pub(crate) picks: Vec<Pick>,
    /// The row the keyboard is on.
    pub(crate) cursor: usize,
    scroll: ScrollHandle,
}

impl AgentPicker {
    fn new(purpose: Purpose, task: &str, rows: &[SessionRow]) -> Self {
        let picks = rows
            .iter()
            .map(|r| {
                let stopped = !live(&r.status);
                Pick {
                    session: r.id.clone(),
                    handle: r.handle.clone(),
                    on: !stopped || purpose == Purpose::Resume,
                    stopped,
                    place: None,
                }
            })
            .collect();
        Self::of(purpose, task, picks)
    }

    fn of(purpose: Purpose, task: &str, picks: Vec<Pick>) -> Self {
        Self {
            purpose,
            task: task.to_owned(),
            picks,
            cursor: 0,
            scroll: ScrollHandle::new(),
        }
    }

    /// Whether `a` turns `p` on: a stopped agent beside running ones is picked by itself.
    fn main(&self, p: &Pick) -> bool {
        self.purpose == Purpose::Resume || !p.stopped
    }

    /// Whether every agent `a` turns on is on.
    fn all(&self) -> bool {
        self.picks.iter().all(|p| p.on || !self.main(p))
    }

    fn count(&self) -> usize {
        self.picks.iter().filter(|p| p.on).count()
    }

    fn toggle(&mut self, i: usize) {
        if let Some(p) = self.picks.get_mut(i) {
            p.on = !p.on;
            self.cursor = i;
        }
    }

    /// Every running agent, or none when all are selected.
    fn toggle_all(&mut self) {
        let on = !self.all();
        let resume = self.purpose == Purpose::Resume;
        for p in &mut self.picks {
            if !on || resume || !p.stopped {
                p.on = on;
            }
        }
    }

    fn step(&mut self, by: isize) {
        self.cursor = crate::keys::wrap(self.cursor, by, self.picks.len());
        self.scroll.scroll_to_item(self.cursor);
    }

    /// The confirm button's words.
    fn action(&self) -> String {
        let what = match self.purpose {
            Purpose::Attach => "Attach",
            Purpose::Resume => "Resume",
            Purpose::Watch => "Watch",
            Purpose::Terminal => "Open",
        };
        match self.count() {
            0 => what.to_owned(),
            n => format!("{what} {n}"),
        }
    }

    fn title(&self) -> (&'static str, String) {
        let n = self.picks.len();
        let task = &self.task;
        let agents = if n == 1 { "agent" } else { "agents" };
        let stopped = self.picks.iter().filter(|p| p.stopped).count();
        match self.purpose {
            Purpose::Attach if stopped > 0 => (
                "Attach to agents",
                format!(
                    "{} agents run on {task}. Picking a stopped one resumes it",
                    n - stopped
                ),
            ),
            Purpose::Attach => ("Attach to agents", format!("{n} agents run on {task}")),
            Purpose::Terminal => (
                "Open terminals",
                format!("{task} has {n} workspaces: a shell opens in each"),
            ),
            Purpose::Watch => ("Watch agents", format!("{n} agents run on {task}")),
            Purpose::Resume => (
                "No agent is running",
                format!("{task} has {n} stopped {agents} you can start again"),
            ),
        }
    }
}

impl TakoApp {
    /// The task's open sessions, as the Sessions screen lists them.
    fn task_sessions(&self, task: &str) -> Vec<SessionRow> {
        self.store
            .finder
            .rows
            .iter()
            .filter(|r| r.task_key == task)
            .cloned()
            .collect()
    }

    /// The task the screen has selected or shows, by key.
    pub(crate) fn current_task(&self) -> Option<String> {
        if self.on_detail() {
            // Opened by id (a link, the palette), it has its key once read.
            let read = self.store.detail.as_ref().and_then(|d| d.as_ref().ok());
            read.map(|d| d.task.key.clone())
                .or_else(|| self.detail.as_ref().map(|d| d.task.clone()))
        } else if self.on_tasks() {
            self.tasks_model()
                .and_then(|m| self.tasks_selected(&m))
                .map(|c| c.key.clone())
        } else if self.shell.destination == Destination::Dashboard {
            self.dashboard_selected_key()
        } else if self.on_terminal() {
            self.pane_task()
        } else {
            None
        }
    }

    /// `t` on a task: its running agents' terminals.
    pub(crate) fn attach_key(&mut self, cx: &mut Context<Self>) {
        match self.current_task() {
            Some(task) => self.attach_task(&task, cx),
            None => self.toast("Pick a task to attach to its agents".into(), cx),
        }
    }

    /// Attaches to `task`'s running agents, asking which when there are several.
    pub(crate) fn attach_task(&mut self, task: &str, cx: &mut Context<Self>) {
        let (running, rest): (Vec<_>, Vec<_>) = self
            .task_sessions(task)
            .into_iter()
            .partition(|r| live(&r.status));
        match running.as_slice() {
            [] if rest.is_empty() => {
                self.toast(
                    format!("{task} has no agents running. They start with the task"),
                    cx,
                );
            }
            [] => self.picker = Some(AgentPicker::new(Purpose::Resume, task, &rest)),
            [one] => {
                let one = vec![(one.id.clone(), one.handle.clone())];
                self.attach_sessions(&one, false, cx);
            }
            many => {
                let all = [many, rest.as_slice()].concat();
                self.picker = Some(AgentPicker::new(Purpose::Attach, task, &all));
            }
        }
        cx.notify();
    }

    /// Terminal on a task: your shell in its workspaces.
    pub(crate) fn terminal_key_task(&mut self, cx: &mut Context<Self>) {
        self.open_shells(self.current_task(), cx);
    }

    /// Asks takod for `task`'s workspaces, to open your shells there.
    pub(crate) fn open_shells(&mut self, task: Option<String>, cx: &mut Context<Self>) {
        let Some(task) = task else {
            self.toast("Pick a task to open its terminals".into(), cx);
            return;
        };
        let sent = self
            .control
            .as_ref()
            .is_some_and(|c| c.send(Request::Shells(task)));
        if !sent {
            self.toast("Can't reach takod".into(), cx);
        }
    }

    /// takod named `task`'s workspaces: one opens its shell at once, more ask which.
    pub(crate) fn shells_listed(
        &mut self,
        task: &str,
        shells: Result<Vec<ShellInfo>, String>,
        cx: &mut Context<Self>,
    ) {
        let shells = match shells {
            Ok(s) => s,
            Err(e) => {
                self.toast(format!("Can't open a terminal: {e}"), cx);
                return;
            }
        };
        // Answered after you went on to something else.
        let here = [self.current_task(), self.mode_task()];
        if !here.iter().flatten().any(|t| t == task) || self.picker.is_some() {
            return;
        }
        match shells.as_slice() {
            [] => self.toast(format!("{task} has no workspace yet"), cx),
            [one] => {
                let one = vec![(one.session.clone(), one.handle.clone())];
                self.attach_sessions(&one, false, cx);
            }
            _ => {
                let picks = shells
                    .into_iter()
                    .map(|s| Pick {
                        session: s.session,
                        handle: s.handle,
                        on: true,
                        stopped: false,
                        place: Some(Place {
                            name: s.workspace,
                            path: s.path,
                            worktree: s.worktree,
                            running: s.running,
                        }),
                    })
                    .collect();
                self.picker = Some(AgentPicker::of(Purpose::Terminal, task, picks));
            }
        }
        cx.notify();
    }

    /// Watches `task`'s agents, asking which when several run.
    pub(crate) fn watch_task(&mut self, task: &str, cx: &mut Context<Self>) {
        let all = self.task_sessions(task);
        let running: Vec<SessionRow> = all.iter().filter(|r| live(&r.status)).cloned().collect();
        let open = |rows: &[SessionRow]| -> Vec<(String, String)> {
            rows.iter()
                .map(|r| (r.id.clone(), r.handle.clone()))
                .collect()
        };
        match running.as_slice() {
            [] if all.is_empty() => self.watch_closed(task, cx),
            [] => {
                self.watch_sessions(&open(&all), cx);
                self.toast(
                    format!("No agent is running on {task}: this is what they did"),
                    cx,
                );
            }
            [one] => self.watch_sessions(&open(std::slice::from_ref(one)), cx),
            many => self.picker = Some(AgentPicker::new(Purpose::Watch, task, many)),
        }
        cx.notify();
    }

    /// Every session of `task` is closed: its agents open at their newest one.
    fn watch_closed(&mut self, task: &str, cx: &mut Context<Self>) {
        let newest = self
            .store
            .work
            .as_deref()
            .map(|w| crate::session_tabs::of_task(w, task))
            .unwrap_or_default();
        let Some(((id, handle), rest)) = newest.split_first() else {
            self.toast(
                format!("{task} has no sessions yet. They start with the task"),
                cx,
            );
            return;
        };
        while !self.sessions.panes.is_empty() {
            self.close_pane(0);
        }
        self.open_page(id.clone(), handle.clone(), cx);
        let from = self.sessions.from;
        for (id, handle) in rest {
            self.open_page(id.clone(), handle.clone(), cx);
        }
        self.focus_pane(0);
        self.sessions.from = from;
    }

    /// A key while the picker is open: it takes them all.
    pub(crate) fn picker_key(&mut self, ks: &Keystroke, cx: &mut Context<Self>) -> bool {
        let Some(p) = self.picker.as_mut() else {
            return false;
        };
        let m = ks.modifiers;
        if m.platform || m.control || m.alt {
            return true;
        }
        if let Some(by) = crate::keys::list_step(ks) {
            p.step(by);
            cx.notify();
            return true;
        }
        match ks.key.as_str() {
            "escape" => self.picker = None,
            "enter" => self.picker_open(cx),
            "tab" => p.step(if m.shift { -1 } else { 1 }),
            "space" => p.toggle(p.cursor),
            _ if crate::keys::plain_key(ks).as_deref() == Some("*") => p.toggle_all(),
            k => {
                if let Some(n) = k.parse::<usize>().ok().filter(|n| (1..=9).contains(n)) {
                    p.toggle(n - 1);
                }
            }
        }
        cx.notify();
        true
    }

    /// Opens the picked agents.
    pub(crate) fn picker_open(&mut self, cx: &mut Context<Self>) {
        let Some(p) = self.picker.clone().filter(|p| p.count() > 0) else {
            return;
        };
        self.picker = None;
        // One may have ended while the picker was open; attaching would start it again.
        let running = |id: &str| {
            self.store
                .finder
                .rows
                .iter()
                .any(|r| r.id == id && live(&r.status))
        };
        let picked: Vec<(String, String)> = p
            .picks
            .iter()
            .filter(|s| s.on && (s.stopped || s.place.is_some() || running(&s.session)))
            .map(|s| (s.session.clone(), s.handle.clone()))
            .collect();
        let start = p.picks.iter().any(|s| s.on && s.stopped);
        if picked.is_empty() {
            self.toast(format!("No agent runs on {} any more", p.task), cx);
            return;
        }
        match p.purpose {
            Purpose::Attach | Purpose::Resume | Purpose::Terminal => {
                self.attach_sessions(&picked, start, cx);
            }
            Purpose::Watch => self.watch_sessions(&picked, cx),
        }
        cx.notify();
    }

    /// The picker, while open: a sheet over the dimmed window.
    pub(crate) fn agent_picker_view(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let p = self.picker.as_ref()?;
        let t = Arc::clone(&self.theme);
        let c = &t.c;
        let room = window.viewport_size();
        let (title, sub) = p.title();
        let rows: Vec<AnyElement> = p
            .picks
            .iter()
            .enumerate()
            .map(|(i, pick)| self.picker_row(i, pick, i == p.cursor, cx))
            .collect();
        let all = p.all();
        let narrow = f32::from(room.width) < 420.0;
        let key = |k: &'static str, what: &'static str| {
            div()
                .flex()
                .items_center()
                .gap(px(5.0))
                .child(Kbd::new(&t, k))
                .child(what)
        };
        let sheet = div()
            .id("agent-picker")
            .w(px(440.0_f32.min(f32::from(room.width) - 24.0)))
            .max_h(px((f32::from(room.height) - 32.0).max(180.0)))
            .flex()
            .flex_col()
            .rounded(px(14.0))
            .overflow_hidden()
            .bg(hsla(c.win))
            .border_1()
            .border_color(hsla(c.line2))
            .shadow(pop_shadow(t.is_dark()))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(10.0))
                    .px(px(18.0))
                    .pt(px(16.0))
                    .pb(px(10.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .child(
                                div()
                                    .text_size(px(14.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(hsla(c.fg))
                                    .child(title),
                            )
                            .child(div().text_size(px(12.0)).text_color(hsla(c.fg2)).child(sub)),
                    )
                    .child(
                        div()
                            .id("picker-all")
                            .flex()
                            .flex_none()
                            .items_center()
                            .gap(px(6.0))
                            .px(px(8.0))
                            .py(px(4.0))
                            .rounded(px(6.0))
                            .text_size(px(12.0))
                            .text_color(hsla(c.fg2))
                            .hover(|s| s.bg(hsla(c.hover)))
                            .on_click(cx.listener(|app, _, _, cx| {
                                if let Some(p) = app.picker.as_mut() {
                                    p.toggle_all();
                                }
                                cx.notify();
                            }))
                            .child(if all { "Select none" } else { "Select all" })
                            .child(Kbd::new(&t, "*")),
                    ),
            )
            .child(
                div()
                    .id("picker-rows")
                    .track_scroll(&p.scroll)
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .gap(px(2.0))
                    .px(px(10.0))
                    .pb(px(10.0))
                    .overflow_y_scroll()
                    .children(rows),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_end()
                    .gap(px(8.0))
                    .px(px(18.0))
                    .py(px(12.0))
                    .border_t_1()
                    .border_color(hsla(c.line))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .gap(px(12.0))
                            .text_size(px(11.0))
                            .text_color(hsla(c.fg3))
                            .when(!narrow, |d| {
                                d.child(key("␣", "select")).child(key("j k", "move"))
                            }),
                    )
                    .child(
                        Button::new(&t, "picker-cancel", "Cancel")
                            .kind(ButtonKind::Secondary)
                            .shortcut("esc")
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.picker = None;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new(&t, "picker-open", p.action())
                            .kind(ButtonKind::Primary)
                            .shortcut("⏎")
                            .disabled(p.count() == 0)
                            .on_click(cx.listener(|app, _, _, cx| app.picker_open(cx))),
                    ),
            );
        Some(
            div()
                .id("picker-scrim")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(hsla(c.scrim))
                .occlude()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|app, _, _, cx| {
                        app.picker = None;
                        cx.notify();
                    }),
                )
                .child(sheet)
                .into_any_element(),
        )
    }

    fn picker_row(
        &self,
        i: usize,
        pick: &Pick,
        cursor: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = Arc::clone(&self.theme);
        let c = &t.c;
        let status = self
            .store
            .finder
            .rows
            .iter()
            .find(|r| r.id == pick.session)
            .map_or_else(|| "closed".to_owned(), |r| r.status.clone());
        div()
            .id(("picker-row", i))
            .flex()
            .flex_none()
            .items_center()
            .gap(px(10.0))
            .h(px(44.0))
            .px(px(8.0))
            .rounded(px(8.0))
            .border_1()
            .border_color(if cursor {
                hsla(c.accent_ring)
            } else {
                gpui::transparent_black()
            })
            .when(cursor, |d| d.bg(hsla(c.accent_soft)))
            .when(!cursor, |d| d.hover(|s| s.bg(hsla(c.hover))))
            .on_click(cx.listener(move |app, _, _, cx| {
                if let Some(p) = app.picker.as_mut() {
                    p.toggle(i);
                }
                cx.notify();
            }))
            .child(look::check(&t, pick.on))
            .map(|d| match &pick.place {
                None => d
                    .child(self.agent_avatar(&pick.handle, 24.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_weight(FontWeight::MEDIUM)
                            .child(look::handle(self, &pick.handle)),
                    )
                    .child(StatusBadge::new(&t, status)),
                Some(place) => d
                    .child(Icon::new(path::SESSIONS, self.handle_color(&pick.handle)).size(17.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .truncate()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(hsla(c.fg))
                                    .child(place.name.clone()),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(11.0))
                                    .font(t.fonts.mono.clone())
                                    .text_color(hsla(c.fg3))
                                    .child(place.path.clone()),
                            ),
                    )
                    .when(!place.worktree, |d| {
                        d.child(StatusBadge::new(&t, "closed").label("No worktree yet"))
                    })
                    .when(place.running, |d| {
                        d.child(StatusBadge::new(&t, "running").label("Open"))
                    }),
            })
            .when(i < 9, |d| d.child(Kbd::new(&t, (i + 1).to_string())))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use futures::channel::mpsc::UnboundedReceiver;
    use gpui::{Entity, TestAppContext, VisualTestContext};

    use super::*;
    use crate::connection::Request;
    use crate::terminal::TermRequest;

    fn row(id: &str, agent: &str, task: &str, status: &str) -> SessionRow {
        SessionRow {
            id: id.into(),
            handle: format!("{agent}@{task}"),
            status: status.into(),
            task_key: task.into(),
            task: "Add CSV export".into(),
            agent: agent.into(),
        }
    }

    /// Tasks with a task selected, whose sessions have `statuses`, and one of another task.
    fn open<'a>(
        statuses: &[&str],
        cx: &'a mut TestAppContext,
    ) -> (
        Entity<TakoApp>,
        &'a mut VisualTestContext,
        UnboundedReceiver<Request>,
        String,
    ) {
        let (view, cx, asked) = crate::tasks::tests::open(20, cx);
        let task = view.read_with(cx, |app, _| app.current_task().unwrap());
        view.update(cx, |app, cx| {
            app.store.finder.rows = statuses
                .iter()
                .enumerate()
                .map(|(i, s)| row(&format!("s{i}"), &format!("agent{i}"), &task, s))
                .chain([row("other", "vega", "OTHER-1", "running")])
                .collect();
            cx.notify();
        });
        (view, cx, asked, task)
    }

    fn attached(asked: &mut UnboundedReceiver<Request>) -> Vec<String> {
        let mut out = Vec::new();
        while let Ok(r) = asked.try_recv() {
            if let Request::Term(TermRequest::Attach(s)) = r {
                out.push(s);
            }
        }
        out
    }

    fn panes(view: &Entity<TakoApp>, cx: &VisualTestContext) -> Vec<String> {
        view.read_with(cx, |app, _| {
            app.sessions
                .panes
                .iter()
                .map(|p| p.session.clone())
                .collect()
        })
    }

    #[gpui::test]
    fn one_running_agent_attaches_at_once(cx: &mut TestAppContext) {
        let (view, cx, mut asked, _) = open(&["stopped", "idle"], cx);
        cx.simulate_keystrokes("t");
        view.read_with(cx, |app, _| {
            assert!(app.picker.is_none());
            assert!(app.on_terminal());
        });
        assert_eq!(attached(&mut asked), ["s1"], "never the stopped one");
    }

    #[gpui::test]
    fn several_agents_are_all_picked_and_open_side_by_side(cx: &mut TestAppContext) {
        let (view, cx, mut asked, task) =
            open(&["running", "idle", "stopped", "waiting_approval"], cx);
        // A pane of another task was open.
        view.update(cx, |app, _| {
            app.open_pane("other".into(), "vega@OTHER-1".into(), false);
        });
        attached(&mut asked);
        // From the task's detail this time.
        cx.simulate_keystrokes("enter");
        let mut d = crate::detail::model::tests::full();
        d.task.key.clone_from(&task);
        view.update(cx, |app, cx| {
            app.store
                .apply(crate::store::Update::Detail(Ok(Box::new(d))));
            cx.notify();
        });
        cx.simulate_keystrokes("t");
        cx.update(|window, cx| window.draw(cx).clear(cx));
        view.read_with(cx, |app, _| {
            let p = app.picker.as_ref().unwrap();
            let ids: Vec<_> = p.picks.iter().map(|p| p.session.as_str()).collect();
            assert_eq!(ids, ["s0", "s1", "s3", "s2"], "the stopped one last");
            let on: Vec<_> = p.picks.iter().map(|p| p.on).collect();
            assert_eq!(on, [true, true, true, false]);
            assert_eq!(p.action(), "Attach 3");
        });
        // Other keys don't reach the screen under it; none selected opens nothing.
        cx.simulate_keystrokes("* enter w s");
        view.read_with(cx, |app, _| {
            assert_eq!(app.picker.as_ref().unwrap().count(), 0);
            assert!(!app.on_terminal());
        });
        // All again, without the second.
        cx.simulate_keystrokes("* j space enter");
        assert_eq!(attached(&mut asked), ["s0", "s3"]);
        assert_eq!(panes(&view, cx), ["s0", "s3"], "the task's agents alone");
        view.read_with(cx, |app, _| {
            assert!(app.on_terminal());
            assert_eq!(app.sessions.focus, 0);
        });
    }

    #[gpui::test]
    fn with_none_running_it_says_so(cx: &mut TestAppContext) {
        let (view, cx, mut asked, task) = open(&["stopped", "failed"], cx);
        cx.simulate_keystrokes("t");
        view.read_with(cx, |app, _| {
            let p = app.picker.as_ref().unwrap();
            assert_eq!(p.purpose, Purpose::Resume);
            assert_eq!(p.title().0, "No agent is running");
        });
        assert!(attached(&mut asked).is_empty(), "nothing starts by itself");
        cx.simulate_keystrokes("escape");
        assert!(view.read_with(cx, |app, _| app.picker.is_none()));
        // Picking one starts it.
        cx.simulate_keystrokes("t 2 enter");
        assert_eq!(attached(&mut asked), ["s0"]);
        // No sessions at all.
        view.update(cx, |app, cx| {
            app.go(Destination::Tasks, cx);
            app.store.finder.rows.clear();
        });
        cx.simulate_keystrokes("t");
        view.read_with(cx, |app, _| {
            assert!(app.picker.is_none());
            assert!(app.toast.as_deref().unwrap().contains(&task));
        });
    }

    #[gpui::test]
    fn an_agent_that_ended_meanwhile_is_left_out(cx: &mut TestAppContext) {
        let (view, cx, mut asked, _) = open(&["running", "running"], cx);
        cx.simulate_keystrokes("t");
        view.update(cx, |app, _| {
            app.store.finder.rows[0].status = "completed".into();
        });
        cx.simulate_keystrokes("enter");
        assert_eq!(attached(&mut asked), ["s1"]);
    }

    #[gpui::test]
    fn a_stopped_agent_picked_beside_running_ones_resumes(cx: &mut TestAppContext) {
        let (view, cx, mut asked, _) = open(&["running", "stopped", "idle"], cx);
        cx.simulate_keystrokes("t 3 enter");
        assert_eq!(attached(&mut asked), ["s0", "s2", "s1"]);
        assert_eq!(panes(&view, cx), ["s0", "s2", "s1"]);
    }

    fn shells(task: &str, codes: &[&str]) -> Vec<ShellInfo> {
        codes
            .iter()
            .map(|c| ShellInfo {
                session: format!("shell:{task}:{c}"),
                handle: format!("terminal@{task}.{c}"),
                workspace: format!("Workspace {c}"),
                path: format!("/wt/{task}/{c}"),
                worktree: *c != "docs",
                running: false,
            })
            .collect()
    }

    /// Terminal lists the task's workspaces, all selected, and opens a shell in each; Attach
    /// goes back to the agents alone.
    #[gpui::test]
    fn terminals_open_per_workspace(cx: &mut TestAppContext) {
        use crate::terminal::{Attached, TermEvent};

        let (view, cx, mut asked, task) = open(&["running"], cx);
        while asked.try_recv().is_ok() {}
        cx.simulate_keystrokes("S");
        assert_eq!(asked.try_recv().ok(), Some(Request::Shells(task.clone())));
        let three = shells(&task, &["be", "fe", "docs"]);
        view.update(cx, |app, cx| app.shells_listed(&task, Ok(three), cx));
        cx.update(|window, cx| window.draw(cx).clear(cx));
        view.read_with(cx, |app, _| {
            let p = app.picker.as_ref().unwrap();
            assert_eq!(
                (p.purpose, p.action()),
                (Purpose::Terminal, "Open 3".into())
            );
        });
        cx.simulate_keystrokes("2 enter");
        let id = |code: &str| format!("shell:{task}:{code}");
        assert_eq!(attached(&mut asked), [id("be"), id("docs")]);
        assert_eq!(panes(&view, cx), [id("be"), id("docs")]);
        // They have no row among the sessions, and stay open when those are read again.
        view.update(cx, |app, cx| {
            for (n, code) in [(1, "be"), (2, "docs")] {
                let event = TermEvent::Attached {
                    session: id(code),
                    result: Ok(Attached {
                        status: "running".into(),
                        screen: None,
                        subscription: Some(n),
                        watch_only: false,
                    }),
                };
                app.term_event(event, cx);
            }
            app.sessions_sync(cx);
            assert!(app.sessions.panes.iter().all(|p| p.attached() && p.shell()));
            assert_eq!(app.current_task().as_deref(), Some(task.as_str()));
        });
        cx.update(|window, cx| window.draw(cx).clear(cx));
        // `exit` closes the pane.
        view.update(cx, |app, cx| {
            app.term_event(TermEvent::Ended { subscription: 1 }, cx);
        });
        assert_eq!(panes(&view, cx), [id("docs")]);
        cx.simulate_keystrokes("t");
        assert_eq!(panes(&view, cx), ["s0"], "agents only");
        // One workspace opens at once.
        cx.simulate_keystrokes("S");
        let one = shells(&task, &["be"]);
        view.update(cx, |app, cx| app.shells_listed(&task, Ok(one), cx));
        assert_eq!(panes(&view, cx), [id("be")]);
    }

    #[gpui::test]
    fn watch_picks_the_same_way(cx: &mut TestAppContext) {
        let (view, cx, mut asked, task) = open(&["running", "completed", "idle"], cx);
        cx.simulate_keystrokes("w");
        view.read_with(cx, |app, _| {
            let p = app.picker.as_ref().unwrap();
            assert_eq!((p.purpose, p.picks.len()), (Purpose::Watch, 2));
        });
        while asked.try_recv().is_ok() {}
        cx.simulate_keystrokes("space enter");
        let read = |view: &Entity<TakoApp>, cx: &mut VisualTestContext| {
            cx.run_until_parked();
            cx.update(|window, cx| window.draw(cx).clear(cx));
            view.read_with(cx, |app, _| {
                assert!(app.on_terminal());
                assert!(app.sessions.panes.iter().all(|p| p.page && p.watch));
            });
            panes(view, cx)
        };
        assert_eq!(read(&view, cx), ["s2"], "in its pane on Sessions");
        // Escape goes back to the task, as it does from every page opened there.
        cx.simulate_keystrokes("escape");
        assert!(view.read_with(cx, |app, _| app.on_tasks()));

        // One running agent opens at once; with none, the stopped ones are read, not started.
        for (running, want) in [(true, vec!["s0"]), (false, vec!["s0", "s1", "s2"])] {
            view.update(cx, |app, _| {
                for r in app
                    .store
                    .finder
                    .rows
                    .iter_mut()
                    .filter(|r| r.task_key == task)
                {
                    let on = running && r.id == "s0";
                    r.status = if on { "running" } else { "stopped" }.into();
                }
                app.sessions.panes.clear();
            });
            while asked.try_recv().is_ok() {}
            cx.simulate_keystrokes("w");
            assert_eq!(read(&view, cx), want);
            let started = attached(&mut asked);
            assert_eq!(started, if running { vec!["s0"] } else { Vec::new() });
            cx.simulate_keystrokes("escape");
        }
    }

    /// A finished task's sessions are all closed: w still reads what its agents did.
    #[gpui::test]
    fn a_finished_tasks_agents_are_read(cx: &mut TestAppContext) {
        use serde_json::json;

        let (view, cx, mut asked, task) = open(&[], cx);
        cx.simulate_keystrokes("w");
        view.read_with(cx, |app, _| {
            assert!(app.on_tasks());
            assert!(app.toast.as_deref().unwrap().contains("no sessions yet"));
        });
        view.update(cx, |app, _| {
            let row = |id: &str, agent: &str, at: i64| {
                json!({"id": id, "task_id": "T1", "seq": at, "status": "closed",
                       "handle": format!("{agent}@{task}"), "created_at": at})
            };
            let work = crate::store::WorkRows {
                sessions: vec![
                    row("c1", "nova", 1),
                    row("c2", "nova", 2),
                    row("c3", "iris", 3),
                ],
                tasks: vec![json!({"id": "T1", "key": task})],
            };
            app.store.apply(crate::store::Update::Work(Box::new(work)));
        });
        while asked.try_recv().is_ok() {}
        cx.simulate_keystrokes("w");
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
        assert_eq!(panes(&view, cx), ["c2", "c3"], "each at its newest");
        assert!(attached(&mut asked).is_empty(), "nothing starts");
        view.read_with(cx, |app, _| {
            assert!(app.sessions.panes.iter().all(|p| p.page));
            assert_eq!(
                app.wref().unwrap().sessions.len(),
                2,
                "nova's earlier one too"
            );
        });
        cx.simulate_keystrokes("escape");
        assert!(view.read_with(cx, |app, _| app.on_tasks()));
    }
}
