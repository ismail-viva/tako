//! Draws the Run and Delivery tabs: a toolbar, the graph on its canvas, and the details of the
//! selected stage or step beside it.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, Div, FontWeight, InteractiveElement as _, IntoElement, SharedString,
    StatefulInteractiveElement as _, Styled as _, canvas, div, px,
};

use super::runs::{Tab, Work};
use super::stage::{Fact, Named, Panel};
use crate::app::TakoApp;
use crate::components::badge::{Kbd, status_label};
use crate::components::button::{Button, ButtonKind};
use crate::components::feedback::StateView;
use crate::components::hsla;
use crate::components::icon::path;
use crate::components::segmented::Segmented;
use crate::flow::layout::{Direction, plan};
use crate::flow::view::{Drawing, MARGIN, color, dots, draw, status_pill, status_sign};
use crate::refs::{Ref, with_app};
use crate::selection::SelectText as _;
use crate::theme::Theme;

/// Notes the size of the box around it in `to`, and draws again when it is another one: the
/// graph's direction and size depend on it.
pub(super) fn measure(to: &Rc<Cell<(f32, f32)>>) -> impl IntoElement + use<> {
    let to = Rc::clone(to);
    canvas(
        move |b, window, cx| {
            let now = (f32::from(b.size.width), f32::from(b.size.height));
            let was = to.replace(now);
            if (was.0 - now.0).abs() > 0.5 {
                window.defer(cx, |window, _| window.refresh());
            }
        },
        |_, (), _, _| {},
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

impl TakoApp {
    /// The graph of the tab on show, with its toolbar.
    pub(super) fn work_view(&self, w: &Work, tab: Tab, cx: &mut Context<Self>) -> Div {
        let t = Arc::clone(&self.theme);
        let main = div().size_full().flex().flex_col();
        if w.graph.nodes.is_empty() {
            let (title, text) = if tab == Tab::Run {
                (
                    "No run yet",
                    "A run starts when the scheduler picks the task up from Ready.",
                )
            } else {
                (
                    "Not delivering yet",
                    "Delivery begins when every workspace's track is done.",
                )
            };
            return main.child(StateView::empty(&t, title, text));
        }
        let Some(state) = self.detail.as_ref() else {
            return main;
        };
        let dir = self.detail_direction(&w.graph);
        let placed = plan(&w.graph.lanes, dir);
        let room = state.room.get().0;
        let fit = if room > 0.0 {
            ((room - 2.0 * MARGIN) / placed.size.0.max(1.0)).clamp(0.62, 1.0)
        } else {
            1.0
        };
        let zoom = state.zoom.unwrap_or(fit);
        state.shown.set(zoom);
        let pick: crate::flow::view::Pick = {
            let app = cx.entity().downgrade();
            Rc::new(move |at, _, cx| {
                let _gone = app.update(cx, |app, cx| app.detail_focus_at(at, cx));
            })
        };
        let graph = draw(
            &t,
            Drawing {
                graph: &w.graph,
                plan: &placed,
                zoom,
                selected: Some(w.at),
                face: &|who, size| self.agent_avatar(who, size).into_any_element(),
                tint: &|code| self.ws_color_of(code).unwrap_or(t.c.fg2),
                pick,
                mark: state.view.mark(true).map(IntoElement::into_any_element),
            },
        );
        main.child(self.work_bar(tab, dir, zoom, cx)).child(
            div()
                .relative()
                .flex_1()
                .min_h_0()
                .w_full()
                .border_t_1()
                .border_color(hsla(t.c.line))
                .child(measure(&state.room))
                .child(dots(&t))
                .child(
                    div()
                        .id("task-graph")
                        .size_full()
                        .overflow_scroll()
                        .track_scroll(state.view.handle())
                        .child(
                            // At least as wide as the canvas, so a small graph is in its middle.
                            div()
                                .flex()
                                .flex_row()
                                .justify_center()
                                .min_w_full()
                                .w(px(placed.size.0 * zoom + 2.0 * MARGIN))
                                .p(px(MARGIN))
                                .child(graph),
                        ),
                ),
        )
    }

    fn work_bar(&self, tab: Tab, dir: Direction, zoom: f32, cx: &mut Context<Self>) -> Div {
        let t = &self.theme;
        let detail = match self.store.detail.as_ref() {
            Some(Ok(d)) => Some(d),
            _ => None,
        };
        let left: Vec<AnyElement> = match (tab, detail) {
            (Tab::Run, Some(d)) => {
                let at = self
                    .detail
                    .as_ref()
                    .map_or(0, |s| s.run)
                    .min(d.runs.len().saturating_sub(1));
                let runs = d.runs.iter().enumerate().map(|(i, r)| {
                    chip(t, ("run", i), i == at)
                        .child(dot(t, &r.status))
                        .child(format!("Run {}", r.run_no))
                        .child(
                            div()
                                .text_color(hsla(t.c.fg3))
                                .child(status_label(&r.status)),
                        )
                        .on_click(cx.listener(move |app, _, _, cx| app.detail_run_at(i, cx)))
                });
                let many = d.runs.len() > 1;
                vec![
                    group(t).children(runs).into_any_element(),
                    div()
                        .flex()
                        .flex_row()
                        .gap(px(4.0))
                        .when(many, |d| {
                            d.child(Kbd::new(t, self.keys_of("task.run:prev@task")))
                                .child(Kbd::new(t, self.keys_of("task.run:next@task")))
                        })
                        .into_any_element(),
                ]
            }
            (Tab::Delivery, Some(d)) => d
                .delivery
                .iter()
                .flat_map(|r| {
                    let when = r.started_at.map_or_else(
                        || "Not started yet".to_owned(),
                        |at| format!("Started {}", super::graph::ago(d.now, at)),
                    );
                    [
                        status_pill(t, &r.status).into_any_element(),
                        div()
                            .text_size(px(12.0))
                            .text_color(hsla(t.c.fg2))
                            .child(when)
                            .into_any_element(),
                    ]
                })
                .collect(),
            _ => Vec::new(),
        };
        #[allow(clippy::cast_possible_truncation)] // A percentage.
        let percent = format!("{}%", (zoom * 100.0).round() as i32);
        let app = cx.entity().downgrade();
        div()
            .flex()
            .flex_none()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(px(8.0))
            .px(px(16.0))
            .py(px(9.0))
            .children(left)
            .child(div().flex_1())
            .child(
                group(t)
                    .child(
                        chip(t, "zoom-out", false)
                            .child("−")
                            .on_click(cx.listener(|app, _, _, cx| app.detail_zoom(false, cx))),
                    )
                    .child(
                        chip(t, "zoom-fit", false)
                            .child(percent)
                            .child(Kbd::new(t, self.keys_of("task.fit@task")))
                            .on_click(cx.listener(|app, _, _, cx| app.detail_fit(cx))),
                    )
                    .child(
                        chip(t, "zoom-in", false)
                            .child("+")
                            .on_click(cx.listener(|app, _, _, cx| app.detail_zoom(true, cx))),
                    ),
            )
            .child(
                Segmented::new(
                    t,
                    "graph-direction",
                    ["↓ Down", "→ Across"],
                    usize::from(dir == Direction::Across),
                )
                .on_select(move |i, _, cx| {
                    let to = if i == 0 {
                        Direction::Down
                    } else {
                        Direction::Across
                    };
                    let _gone = app.update(cx, |app, cx| app.detail_turn(to, cx));
                }),
            )
            .child(Kbd::new(t, self.keys_of("task.turn@task")))
    }

    /// The details of the selected stage or step.
    pub(super) fn stage_view(&self, p: &Panel, cx: &mut Context<Self>) -> Div {
        let t = Arc::clone(&self.theme);
        let shown = p
            .attempts
            .get(p.attempt)
            .map_or(p.status.as_str(), |(_, s)| s.as_str());
        let head = div()
            .flex()
            .flex_none()
            .flex_col()
            .gap(px(10.0))
            .px(px(16.0))
            .pt(px(14.0))
            .pb(px(12.0))
            .border_b_1()
            .border_color(hsla(t.c.line))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_start()
                    .gap(px(11.0))
                    .child(status_sign(&t, shown, 20.0).mt(px(2.0)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .text_size(px(15.0))
                                    .line_height(px(22.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(hsla(t.c.fg))
                                    .child(p.name.clone()),
                            )
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .line_height(px(17.0))
                                    .text_color(hsla(t.c.fg2))
                                    .child(p.kind.clone()),
                            ),
                    )
                    .child(status_pill(&t, shown)),
            )
            .when(p.attempts.len() > 1, |d| {
                d.child(group(&t).flex_wrap().self_start().children(
                    p.attempts.iter().enumerate().map(|(i, (n, status))| {
                        chip(&t, ("attempt", i), i == p.attempt)
                            .child(dot(&t, status))
                            .child(format!("Attempt {n}"))
                            .on_click(cx.listener(move |app, _, _, cx| {
                                app.detail_attempt_at(i, cx);
                            }))
                    }),
                ))
            })
            .children(self.stage_buttons(&t, p, cx))
            .children(
                self.detail
                    .as_ref()
                    .and_then(|d| d.picker)
                    .map(|i| self.picker_view(&t, i, cx)),
            );
        let blocks: Vec<AnyElement> = p.blocks.iter().map(|b| self.block(b, cx)).collect();
        div().size_full().flex().flex_col().child(head).child(
            div()
                .id("stage-details")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .track_scroll(self.parts.panel.handle())
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(14.0))
                        .px(px(16.0))
                        .pt(px(14.0))
                        .pb(px(24.0))
                        .when(!p.facts.is_empty(), |d| d.child(self.facts_view(&p.facts)))
                        .children(blocks),
                ),
        )
    }

    fn stage_buttons(&self, t: &Arc<Theme>, p: &Panel, cx: &mut Context<Self>) -> Option<Div> {
        let act = |id: &'static str, label: &'static str, command: &str| {
            Button::new(t, id, label)
                .kind(ButtonKind::Secondary)
                .shortcut(self.keys_of(command))
        };
        let mut row: Vec<Button> = Vec::new();
        if p.track.is_empty() {
            if p.status == "waiting" {
                row.push(
                    act("step-review", "Review and approve", "approval.open@task")
                        .kind(ButtonKind::Primary)
                        .icon(path::CHECK)
                        .on_click(cx.listener(|app, _, _, cx| app.needs_open_from_detail(cx))),
                );
            }
        } else {
            if p.can_decide {
                row.push(
                    act("stage-approve", "Approve", "approval.approve@task")
                        .kind(ButtonKind::Primary)
                        .icon(path::CHECK)
                        .on_click(cx.listener(|app, _, _, cx| app.stage_decide(true, cx))),
                );
                row.push(
                    act("stage-reject", "Send back", "approval.deny@task")
                        .kind(ButtonKind::Danger)
                        .on_click(cx.listener(|app, _, _, cx| app.stage_decide(false, cx))),
                );
            }
            if p.can_resume {
                row.push(
                    act("stage-resume", "Resume", "task.resume@task")
                        .kind(ButtonKind::Primary)
                        .icon(path::PLAY)
                        .on_click(cx.listener(|app, _, _, cx| app.stage_action("resume", cx))),
                );
            }
            if p.can_retry && !p.can_decide && p.status != "not_started" {
                row.push(
                    act("stage-retry", "Retry", "task.retry@task")
                        .icon(path::REFRESH)
                        .on_click(cx.listener(|app, _, _, cx| app.stage_action("retry", cx))),
                );
            }
            if p.can_retry && !p.can_decide {
                row.push(
                    act("stage-reassign", "Reassign", "task.reassign@task")
                        .icon(path::PERSON)
                        .on_click(cx.listener(|app, _, _, cx| app.set_picker(Some(0), cx))),
                );
            }
            if p.can_skip {
                row.push(
                    act("stage-skip", "Skip", "task.skip@task")
                        .on_click(cx.listener(|app, _, _, cx| app.stage_action("skip", cx))),
                );
            }
        }
        (!row.is_empty()).then(|| {
            div()
                .flex()
                .flex_row()
                .flex_wrap()
                .gap(px(6.0))
                .children(row)
        })
    }

    /// Labels and values, the agent and the session as references.
    pub(super) fn facts_view(&self, facts: &[Fact]) -> Div {
        let t = &self.theme;
        let task = self.detail.as_ref().map(|d| d.task.clone());
        div()
            .flex()
            .flex_col()
            .gap(px(7.0))
            .text_size(px(12.5))
            .line_height(px(18.0))
            .children(facts.iter().map(|f| {
                let words = |mono: bool| {
                    div()
                        .min_w_0()
                        .when(mono, |d| {
                            d.font(t.fonts.mono.clone()).text_size(px(t.sizes.small))
                        })
                        .child(f.value.clone())
                };
                let value: AnyElement = match &f.to {
                    Named::Agent => {
                        let face = div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(6.0))
                            .child(self.agent_avatar(&f.value, 18.0))
                            .child(words(false));
                        self.agent_link("stage-agent", &f.value, task.as_deref(), face)
                    }
                    Named::Session(id) => self
                        .link(
                            "stage-session",
                            Ref::Session {
                                id: id.clone(),
                                handle: f.value.clone(),
                            },
                        )
                        .text_color(hsla(t.c.accent_fg))
                        .child(words(true))
                        .into_any_element(),
                    Named::Code => words(true).into_any_element(),
                    Named::Nothing => words(false).into_any_element(),
                };
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(10.0))
                    .child(
                        div()
                            .w(px(76.0))
                            .flex_none()
                            .text_size(px(12.0))
                            .text_color(hsla(t.c.fg3))
                            .child(f.label),
                    )
                    .child(div().flex_1().min_w_0().flex().child(value))
            }))
    }

    fn picker_view(&self, t: &Arc<Theme>, at: usize, cx: &mut Context<Self>) -> AnyElement {
        div()
            .p(px(6.0))
            .rounded(px(t.radii.panel))
            .border_1()
            .border_color(hsla(t.c.line2))
            .bg(hsla(t.c.raised))
            .flex()
            .flex_col()
            .gap(px(2.0))
            .child(
                div()
                    .px(px(6.0))
                    .pb(px(2.0))
                    .text_size(px(t.sizes.small))
                    .text_color(hsla(t.c.fg3))
                    .child("Reassign to… (j k, Enter, Esc)"),
            )
            .children(
                self.active_agents()
                    .into_iter()
                    .enumerate()
                    .map(|(i, (code, name))| {
                        let on = i == at;
                        let (pick, who) = (code.clone(), name.clone());
                        div()
                            .id(("reassign", i))
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(8.0))
                            .h(px(28.0))
                            .px(px(8.0))
                            .rounded(px(t.radii.control - 1.0))
                            .text_size(px(12.5))
                            .cursor_pointer()
                            .when(on, |d| d.bg(hsla(t.c.sel)))
                            .when(!on, |d| d.hover(|s| s.bg(hsla(t.c.hover))))
                            .child(self.agent_avatar(&name, 18.0))
                            .child(div().text_color(hsla(t.c.fg)).child(name))
                            .child(div().text_color(hsla(t.c.fg3)).child(code))
                            .on_click(cx.listener(move |app, _, _, cx| {
                                app.set_picker(None, cx);
                                app.stage_reassign(&pick, &who, cx);
                            }))
                    }),
            )
            .into_any_element()
    }

    /// How far each workspace is, a bar for each stage; a click shows its stage.
    pub(super) fn progress_view(&self, list: &[super::model::Progress]) -> Vec<AnyElement> {
        let t = &self.theme;
        list.iter()
            .map(|p| {
                let at = p.at;
                div()
                    .id(SharedString::from(format!("progress-{}", p.code)))
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .mx(px(-8.0))
                    .px(px(8.0))
                    .py(px(6.0))
                    .rounded(px(t.radii.control))
                    .cursor_pointer()
                    .hover(|s| s.bg(hsla(t.c.hover)))
                    .on_click(with_app(move |app, _, cx| {
                        app.detail_show(Tab::Run, 0, at, cx);
                    }))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(8.0))
                            .text_size(px(12.5))
                            .child(super::view::wchip(self, &p.code))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(p.stage.clone()),
                            )
                            .child(status_pill(t, &p.status)),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .gap(px(3.0))
                            .children(p.stages.iter().map(|s| {
                                let idle = matches!(s.as_str(), "not_started" | "pending");
                                div().flex_1().h(px(5.0)).rounded(px(3.0)).bg(hsla(if idle {
                                    t.c.raised2
                                } else {
                                    color(t, s)
                                }))
                            })),
                    )
                    .into_any_element()
            })
            .collect()
    }
}

/// A row of chips in one frame, as the segmented control looks.
pub(super) fn group(t: &Theme) -> Div {
    div()
        .flex()
        .flex_none()
        .flex_row()
        .gap(px(2.0))
        .p(px(2.0))
        .rounded(px(t.radii.control))
        .bg(hsla(t.c.raised2))
        .border_1()
        .border_color(hsla(t.c.line2))
}

/// One choice in a [`group`].
pub(super) fn chip(t: &Theme, id: impl Into<gpui::ElementId>, on: bool) -> gpui::Stateful<Div> {
    div()
        .id(id)
        .flex()
        .flex_none()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .h(px(22.0))
        .px(px(9.0))
        .rounded(px(t.radii.control - 2.0))
        .text_size(px(12.0))
        .cursor_pointer()
        .map(|d| {
            if on {
                d.bg(hsla(t.c.content)).text_color(hsla(t.c.fg))
            } else {
                d.text_color(hsla(t.c.fg2)).hover(|s| s.bg(hsla(t.c.hover)))
            }
        })
}

/// A status as a dot.
fn dot(t: &Theme, status: &str) -> Div {
    div()
        .size(px(7.0))
        .flex_none()
        .rounded_full()
        .bg(hsla(color(t, status)))
}
