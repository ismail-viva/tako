//! The task detail screen (step 7.4): one task with its goal, scope, criteria, work items,
//! agents and sessions, notes, check runs, approvals, branch and worktrees, and timeline. It
//! opens over Tasks or the Dashboard (Enter), reads takod's `task.detail` through the
//! connection thread (re-read after every event) and runs its actions through takod:
//! launch agents is `session.launch`. Escape goes back.

pub(crate) mod model;

use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement,
    ScrollHandle, SharedString, StatefulInteractiveElement as _, Styled as _, div, px,
};

use self::model::{Line, Model, Section};
use crate::app::TakoApp;
use crate::components::badge::{PriorityBadge, StatusBadge};
use crate::components::button::{Button, ButtonKind};
use crate::components::card::Card;
use crate::components::feedback::StateView;
use crate::components::hsla;
use crate::connection::Request;
use crate::shell::nav::Destination;
use crate::theme::Theme;

/// The open detail screen.
#[derive(Debug, Clone)]
pub(crate) struct DetailState {
    /// The task, by key (or id).
    pub(crate) task: String,
    /// The screen it opened over; it shows while that screen is the destination.
    pub(crate) from: Destination,
    scroll: ScrollHandle,
}

impl TakoApp {
    /// Opens `task`'s detail over the current screen and asks takod to watch it.
    pub(crate) fn open_detail(&mut self, task: String, cx: &mut Context<Self>) {
        self.store.detail = None;
        self.detail = Some(DetailState {
            task: task.clone(),
            from: self.shell.destination,
            scroll: ScrollHandle::new(),
        });
        if !self
            .control
            .as_ref()
            .is_some_and(|c| c.send(Request::OpenDetail(Some(task))))
        {
            self.toast("Can't reach takod".into(), cx);
        }
        cx.notify();
    }

    /// Back to the screen under it (Escape).
    pub(crate) fn close_detail(&mut self, cx: &mut Context<Self>) {
        self.detail = None;
        self.store.detail = None;
        if let Some(c) = &self.control {
            c.send(Request::OpenDetail(None));
        }
        cx.notify();
    }

    /// Whether the detail screen is what shows.
    pub(crate) fn on_detail(&self) -> bool {
        self.detail
            .as_ref()
            .is_some_and(|d| d.from == self.shell.destination)
    }

    /// The model of the detail on show, once read.
    pub(crate) fn detail_model(&self) -> Option<Result<Model, String>> {
        match self.store.detail.as_ref()? {
            Ok(d) => Some(Ok(model::build(d))),
            Err(e) => Some(Err(e.clone())),
        }
    }

    /// Launch agents (a): resumes the task's stopped sessions through takod.
    pub(crate) fn detail_launch(&mut self, cx: &mut Context<Self>) {
        let Some(d) = self.detail.as_ref().filter(|_| self.on_detail()) else {
            return;
        };
        let task = d.task.clone();
        if !self
            .control
            .as_ref()
            .is_some_and(|c| c.send(Request::Launch(task)))
        {
            self.toast("Can't reach takod".into(), cx);
        }
    }

    /// Open a shell (s): the task's worktrees. A shell pane comes with the Sessions screen.
    pub(crate) fn detail_shell(&mut self, cx: &mut Context<Self>) {
        if !self.on_detail() {
            return;
        }
        let Some(Ok(d)) = self.store.detail.as_ref() else {
            return;
        };
        let mut paths: Vec<&str> = d
            .sessions
            .iter()
            .map(|s| s.worktree_path.as_str())
            .chain(
                d.workspaces
                    .iter()
                    .filter_map(|w| w.shared_worktree_path.as_deref()),
            )
            .collect();
        paths.sort_unstable();
        paths.dedup();
        let text = if paths.is_empty() {
            format!("{} has no worktree yet", d.task.key)
        } else {
            format!(
                "Tako can't open a shell here yet. Worktrees: {}",
                paths.join(", ")
            )
        };
        self.toast(text, cx);
    }

    /// takod's answer to a launch.
    pub(crate) fn launched(&mut self, result: Result<String, String>, cx: &mut Context<Self>) {
        let text = match result {
            Ok(text) => text,
            Err(e) => format!("Can't launch: {e}"),
        };
        self.toast(text, cx);
    }

    /// The screen.
    pub(crate) fn detail_view(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = Arc::clone(&self.theme);
        let Some(state) = &self.detail else {
            return div().into_any_element();
        };
        let m = match self.detail_model() {
            None => return StateView::loading(&t, "Loading the task…").into_any_element(),
            Some(Err(e)) => {
                return StateView::error(
                    &t,
                    "Can't show the task",
                    format!("{e}. Press Escape to go back."),
                )
                .into_any_element();
            }
            Some(Ok(m)) => m,
        };
        let launch = Button::new(&t, "detail-launch", "Launch agents")
            .kind(ButtonKind::Primary)
            .when_some(self.key_hint("session.attach@task"), Button::shortcut)
            .on_click(cx.listener(|app, _, _, cx| app.detail_launch(cx)));
        let shell = Button::new(&t, "detail-shell", "Open a shell")
            .kind(ButtonKind::Secondary)
            .when_some(self.key_hint("session.shell@task"), Button::shortcut)
            .on_click(cx.listener(|app, _, _, cx| app.detail_shell(cx)));
        let back = Button::new(&t, "detail-back", "Back")
            .shortcut("esc")
            .on_click(cx.listener(|app, _, _, cx| app.close_detail(cx)));
        div()
            .id("task-detail")
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&state.scroll)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(12.0))
                    .p(px(20.0))
                    .child(header(&t, &m))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .gap(px(8.0))
                            .child(launch)
                            .child(shell)
                            .child(back),
                    )
                    .children(m.sections.iter().map(|s| section(&t, s))),
            )
            .into_any_element()
    }
}

fn header(t: &Arc<Theme>, m: &Model) -> impl IntoElement {
    let facts = m.facts.iter().map(|(label, value)| {
        div()
            .flex()
            .flex_row()
            .gap(px(4.0))
            .child(div().text_color(hsla(t.c.fg3)).child(*label))
            .child(div().text_color(hsla(t.c.fg2)).child(value.clone()))
    });
    div()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .child(
                    div()
                        .font(t.fonts.mono.clone())
                        .text_color(hsla(t.c.fg3))
                        .child(m.key.clone()),
                )
                .child(
                    div()
                        .text_size(px(t.sizes.ui * 1.4))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(m.title.clone()),
                )
                .child(StatusBadge::new(t, m.status.clone()).label(m.stage.clone()))
                .child(PriorityBadge::new(t, m.priority)),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .flex_wrap()
                .gap_x(px(16.0))
                .gap_y(px(4.0))
                .text_size(px(t.sizes.small))
                .children(facts),
        )
}

fn section(t: &Arc<Theme>, s: &Section) -> impl IntoElement {
    let mut card = Card::new(t).title(s.title);
    if s.lines.is_empty() {
        card = card.child(
            div()
                .text_size(px(t.sizes.small))
                .text_color(hsla(t.c.fg3))
                .child(s.empty),
        );
    }
    card.children(s.lines.iter().map(|l| line(t, l, s.title)))
}

/// One line of a section. A field (no status, with a body) shows its label as a small
/// caption, and drops it when it only repeats the section's title.
fn line(t: &Arc<Theme>, l: &Line, title: &str) -> impl IntoElement {
    let field = l.status.is_none() && l.body.is_some();
    let caption = field && l.meta.is_empty();
    let repeat = caption && l.text.eq_ignore_ascii_case(title);
    div()
        .flex()
        .flex_col()
        .gap(px(2.0))
        .when(caption && !repeat, |d| {
            d.child(
                div()
                    .text_size(px(t.sizes.small))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(hsla(t.c.fg3))
                    .child(l.text.clone()),
            )
        })
        .when(!caption, |d| {
            d.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .children(l.status.clone().map(|s| StatusBadge::new(t, s)))
                    .child(div().text_color(hsla(t.c.fg)).child(l.text.clone()))
                    .when(!l.meta.is_empty(), |d| {
                        d.child(
                            div()
                                .text_size(px(t.sizes.small))
                                .text_color(hsla(t.c.fg3))
                                .child(SharedString::from(l.meta.clone())),
                        )
                    }),
            )
        })
        .children(l.body.clone().map(|b| {
            div()
                .text_size(px(if caption { t.sizes.ui } else { t.sizes.small }))
                .text_color(hsla(if caption { t.c.fg } else { t.c.fg2 }))
                .whitespace_normal()
                .child(b)
        }))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use gpui::TestAppContext;

    use super::*;
    use crate::store::Update;

    /// Enter on a task in Tasks opens its detail through takod; a and s run its actions;
    /// Escape goes back and stops the watch.
    #[gpui::test]
    fn enter_opens_and_a_launches(cx: &mut TestAppContext) {
        let (view, cx, mut asked) = crate::tasks::tests::open(20, cx);
        let key = view.read_with(cx, |app, _| {
            let m = app.tasks_model().unwrap();
            app.tasks_selected(&m).unwrap().key
        });
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        assert_eq!(
            asked.try_recv().unwrap(),
            Request::OpenDetail(Some(key.clone()))
        );
        view.read_with(cx, |app, _| {
            assert!(app.on_detail());
            assert!(app.detail_model().is_none(), "loading until takod answers");
        });

        let mut d = model::tests::full();
        d.task.key.clone_from(&key);
        view.update(cx, |app, cx| {
            app.store.apply(Update::Detail(Ok(Box::new(d))));
            cx.notify();
        });
        cx.update(|window, cx| window.draw(cx).clear(cx));
        view.read_with(cx, |app, _| {
            assert_eq!(app.detail_model().unwrap().unwrap().key, key);
        });

        // a launches the task's agents through takod (vim preset; Enter on mac).
        cx.simulate_keystrokes("a");
        cx.run_until_parked();
        assert_eq!(asked.try_recv().unwrap(), Request::Launch(key.clone()));
        view.update(cx, |app, cx| {
            app.launched(Ok(format!("{key}: 1 resumed")), cx)
        });
        view.read_with(cx, |app, _| {
            assert_eq!(
                app.toast.as_deref(),
                Some(format!("{key}: 1 resumed").as_str())
            );
        });
        // s names the worktrees.
        cx.simulate_keystrokes("s");
        view.read_with(cx, |app, _| {
            let toast = app.toast.as_deref().unwrap();
            assert!(
                toast.contains("/wt/nova") && toast.contains("/wt/shop-42"),
                "{toast}"
            );
        });
        // Tasks keys don't apply on the detail.
        cx.simulate_keystrokes("shift-k");
        cx.run_until_parked();
        assert!(asked.try_recv().is_err());

        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        assert_eq!(asked.try_recv().unwrap(), Request::OpenDetail(None));
        view.read_with(cx, |app, _| {
            assert!(!app.on_detail());
            assert!(app.store.detail.is_none());
        });
    }

    /// A task takod no longer has shows its error.
    #[gpui::test]
    fn a_gone_task_shows_the_error(cx: &mut TestAppContext) {
        let (view, cx, _asked) = crate::tasks::tests::open(5, cx);
        cx.simulate_keystrokes("enter");
        view.update(cx, |app, cx| {
            app.store
                .apply(Update::Detail(Err("no task SHOP-9".into())));
            cx.notify();
        });
        cx.update(|window, cx| window.draw(cx).clear(cx));
        view.read_with(cx, |app, _| {
            assert_eq!(app.detail_model().unwrap().unwrap_err(), "no task SHOP-9");
        });
    }
}
