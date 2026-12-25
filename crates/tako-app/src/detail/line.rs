//! Draws the Progress tab as lines: a workspace's stages and the delivery's steps beside each
//! other, then what happened in the selected one and on the whole task.

use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, Div, FontWeight, InteractiveElement as _, IntoElement, SharedString,
    StatefulInteractiveElement as _, Styled as _, div, px,
};

use super::model::Model;
use super::moments::{Moment, What};
use super::runs::{Row, Work};
use super::view::{PAD, dim, wchip};
use crate::app::TakoApp;
use crate::components::badge::Kbd;
use crate::components::icon::{Icon, path};
use crate::components::segmented::Segmented;
use crate::components::tooltip::Tooltip;
use crate::components::{hsla, wash};
use crate::flow::view::{color, label, status_sign};
use crate::prose::line;
use crate::selection::SelectText as _;
use crate::theme::Theme;

/// The least width a step keeps; with more of them the line scrolls.
const STEP_W: f32 = 104.0;

impl TakoApp {
    /// The steps as lines, across the page.
    pub(super) fn lines_view(&self, w: &Work, cx: &mut Context<Self>) -> Div {
        let t = Arc::clone(&self.theme);
        div()
            .flex()
            .flex_none()
            .flex_col()
            .gap(px(14.0))
            .w_full()
            .pt(px(14.0))
            .pb(px(16.0))
            .border_b_1()
            .border_color(hsla(t.c.line))
            .children(
                w.rows
                    .iter()
                    .enumerate()
                    .map(|(i, r)| self.line_row(w, i, r, cx)),
            )
    }

    /// Line or Graph, with its key.
    pub(super) fn steps_switch(&self, cx: &mut Context<Self>) -> Div {
        let t = &self.theme;
        let app = cx.entity().downgrade();
        div()
            .flex()
            .flex_none()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .child(
                Segmented::new(
                    t,
                    "progress-view",
                    ["Line", "Graph"],
                    usize::from(self.on_graph()),
                )
                .on_select(move |i, _, cx| {
                    let _gone = app.update(cx, |app, cx| app.detail_view_as(i == 1, cx));
                }),
            )
            .child(Kbd::new(t, self.keys_of("task.view@task")))
    }

    fn line_row(&self, w: &Work, i: usize, r: &Row, cx: &mut Context<Self>) -> AnyElement {
        let t = &self.theme;
        let head = w.graph.heads.get(r.head).cloned().unwrap_or_default();
        let title = div()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(px(8.0))
            .px(px(PAD))
            .min_h(px(28.0))
            .children(head.code.as_deref().map(|c| wchip(self, c)))
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(head.name.clone()),
            )
            .child(dim(t, head.note.clone()))
            .child(div().flex_1())
            // The switches are for all lines: they stand once.
            .when(i == 0, |d| {
                d.children(self.run_chips(cx)).child(self.steps_switch(cx))
            });
        let last = r.nodes.len().saturating_sub(1);
        let steps = r.nodes.iter().enumerate().flat_map(|(n, at)| {
            let arrow = (n < last).then(|| {
                div()
                    .flex_none()
                    .child(Icon::new(path::FORWARD, t.c.fg3).size(12.0))
                    .into_any_element()
            });
            std::iter::once(self.line_step(w, *at, cx)).chain(arrow)
        });
        div()
            .flex()
            .flex_col()
            .gap(px(9.0))
            .child(title)
            .child(
                div().id(("progress-line", i)).overflow_x_scroll().child(
                    div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(3.0))
                            .min_w_full()
                            .px(px(PAD))
                            // Room for the ring around the selected one.
                            .py(px(2.0))
                            .children(steps),
                ),
            )
            .into_any_element()
    }

    fn line_step(&self, w: &Work, at: usize, cx: &mut Context<Self>) -> AnyElement {
        let t = &self.theme;
        let Some(n) = w.graph.nodes.get(at) else {
            return div().into_any_element();
        };
        let on = at == w.at;
        let begun = !matches!(n.status.as_str(), "not_started" | "pending");
        let c = if begun { color(t, &n.status) } else { t.c.gray };
        let live = matches!(
            n.status.as_str(),
            "running" | "waiting" | "failed" | "timed_out"
        );
        let words = format!("{}: {}, {}", n.name, label(&n.status), n.sub);
        div()
            .id(("progress-step", at))
            .debug_selector(move || format!("progress-step-{at}"))
            .role(gpui::Role::Button)
            .aria_label(SharedString::from(words.clone()))
            .aria_selected(on)
            .tooltip(Tooltip::text(t, words))
            .flex_1()
            .flex_basis(px(0.0))
            .min_w(px(STEP_W))
            .flex()
            .flex_col()
            .gap(px(3.0))
            .px(px(10.0))
            .py(px(8.0))
            .rounded(px(9.0))
            .border_1()
            .cursor_pointer()
            .bg(if live {
                wash(c, 0.13)
            } else {
                hsla(t.c.raised)
            })
            .border_color(if on {
                hsla(t.c.accent_fg)
            } else if live {
                wash(c, 0.42)
            } else {
                hsla(t.c.line)
            })
            .when(!on, |d| d.hover(|d| d.border_color(hsla(t.c.line2))))
            .when(on, |d| {
                d.shadow(vec![gpui::BoxShadow {
                    color: hsla(t.c.accent_ring),
                    offset: gpui::point(px(0.0), px(0.0)),
                    blur_radius: px(0.0),
                    spread_radius: px(2.0),
                    inset: false,
                }])
            })
            .on_click(cx.listener(move |app, _, _, cx| app.detail_focus_at(at, cx)))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(7.0))
                    .child(status_sign(t, &n.status, 16.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(12.5))
                            .line_height(px(18.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(hsla(if begun { t.c.fg } else { t.c.fg2 }))
                            .child(n.name.clone()),
                    ),
            )
            .child(
                div()
                    .truncate()
                    .text_size(px(11.0))
                    .line_height(px(15.0))
                    .text_color(hsla(if live { t.c.fg2 } else { t.c.fg3 }))
                    .child(n.sub.clone()),
            )
            .into_any_element()
    }

    /// Under the lines: what happened in the selected step, then on the whole task.
    pub(super) fn story_view(&self, w: &Work, m: &Model, cx: &mut Context<Self>) -> AnyElement {
        let t = Arc::clone(&self.theme);
        let (name, note) = w.panel.as_ref().map_or((String::new(), ""), |p| {
            let note = match p.status.as_str() {
                "running" => "what happens now",
                "waiting" => "waits for you",
                "not_started" | "pending" => "hasn’t started",
                _ => "what happened",
            };
            (p.name.clone(), note)
        });
        let nothing = match w.panel.as_ref().map(|p| p.status.as_str()) {
            Some("not_started" | "pending") => "Nothing yet: it comes after the steps before it.",
            Some("running" | "waiting") => "Nothing yet: it has just begun.",
            _ => "It left no notes.",
        };
        let rows = w.moments.iter().enumerate().map(|(i, x)| moment(&t, i, x));
        div()
            .flex()
            .flex_col()
            .gap(px(26.0))
            .px(px(PAD))
            .pt(px(18.0))
            .pb(px(32.0))
            .when(w.rows.is_empty(), |d| {
                let (title, text) = match m.status.as_str() {
                    "done" | "archived" => ("No steps", "It ended without agents at work."),
                    "ready" => (
                        "Not started yet",
                        "It is in the queue. Its steps show here once it starts.",
                    ),
                    _ => (
                        "Not started yet",
                        "Start it from Tasks. Its steps show here while agents work on it.",
                    ),
                };
                d.child(
                    div().child(heading(&t, title, "")).child(
                        div()
                            .text_size(px(13.0))
                            .text_color(hsla(t.c.fg2))
                            .child(text),
                    ),
                )
            })
            .when(!name.is_empty(), |d| {
                d.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(4.0))
                        .child(heading(&t, name, note))
                        .when(w.moments.is_empty(), |d| {
                            d.child(
                                div()
                                    .pt(px(4.0))
                                    .text_size(px(12.5))
                                    .text_color(hsla(t.c.fg3))
                                    .child(nothing),
                            )
                        })
                        .children(rows),
                )
            })
            .child(self.task_activity(m, cx))
            .into_any_element()
    }
}

/// A part's name and a dimmer note beside it.
pub(super) fn heading(t: &Theme, name: impl Into<SharedString>, note: &'static str) -> Div {
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .min_h(px(24.0))
        .text_size(px(13.5))
        .font_weight(FontWeight::SEMIBOLD)
        .child(name.into())
        .child(dim(t, note))
}

/// One thing that happened in the step.
fn moment(t: &Arc<Theme>, i: usize, m: &Moment) -> Div {
    let (icon, c) = match m.what {
        What::Edit => (path::EDIT, t.c.blue),
        What::Read => (path::SEARCH, t.c.gray),
        What::Run => (path::SESSIONS, t.c.violet),
        What::Say => (path::MESSAGE, t.c.gray),
        What::Commit => (path::COMMIT, t.c.blue),
        What::Ask => (path::QUESTION, t.c.orange),
        What::Answer => (path::MESSAGE, t.c.green),
        What::Start => (path::PLAY, t.c.gray),
        What::Good => (path::CHECK, t.c.green),
        What::Bad => (path::CLOSE, t.c.red),
    };
    div()
        .flex()
        .flex_row()
        .items_start()
        .gap(px(12.0))
        .py(px(8.0))
        .when(i > 0, |d| d.border_t_1().border_color(hsla(t.c.line)))
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(px(26.0))
                .rounded(px(t.radii.panel))
                .bg(wash(c, 0.14))
                .child(Icon::new(icon, c).size(14.0)),
        )
        .child(
            line(t, &m.text)
                .flex_1()
                .min_w_0()
                .pt(px(3.0))
                .text_size(px(13.0))
                .line_height(px(20.0)),
        )
        .child(dim(t, m.when.clone()).flex_none().pt(px(5.0)))
}
