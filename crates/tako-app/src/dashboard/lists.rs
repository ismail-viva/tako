//! The Dashboard's lists: what needs you with its answers and buttons, the tasks in progress
//! by workspace, what comes up next and what finished lately.

use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, ClickEvent, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, div, px,
};

use super::model::{DoneRow, Model, NeedRow, QueueRow, RunRow, Track, Wait};
use super::{counted, more};
use crate::app::TakoApp;
use crate::components::badge::Kbd;
use crate::components::button::{Button, ButtonKind};
use crate::components::icon::{Glyph, Icon, path, type_glyph};
use crate::components::tooltip::Tooltip;
use crate::components::{hsla, wash};
use crate::needs::model::{Act, buttons};
use crate::needs::type_icon;
use crate::refs::with_app;
use crate::shell::nav::Destination;
use crate::theme::Theme;
use crate::usage::card;

/// A row's place among those j and k stop at, and whether it is the selected one.
#[derive(Debug, Clone, Copy)]
struct At {
    index: usize,
    on: bool,
}

/// Counts the rows on show as they are drawn.
pub(super) struct Rows {
    next: usize,
    selected: Option<usize>,
}

impl Rows {
    /// Starts at the first row, with `selected` picked.
    pub(super) fn new(selected: Option<usize>) -> Self {
        Self { next: 0, selected }
    }

    fn at(&mut self) -> At {
        let index = self.next;
        self.next += 1;
        At {
            index,
            on: self.selected == Some(index),
        }
    }
}

fn list() -> gpui::Div {
    div().flex().flex_col().gap(px(2.0)).px(px(6.0)).pb(px(6.0))
}

fn head(d: gpui::Div) -> gpui::Div {
    d.px(px(14.0)).pt(px(12.0)).pb(px(8.0))
}

fn mono(t: &Theme, s: &str) -> gpui::Div {
    div()
        .flex_none()
        .font(t.fonts.mono.clone())
        .text_size(px(12.0))
        .text_color(hsla(t.c.fg2))
        .child(s.to_owned())
}

fn name(s: &str) -> gpui::Div {
    div()
        .flex_1()
        .min_w_0()
        .truncate()
        .font_weight(FontWeight::MEDIUM)
        .child(s.to_owned())
}

/// Small text at a row's end; darker on the selected row, whose wash takes contrast away.
fn meta(t: &Theme, on: bool, s: impl Into<SharedString>) -> gpui::Div {
    div()
        .flex_none()
        .text_size(px(12.0))
        .text_color(hsla(if on { t.c.fg2 } else { t.c.fg3 }))
        .child(s.into())
}

fn line(t: &Theme, s: &str) -> gpui::Div {
    div()
        .px(px(8.0))
        .pb(px(8.0))
        .text_size(px(12.0))
        .text_color(hsla(t.c.fg3))
        .child(s.to_owned())
}

impl TakoApp {
    /// The box of a row: a click selects it, a second opens it.
    fn dash_row(&self, id: &str, at: At) -> gpui::Stateful<gpui::Div> {
        let c = &self.theme.c;
        let picked = id.to_owned();
        let selector = format!("dash-row-{}", at.index);
        div()
            .id(SharedString::from(format!("dash-row-{id}")))
            .debug_selector(move || selector.clone())
            .relative()
            .w_full()
            .rounded(px(7.0))
            .border_1()
            .border_color(gpui::transparent_black())
            .cursor_pointer()
            .map(|d| {
                if at.on {
                    d.bg(wash(
                        c.accent,
                        if self.theme.is_dark() { 0.10 } else { 0.06 },
                    ))
                    .border_color(hsla(c.accent_ring))
                } else {
                    d.hover(|d| d.bg(hsla(c.hover)))
                }
            })
            .on_click(with_app(move |app: &mut Self, e: &ClickEvent, cx| {
                app.dashboard_select(at.index, picked.clone(), cx);
                if e.click_count() > 1 {
                    app.dashboard_open(cx);
                }
            }))
            .children(self.dash_reveal.mark(at.on))
    }

    /// What needs you, longest wait first; the selected one opens to its answers and buttons.
    pub(super) fn dash_needs(&self, m: &Model, rows: &mut Rows) -> AnyElement {
        let t = &self.theme;
        let mut items = Vec::new();
        for n in m.needs_shown() {
            let at = rows.at();
            items.push(self.need_row(n, at));
        }
        let hidden = m.needs.len() - m.needs_shown().len();
        card(t)
            .child(
                head(counted(
                    t,
                    path::INBOX,
                    t.c.orange,
                    "Needs you",
                    m.needs.len(),
                ))
                .child(div().flex_1())
                .when(!m.needs.is_empty(), |d| {
                    d.child(meta(t, false, "Longest wait first").text_size(px(11.5)))
                }),
            )
            .when(m.needs.is_empty(), |d| d.child(quiet(t, m)))
            .when(!m.needs.is_empty(), |d| {
                d.child(list().children(items).when(hidden > 0, |d| {
                    d.child(more(
                        t,
                        "dash-more-needs",
                        format!("{hidden} more in Needs you"),
                        Destination::NeedsYou,
                    ))
                }))
            })
            .into_any_element()
    }

    fn need_row(&self, n: &NeedRow, at: At) -> AnyElement {
        let t = &self.theme;
        let c = t.status_color(n.status);
        let icon = need_icon(&n.approval_type, n.status);
        let about = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(7.0))
            .mt(px(3.0))
            .text_size(px(12.0))
            .child(
                div()
                    .flex_none()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(hsla(c))
                    .child(n.kind_label),
            )
            .when(!n.task.is_empty(), |d| d.child(mono(t, &n.task)))
            .when(!n.from.is_empty(), |d| {
                d.child(meta(t, at.on, n.from.clone()).truncate())
            });
        let wait = if n.late { t.c.orange } else { t.c.fg2 };
        self.dash_row(&n.id, at)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_start()
                    .gap(px(12.0))
                    .px(px(8.0))
                    .py(px(9.0))
                    .child(
                        div()
                            .size(px(30.0))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(8.0))
                            .bg(wash(c, 0.14))
                            .child(Icon::new(icon, c).size(16.0)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .font_weight(FontWeight::MEDIUM)
                                    .line_height(px(18.0))
                                    .child(n.title.clone()),
                            )
                            .child(about),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .flex_row()
                            .items_center()
                            .gap(px(4.0))
                            .text_size(px(12.0))
                            .text_color(hsla(wait))
                            .child(Icon::new(path::CLOCK, wait).size(12.0))
                            .child(n.age.clone()),
                    ),
            )
            .when(at.on, |d| d.child(self.need_answers(n)))
            .into_any_element()
    }

    /// The selected decision's options and buttons.
    fn need_answers(&self, n: &NeedRow) -> AnyElement {
        let t = &self.theme;
        let body = div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .pl(px(50.0))
            .pr(px(8.0))
            .pb(px(10.0));
        let row = |items: Vec<AnyElement>| {
            div()
                .flex()
                .flex_row()
                .flex_wrap()
                .gap(px(6.0))
                .children(items)
        };
        let Some(a) = self.dash_approval(&n.id, &n.task) else {
            // A task that is stuck without a question of its own.
            let open = Button::new(t, "dash-need-open", "Open the task")
                .kind(ButtonKind::Secondary)
                .shortcut("⏎")
                .on_click(with_app(|app: &mut Self, _: &ClickEvent, cx| {
                    app.dashboard_open(cx);
                }));
            return body
                .child(row(vec![open.into_any_element()]))
                .into_any_element();
        };
        let picked = self.dash.option.min(a.options.len().saturating_sub(1));
        let options = a
            .options
            .iter()
            .enumerate()
            .map(|(i, o)| option(t, i, o, i == picked).into_any_element())
            .collect::<Vec<_>>();
        let b = buttons(&a.approval_type);
        let mut acts = vec![(b.primary, "a", Act::Approve, ButtonKind::Primary)];
        acts.extend(
            b.secondary
                .map(|l| (l, "c", Act::Changes, ButtonKind::Secondary)),
        );
        acts.extend(b.reject.map(|l| (l, "x", Act::Reject, ButtonKind::Plain)));
        let id = a.id.clone();
        let acts = acts
            .into_iter()
            .map(|(label, key, act, kind)| {
                let id = id.clone();
                Button::new(t, SharedString::from(format!("dash-act-{key}")), label)
                    .kind(kind)
                    .shortcut(self.keys_of(match act {
                        Act::Approve => "approval.approve",
                        Act::Changes => "approval.request_changes",
                        Act::Reject => "approval.deny",
                    }))
                    .on_click(with_app(move |app: &mut Self, _: &ClickEvent, cx| {
                        cx.stop_propagation();
                        app.dashboard_need_decide(&id, act, cx);
                    }))
                    .into_any_element()
            })
            .collect();
        body.when(!options.is_empty(), |d| d.child(row(options)))
            .child(row(acts))
            .into_any_element()
    }

    /// The tasks agents are working on, each with its workspaces' progress.
    pub(super) fn dash_running(&self, m: &Model, rows: &mut Rows) -> AnyElement {
        let t = &self.theme;
        let mut items = Vec::new();
        for r in &m.running {
            let at = rows.at();
            items.push(self.run_row(r, at));
        }
        let none = match m.queue.first() {
            _ if !items.is_empty() => None,
            Some(_) => Some("Nothing is running. The queue starts when a slot is free."),
            None => Some("Nothing is running."),
        };
        card(t)
            .child(head(counted(
                t,
                path::PLAY,
                t.c.blue,
                "In progress",
                m.running.len(),
            )))
            .child(list().children(none.map(|s| line(t, s))).children(items))
            .into_any_element()
    }

    fn run_row(&self, r: &RunRow, at: At) -> AnyElement {
        let t = &self.theme;
        let (kind, icon) = r
            .kind
            .as_ref()
            .map_or(("Task", path::TASKS), |(name, icon)| {
                (name.as_str(), type_glyph(icon))
            });
        let faces = r.agents.iter().take(4).enumerate().map(|(i, a)| {
            div().when(i > 0, |d| d.ml(px(-5.0))).child(self.agent_link(
                format!("dash-agent-{}-{a}", r.id),
                a,
                Some(&r.key),
                self.agent_avatar(a, 20.0),
            ))
        });
        let soft = if at.on { t.c.fg2 } else { t.c.fg3 };
        self.dash_row(&r.id, at)
            .flex()
            .flex_col()
            .gap(px(8.0))
            .px(px(8.0))
            .py(px(8.0))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(9.0))
                    .child(
                        div()
                            .id(SharedString::from(format!("dash-type-{}", r.id)))
                            .tooltip(Tooltip::text(t, kind.to_owned()))
                            .child(Icon::new(icon, soft).size(14.0)),
                    )
                    .child(mono(t, &r.key))
                    .child(name(&r.title))
                    .child(div().flex().flex_none().flex_row().children(faces))
                    .child(meta(t, at.on, r.age.clone()).w(px(28.0)).text_right()),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .gap_x(px(18.0))
                    .gap_y(px(6.0))
                    .pl(px(23.0))
                    .children(r.tracks.iter().map(|k| self.track(k, at.on))),
            )
            .into_any_element()
    }

    /// One workspace's stage, bar and percentage.
    fn track(&self, k: &Track, on: bool) -> AnyElement {
        let t = &self.theme;
        let c = t.status_color(&k.status);
        #[allow(clippy::cast_precision_loss)]
        let part = gpui::relative(k.progress as f32 / 100.0);
        div()
            .flex_1()
            .min_w(px(200.0))
            .max_w(px(420.0))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .text_size(px(12.0))
            .when(!k.workspace.is_empty(), |d| {
                let c = self.ws_color_of(&k.workspace).unwrap_or(t.c.fg2);
                d.child(
                    div()
                        .flex_none()
                        .px(px(6.0))
                        .rounded(px(4.0))
                        .bg(wash(c, 0.14))
                        .font(t.fonts.mono.clone())
                        .text_size(px(11.0))
                        .line_height(px(18.0))
                        .text_color(hsla(c))
                        .child(k.workspace.clone()),
                )
            })
            .child(
                div()
                    .w(px(78.0))
                    .flex_none()
                    .truncate()
                    .text_color(hsla(t.c.fg2))
                    .child(k.stage.clone()),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h(px(5.0))
                    .rounded(px(3.0))
                    .overflow_hidden()
                    .bg(wash(c, 0.22))
                    .child(div().h_full().w(part).rounded(px(3.0)).bg(hsla(c))),
            )
            .child(
                meta(t, on, format!("{}%", k.progress))
                    .w(px(34.0))
                    .text_right(),
            )
            .into_any_element()
    }

    /// The queue's first tasks and what each waits for.
    pub(super) fn dash_queue(&self, m: &Model, rows: &mut Rows) -> AnyElement {
        let t = &self.theme;
        let mut items = Vec::new();
        for (i, r) in m.queue.iter().enumerate() {
            let at = rows.at();
            items.push(self.queue_row(i, r, at));
        }
        card(t)
            .child(
                head(counted(t, path::CLOCK, t.c.fg3, "Up next", m.stand.queued))
                    .child(div().flex_1())
                    .child(more(
                        t,
                        "dash-all-tasks",
                        "All in Tasks".to_owned(),
                        Destination::Tasks,
                    )),
            )
            .child(list().children(items))
            .into_any_element()
    }

    fn queue_row(&self, i: usize, r: &QueueRow, at: At) -> AnyElement {
        let t = &self.theme;
        let (icon, c) = match r.wait {
            Wait::Next => (path::PLAY, t.c.blue),
            Wait::Queued => (path::CLOCK, if at.on { t.c.fg2 } else { t.c.fg3 }),
            Wait::Task => (path::LOCK, if at.on { t.c.fg2 } else { t.c.fg3 }),
        };
        self.dash_row(&r.id, at)
            .flex()
            .flex_row()
            .items_center()
            .gap(px(10.0))
            .h(px(34.0))
            .px(px(8.0))
            .child(
                meta(t, at.on, (i + 1).to_string())
                    .w(px(14.0))
                    .text_center(),
            )
            .child(mono(t, &r.key))
            .child(name(&r.title))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .flex_row()
                    .items_center()
                    .gap(px(5.0))
                    .text_size(px(12.0))
                    .text_color(hsla(c))
                    .child(Icon::new(icon, c).size(12.0))
                    .child(r.wait.label()),
            )
            .into_any_element()
    }

    /// The tasks finished last: how long each took, and when it was done.
    pub(super) fn dash_done(&self, m: &Model, rows: &mut Rows) -> AnyElement {
        let t = &self.theme;
        let mut items = Vec::new();
        for r in &m.done {
            let at = rows.at();
            items.push(self.done_row(r, at));
        }
        card(t)
            .child(head(super::title(
                t,
                path::CHECK,
                t.c.green,
                "Finished lately",
            )))
            .child(list().children(items))
            .into_any_element()
    }

    fn done_row(&self, r: &DoneRow, at: At) -> AnyElement {
        let t = &self.theme;
        self.dash_row(&r.id, at)
            .flex()
            .flex_row()
            .items_center()
            .gap(px(10.0))
            .h(px(34.0))
            .px(px(8.0))
            .child(mono(t, &r.key))
            .child(name(&r.title))
            .when(!r.took.is_empty(), |d| {
                d.child(
                    div()
                        .id(SharedString::from(format!("dash-took-{}", r.id)))
                        .flex_none()
                        .text_size(px(12.0))
                        .text_color(hsla(t.c.fg2))
                        .tooltip(Tooltip::text(t, "From created to done"))
                        .child(r.took.clone()),
                )
            })
            .child(meta(t, at.on, r.age.clone()).w(px(28.0)).text_right())
            .into_any_element()
    }
}

/// The icon for what a row asks; a blocked task has one of its own.
pub(super) fn need_icon(kind: &str, status: &str) -> Glyph {
    if kind.is_empty() && status == "blocked" {
        path::ALERT
    } else {
        type_icon(kind)
    }
}

/// Nothing waits for you: said once, with what goes on meanwhile.
fn quiet(t: &Arc<Theme>, m: &Model) -> impl IntoElement {
    let meanwhile = match m.running.len() {
        0 => "No task is running either.".to_owned(),
        1 => "One task is moving on its own.".to_owned(),
        n => format!("{n} tasks are moving on their own."),
    };
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(12.0))
        .px(px(14.0))
        .pt(px(6.0))
        .pb(px(16.0))
        .child(
            div()
                .size(px(32.0))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(8.0))
                .bg(wash(t.c.green, 0.14))
                .child(Icon::new(path::CHECK, t.c.green).size(18.0)),
        )
        .child(
            div()
                .child(
                    div()
                        .font_weight(FontWeight::MEDIUM)
                        .child("Nothing is waiting on you"),
                )
                .child(
                    div()
                        .mt(px(2.0))
                        .text_size(px(12.0))
                        .text_color(hsla(t.c.fg3))
                        .child(meanwhile),
                ),
        )
}

/// One of a question's options: the picked one is what the answer sends.
fn option(t: &Arc<Theme>, i: usize, text: &str, on: bool) -> impl IntoElement {
    let c = &t.c;
    let selector = format!("dash-option-{i}");
    div()
        .id(SharedString::from(selector.clone()))
        .debug_selector(move || selector.clone())
        .max_w_full()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .min_h(px(28.0))
        .px(px(8.0))
        .py(px(3.0))
        .rounded(px(6.0))
        .border_1()
        .cursor_pointer()
        .map(|d| {
            if on {
                d.bg(hsla(c.accent_soft)).border_color(hsla(c.accent_ring))
            } else {
                d.bg(hsla(c.raised))
                    .border_color(hsla(c.line2))
                    .hover(|d| d.bg(hsla(c.hover)))
            }
        })
        .on_click(with_app(move |app: &mut TakoApp, _: &ClickEvent, cx| {
            cx.stop_propagation();
            app.dash.option = i;
            cx.notify();
        }))
        .child(Kbd::new(t, (i + 1).to_string()))
        .child(div().min_w_0().child(text.to_owned()))
}
