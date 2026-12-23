//! The task detail screen's drawing, as the design lays it out: a header with pills, meta and
//! actions; a main column of cards (Goal | Scope, acceptance criteria, work items, check runs
//! per iteration, Definition of done | Risks, approvals, timeline); and a 320px right column
//! (workspaces, agents and sessions, dependencies, notes, details).

use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, FontWeight, InteractiveElement as _, IntoElement, Rgba, SharedString,
    StatefulInteractiveElement as _, Styled as _, div, px,
};

use super::model::{Checklist, Dep, Event, Item, Iteration, Line, Model, Note, Person, Workspace};
use crate::app::TakoApp;
use crate::components::badge::{StatusBadge, status_label};
use crate::components::card::Card;
use crate::components::icon::{Glyph, Icon, path};
use crate::components::look::handle;
use crate::components::{hsla, wash};
use crate::refs::Ref;
use crate::selection::SelectText as _;
use crate::theme::Theme;

/// The right column's width (the design's aside).
const SIDE: f32 = 320.0;

/// A heading in the design's `.ctitle` look: a 14px icon, small semibold text, then `extra`.
fn ctitle(t: &Theme, glyph: Glyph, title: &'static str) -> gpui::Div {
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .text_size(px(11.5))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(hsla(t.c.fg2))
        .child(Icon::new(glyph, t.c.fg3).size(14.0))
        .child(title)
}

/// Dim words after a heading (`5 · all done`).
fn dim(t: &Theme, text: impl Into<SharedString>) -> impl IntoElement {
    div()
        .font_weight(FontWeight::MEDIUM)
        .text_color(hsla(t.c.fg3))
        .child(text.into())
}

/// A pill with no dot (the design's plain `.pill`), in `col`.
fn pill(t: &Theme, text: impl Into<SharedString>, col: Rgba) -> AnyElement {
    div()
        .flex()
        .flex_none()
        .items_center()
        .h(px(20.0))
        .px(px(8.0))
        .rounded(px(10.0))
        .bg(wash(col, 0.15))
        .text_color(hsla(col))
        .text_size(px(t.sizes.small))
        .font_weight(FontWeight::MEDIUM)
        .child(text.into())
        .into_any_element()
}

/// A status as a plain pill in its colour.
fn status_pill(t: &Theme, status: &str) -> AnyElement {
    pill(t, status_label(status), t.status_color(status))
}

/// Text in a card when its list is empty.
fn empty(t: &Theme, text: &'static str) -> impl IntoElement {
    div()
        .text_size(px(12.0))
        .text_color(hsla(t.c.fg3))
        .child(text)
}

/// Two cards side by side, each half the width and the same height.
fn pair(left: impl IntoElement, right: impl IntoElement) -> impl IntoElement {
    let half = |c: AnyElement| div().flex_1().min_w_0().flex().flex_col().child(c);
    div()
        .flex()
        .flex_row()
        .gap(px(12.0))
        .child(half(left.into_any_element()))
        .child(half(right.into_any_element()))
}

/// A paragraph that wraps.
fn para(text: String, size: f32, col: Rgba) -> impl IntoElement {
    div()
        .text_size(px(size))
        .text_color(hsla(col))
        .whitespace_normal()
        .child(text)
}

/// A workspace's short code as the design's `.wchip`, in its colour.
fn wchip(app: &TakoApp, code: &str) -> AnyElement {
    let t = &app.theme;
    let c = app.ws_color_of(code).unwrap_or(t.c.fg2);
    div()
        .flex()
        .flex_none()
        .items_center()
        .h(px(18.0))
        .px(px(6.0))
        .rounded(px(4.0))
        .bg(wash(c, 0.15))
        .font(t.fonts.mono.clone())
        .text_size(px(11.0))
        .font_weight(FontWeight::MEDIUM)
        .text_color(hsla(c))
        .child(code.to_owned())
        .into_any_element()
}

impl TakoApp {
    /// The header: key and pills, the 22px title, the meta line, and `buttons` on the right.
    pub(super) fn detail_header(&self, m: &Model, buttons: AnyElement) -> impl IntoElement {
        let t = &self.theme;
        let pills = div()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(px(8.0))
            .child(
                div()
                    .font(t.fonts.mono.clone())
                    .text_size(px(12.0))
                    .text_color(hsla(t.c.fg2))
                    .child(m.key.clone()),
            )
            .child(StatusBadge::new(t, m.status.clone()).label(m.stage.clone()))
            .child(pill(t, format!("Iteration {}", m.iteration), t.c.gray))
            .child(pill(t, format!("P{}", m.priority), t.c.gray));
        let lead = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.0))
            .when_some(m.lead.as_deref(), |d, who| {
                d.child(self.agent_avatar(who, 18.0))
            })
            .child(format!("Lead: {}", m.lead.as_deref().unwrap_or("none yet")));
        let lead = match m.lead.as_deref() {
            Some(who) => self.agent_link("detail-lead", who, Some(&m.key), lead),
            None => lead.into_any_element(),
        };
        let meta = div()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap_x(px(14.0))
            .gap_y(px(4.0))
            .text_size(px(12.0))
            .text_color(hsla(t.c.fg2))
            .child(lead)
            .when(!m.branch.is_empty(), |d| {
                d.child(div().font(t.fonts.mono.clone()).child(m.branch.clone()))
            })
            .children(m.meta.iter().map(|s| div().child(s.clone())));
        // The buttons sit beside the title when there's room and wrap under it otherwise.
        div()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_start()
            .gap(px(16.0))
            .child(
                div()
                    .flex_1()
                    .min_w(px(380.0))
                    .flex()
                    .flex_col()
                    .child(pills)
                    .child(
                        div()
                            .mt(px(8.0))
                            .mb(px(6.0))
                            .text_size(px(22.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(hsla(t.c.fg))
                            .whitespace_normal()
                            .child(m.title.clone()),
                    )
                    .child(meta),
            )
            .child(buttons)
    }

    /// The main column, under the header.
    pub(super) fn detail_main(&self, m: &Model) -> Vec<AnyElement> {
        let t = &self.theme;
        let mut out = Vec::new();
        if let Some(why) = &m.blocked {
            out.push(blocked(t, why).into_any_element());
        }
        out.push(pair(goal_card(t, m), scope_card(t, m)).into_any_element());
        out.push(criteria_card(t, &m.criteria).into_any_element());
        out.push(self.detail_items(m).into_any_element());
        out.push(checks(t, &m.iterations).into_any_element());
        out.push(pair(done_card(t, &m.done), risks_card(t, m)).into_any_element());
        out.push(approvals_card(t, &m.approvals).into_any_element());
        out.push(self.detail_timeline(&m.key, &m.timeline).into_any_element());
        out
    }

    /// Work items as a table: number, kind chip, title, what it waits on, workspace, agent,
    /// status.
    fn detail_items(&self, m: &Model) -> impl IntoElement {
        let t = &self.theme;
        let rows: Vec<AnyElement> = if m.items.is_empty() {
            vec![
                div()
                    .p(px(10.0))
                    .child(empty(t, "No work items yet: the plan adds them."))
                    .into_any_element(),
            ]
        } else {
            m.items.iter().map(|i| self.item_row(&m.key, i)).collect()
        };
        div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(
                ctitle(t, path::ITEMS, "Work items")
                    .px(px(4.0))
                    .child(dim(t, m.items_tally())),
            )
            .child(
                Card::new(&self.theme).child(div().m(px(-10.0)).flex().flex_col().children(rows)),
            )
    }

    fn item_row(&self, task: &str, i: &Item) -> AnyElement {
        let t = &self.theme;
        let kind = div().w(px(72.0)).flex_none().flex().justify_center().child(
            div()
                .h(px(18.0))
                .px(px(6.0))
                .rounded(px(4.0))
                .flex()
                .items_center()
                .bg(wash(t.c.gray, 0.14))
                .text_size(px(10.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(hsla(t.c.fg2))
                .child(i.kind.clone()),
        );
        let sub: Vec<String> = [Some(i.note.clone()), i.body.clone()]
            .into_iter()
            .flatten()
            .filter(|s| !s.is_empty())
            .collect();
        let title = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .child(
                div()
                    .truncate()
                    .text_color(hsla(t.c.fg))
                    .child(i.title.clone()),
            )
            .children(sub.into_iter().map(|s| {
                div()
                    .text_size(px(11.5))
                    .text_color(hsla(t.c.fg3))
                    .whitespace_normal()
                    .child(s)
            }));
        let agent = div()
            .w(px(96.0))
            .flex_none()
            .flex()
            .children(i.agent.as_deref().map(|who| {
                let face = div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(6.0))
                    .child(self.agent_avatar(who, 18.0))
                    .child(div().truncate().text_size(px(12.0)).child(who.to_owned()));
                self.agent_link(format!("item-agent-{}", i.n), who, Some(task), face)
            }));
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(10.0))
            .px(px(8.0))
            .py(px(6.0))
            .rounded(px(6.0))
            .text_size(px(12.5))
            .child(
                div()
                    .w(px(26.0))
                    .flex_none()
                    .font(t.fonts.mono.clone())
                    .text_size(px(12.0))
                    .text_color(hsla(t.c.fg3))
                    .child(i.n.clone()),
            )
            .child(kind)
            .child(title)
            .child(
                div()
                    .w(px(120.0))
                    .flex_none()
                    .truncate()
                    .text_size(px(12.0))
                    .text_color(hsla(t.c.fg3))
                    .child(i.dep.clone()),
            )
            .child(
                div()
                    .w(px(62.0))
                    .flex_none()
                    .flex()
                    .children(i.workspace.as_deref().map(|c| wchip(self, c))),
            )
            .child(agent)
            .child(
                div()
                    .w(px(92.0))
                    .flex_none()
                    .flex()
                    .justify_end()
                    .child(status_pill(t, &i.status)),
            )
            .into_any_element()
    }

    /// The timeline: age, avatar, who and what, and the raw action.
    fn detail_timeline(&self, task: &str, events: &[Event]) -> impl IntoElement {
        let t = &self.theme;
        let rows: Vec<AnyElement> = events
            .iter()
            .enumerate()
            .map(|(i, e)| {
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(10.0))
                    .text_size(px(12.5))
                    .child(
                        div()
                            .w(px(44.0))
                            .flex_none()
                            .text_color(hsla(t.c.fg2))
                            .child(e.age.clone()),
                    )
                    .child(self.agent_link(
                        format!("event-agent-{i}"),
                        &e.who,
                        Some(task),
                        self.agent_avatar(&e.who, 18.0),
                    ))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_row()
                            .gap(px(4.0))
                            .child(
                                div()
                                    .flex_none()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(hsla(t.c.fg))
                                    .child(e.who.clone()),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_color(hsla(t.c.fg2))
                                    .child(e.text.clone()),
                            ),
                    )
                    .child(
                        div()
                            .flex_none()
                            .font(t.fonts.mono.clone())
                            .text_size(px(11.0))
                            .text_color(hsla(t.c.fg3))
                            .child(e.action.clone()),
                    )
                    .into_any_element()
            })
            .collect();
        Card::new(t)
            .child(
                ctitle(t, path::HISTORY, "Timeline")
                    .child(dim(t, "activity and session status changes")),
            )
            .when(rows.is_empty(), |c| {
                c.child(empty(t, "Nothing has happened yet."))
            })
            .children(rows)
    }

    /// The right column.
    pub(super) fn detail_side(&self, m: &Model) -> impl IntoElement {
        let t = &self.theme;
        div()
            .id("detail-side")
            .track_scroll(self.parts.panel.handle())
            .w(px(SIDE))
            .flex_none()
            .h_full()
            .overflow_y_scroll()
            .border_l_1()
            .border_color(hsla(t.c.line))
            .bg(t.glass.pane(t.c.win))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(20.0))
                    .px(px(18.0))
                    .py(px(20.0))
                    .child(
                        div()
                            .text_size(px(11.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(hsla(t.c.fg3))
                            .child("Task details"),
                    )
                    .child(self.side_workspaces(&m.workspaces))
                    .child(self.side_people(&m.key, &m.people))
                    .child(self.side_deps(&m.deps))
                    .child(self.side_notes(&m.key, &m.notes))
                    .child(self.side_facts(&m.facts)),
            )
    }

    fn side_workspaces(&self, list: &[Workspace]) -> impl IntoElement {
        let t = &self.theme;
        let cards = list.iter().map(|w| {
            let c = self.ws_color_of(&w.code).unwrap_or(t.c.accent);
            div()
                .flex()
                .flex_row()
                .rounded(px(t.radii.window))
                .overflow_hidden()
                .bg(hsla(t.c.raised))
                .border_1()
                .border_color(hsla(t.c.line))
                .child(div().w(px(3.0)).flex_none().bg(hsla(c)))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(6.0))
                        .px(px(14.0))
                        .py(px(12.0))
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(8.0))
                                .child(
                                    div()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(w.name.clone()),
                                )
                                .child(wchip(self, &w.code))
                                .child(div().flex_1())
                                .child(status_pill(t, &w.status)),
                        )
                        .children(w.path.clone().map(|p| {
                            div()
                                .font(t.fonts.mono.clone())
                                .text_size(px(11.5))
                                .text_color(hsla(t.c.fg2))
                                .truncate()
                                .child(p)
                        }))
                        .child(para(w.meta.clone(), 12.0, t.c.fg2)),
                )
        });
        div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(ctitle(t, path::FOLDER_OPEN, "Workspaces"))
            .when(list.is_empty(), |d| d.child(empty(t, "No workspaces yet.")))
            .child(div().flex().flex_col().gap(px(10.0)).children(cards))
    }

    fn side_people(&self, task: &str, list: &[Person]) -> impl IntoElement {
        let t = &self.theme;
        let rows = list.iter().enumerate().map(|(i, p)| {
            let label = if p.is_handle {
                handle(self, &p.label)
            } else {
                div()
                    .text_size(px(12.0))
                    .font_weight(FontWeight::MEDIUM)
                    .truncate()
                    .child(p.label.clone())
                    .into_any_element()
            };
            let to = match &p.session {
                Some(id) => Ref::Session {
                    id: id.clone(),
                    handle: p.label.clone(),
                },
                None => Ref::Agent {
                    who: p.who.clone(),
                    task: Some(task.to_owned()),
                },
            };
            self.link(format!("person-{i}"), to)
                .flex()
                .flex_row()
                .items_center()
                .gap(px(9.0))
                .px(px(8.0))
                .py(px(6.0))
                .rounded(px(6.0))
                .child(self.agent_avatar(&p.who, 24.0))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(label)
                        .child(
                            div()
                                .text_size(px(11.5))
                                .text_color(hsla(t.c.fg2))
                                .truncate()
                                .child(p.note.clone()),
                        ),
                )
                .children(
                    p.status
                        .as_deref()
                        .map(|s| StatusBadge::new(t, s.to_owned())),
                )
        });
        div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(ctitle(t, path::AGENTS, "Agents and sessions"))
            .when(list.is_empty(), |d| {
                d.child(empty(t, "No agents assigned yet."))
            })
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .mx(px(-8.0))
                    .children(rows),
            )
    }

    fn side_notes(&self, task: &str, notes: &[Note]) -> impl IntoElement {
        let t = &self.theme;
        let cards = notes.iter().enumerate().map(|(i, n)| {
            let kind = match n.kind.as_str() {
                "Decision" => t.c.violet,
                "Feedback" => t.c.orange,
                _ => t.c.gray,
            };
            Card::new(t).child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .m(px(-4.0))
                    .text_size(px(12.5))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(8.0))
                            .child(self.agent_link(
                                format!("note-agent-{i}"),
                                &n.who,
                                Some(task),
                                self.agent_avatar(&n.who, 18.0),
                            ))
                            .child(div().font_weight(FontWeight::MEDIUM).child(n.who.clone()))
                            .child(pill(t, n.kind.clone(), kind))
                            .child(
                                div()
                                    .text_size(px(11.0))
                                    .text_color(hsla(t.c.fg3))
                                    .child(n.age.clone()),
                            )
                            .child(div().flex_1())
                            .when(n.pinned, |d| {
                                d.child(Icon::new(path::PIN, t.c.accent).size(14.0))
                            }),
                    )
                    .child(para(n.body.clone(), 12.5, t.c.fg)),
            )
        });
        div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(ctitle(t, path::DOC, "Notes").child(dim(t, "pinned ones go into every recap")))
            .when(notes.is_empty(), |d| d.child(empty(t, "No notes yet.")))
            .children(cards)
    }
}

fn blocked(t: &Theme, why: &str) -> impl IntoElement {
    let mut edge = hsla(t.c.orange);
    edge.a = 0.45;
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(9.0))
        .px(px(12.0))
        .py(px(9.0))
        .rounded(px(9.0))
        .bg(wash(t.c.orange, 0.13))
        .border_1()
        .border_color(edge)
        .text_size(px(12.5))
        .text_color(hsla(t.c.fg))
        .child(Icon::new(path::ALERT, t.c.orange).size(14.0))
        .child(
            div()
                .flex_1()
                .whitespace_normal()
                .child(format!("Blocked: {why}")),
        )
}

fn goal_card(t: &Arc<Theme>, m: &Model) -> impl IntoElement {
    Card::new(t)
        .grow()
        .child(ctitle(t, path::GOAL, "Goal"))
        .child(match &m.goal {
            Some(g) => para(g.clone(), 13.0, t.c.fg).into_any_element(),
            None => empty(t, "No goal written yet.").into_any_element(),
        })
        .children(m.description.clone().map(|d| para(d, 12.0, t.c.fg2)))
}

fn scope_card(t: &Arc<Theme>, m: &Model) -> impl IntoElement {
    Card::new(t)
        .grow()
        .child(ctitle(t, path::SCOPE, "Scope"))
        .child(match &m.scope {
            Some(s) => para(s.clone(), 13.0, t.c.fg).into_any_element(),
            None => empty(t, "No scope written yet.").into_any_element(),
        })
}

fn criteria_card(t: &Arc<Theme>, c: &Checklist) -> impl IntoElement {
    let tally = (!c.ticks.is_empty()).then(|| {
        let col = if c.all_met() { t.c.green } else { t.c.gray };
        div().ml_auto().child(pill(t, c.tally(), col))
    });
    let rows = c.ticks.iter().map(|tick| {
        let mark = if tick.met {
            div()
                .bg(wash(t.c.green, 0.18))
                .child(Icon::new(path::CHECK, t.c.green).size(11.0))
        } else {
            div().border_1().border_color(hsla(t.c.line2))
        };
        div()
            .flex()
            .flex_row()
            .items_start()
            .gap(px(10.0))
            .child(
                mark.size(px(18.0))
                    .flex_none()
                    .mt(px(1.0))
                    .rounded(px(5.0))
                    .flex()
                    .items_center()
                    .justify_center(),
            )
            .child(para(tick.text.clone(), 13.0, t.c.fg).into_any_element())
    });
    Card::new(t)
        .child(ctitle(t, path::CRITERIA, "Acceptance criteria").children(tally))
        .when(c.ticks.is_empty(), |d| {
            d.child(empty(t, "No acceptance criteria yet."))
        })
        .child(div().flex().flex_col().gap(px(8.0)).children(rows))
}

/// Check runs: one card per iteration, two to a row, newest first.
fn checks(t: &Arc<Theme>, its: &[Iteration]) -> impl IntoElement {
    let cards: Vec<AnyElement> = its.iter().map(|i| iteration_card(t, i)).collect();
    let mut rows: Vec<AnyElement> = Vec::new();
    let mut cards = cards.into_iter();
    while let Some(left) = cards.next() {
        let right = cards.next().unwrap_or_else(|| div().into_any_element());
        rows.push(pair(left, right).into_any_element());
    }
    div()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(ctitle(t, path::SHIELD, "Check runs").px(px(4.0)))
        .when(rows.is_empty(), |d| {
            d.child(Card::new(t).child(empty(t, "No check runs yet.")))
        })
        .child(div().flex().flex_col().gap(px(12.0)).children(rows))
}

fn iteration_card(t: &Arc<Theme>, i: &Iteration) -> AnyElement {
    let runs = i.runs.iter().map(|r| {
        let col = t.status_color(&r.status);
        div()
            .flex()
            .flex_row()
            .items_start()
            .gap(px(10.0))
            .py(px(6.0))
            .border_t_1()
            .border_color(hsla(t.c.line))
            .child(
                div()
                    .mt(px(6.0))
                    .size(px(6.0))
                    .flex_none()
                    .rounded_full()
                    .bg(hsla(col)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .gap(px(4.0))
                            .child(div().font_weight(FontWeight::MEDIUM).child(r.kind.clone()))
                            .child(
                                div()
                                    .text_color(hsla(t.c.fg2))
                                    .child(format!("· {}", r.age)),
                            ),
                    )
                    .when(!r.summary.is_empty(), |d| {
                        d.child(para(r.summary.clone(), 12.0, t.c.fg2))
                    })
                    .children(r.details.clone().map(|x| para(x, 12.0, t.c.fg3))),
            )
            .child(status_pill(t, &r.status))
    });
    Card::new(t)
        .grow()
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(format!("Iteration {}", i.n)),
                )
                .child(pill(t, i.label.clone(), t.status_color(i.status))),
        )
        .child(div().flex().flex_col().text_size(px(12.5)).children(runs))
        .into_any_element()
}

fn done_card(t: &Arc<Theme>, c: &Checklist) -> impl IntoElement {
    let rows = c.ticks.iter().map(|tick| {
        let (mark, col) = if tick.met {
            ("✓", t.c.fg)
        } else {
            ("○", t.c.fg2)
        };
        div()
            .flex()
            .flex_row()
            .gap(px(6.0))
            .text_color(hsla(col))
            .child(
                div()
                    .flex_none()
                    .text_color(hsla(if tick.met { t.c.green } else { t.c.fg3 }))
                    .child(mark),
            )
            .child(div().flex_1().whitespace_normal().child(tick.text.clone()))
    });
    Card::new(t)
        .grow()
        .child(ctitle(t, path::FLAG, "Definition of done"))
        .when(c.ticks.is_empty(), |d| {
            d.child(empty(t, "No definition of done yet."))
        })
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(5.0))
                .text_size(px(12.5))
                .children(rows),
        )
}

fn risks_card(t: &Arc<Theme>, m: &Model) -> impl IntoElement {
    Card::new(t)
        .grow()
        .child(ctitle(t, path::RISK, "Risks"))
        .child(match &m.risks {
            Some(r) => para(r.clone(), 12.5, t.c.fg).into_any_element(),
            None => empty(t, "No risks written yet.").into_any_element(),
        })
}

fn approvals_card(t: &Arc<Theme>, list: &[Line]) -> impl IntoElement {
    let rows = list.iter().map(|l| {
        div()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .py(px(6.0))
            .border_t_1()
            .border_color(hsla(t.c.line))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .children(l.status.clone().map(|s| StatusBadge::new(t, s)))
                    .child(div().text_color(hsla(t.c.fg)).child(l.text.clone()))
                    .child(
                        div()
                            .text_size(px(12.0))
                            .text_color(hsla(t.c.fg3))
                            .child(l.meta.clone()),
                    ),
            )
            .children(l.body.clone().map(|b| para(b, 12.0, t.c.fg2)))
    });
    Card::new(t)
        .child(ctitle(t, path::INBOX, "Approvals"))
        .when(list.is_empty(), |d| {
            d.child(empty(t, "No approvals asked."))
        })
        .child(div().flex().flex_col().text_size(px(12.5)).children(rows))
}

impl TakoApp {
    /// The tasks this one depends on or blocks; each opens its detail.
    fn side_deps(&self, deps: &[Dep]) -> impl IntoElement {
        let t = &self.theme;
        let rows = deps.iter().map(|d| {
            self.link(format!("dep-{}-{}", d.rel, d.key), Ref::Task(d.key.clone()))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .px(px(2.0))
                .py(px(4.0))
                .text_size(px(12.0))
                .child(
                    div()
                        .w(px(68.0))
                        .flex_none()
                        .text_color(hsla(t.c.fg2))
                        .child(d.rel),
                )
                .child(
                    div()
                        .flex_none()
                        .font(t.fonts.mono.clone())
                        .font_weight(FontWeight::MEDIUM)
                        .child(d.key.clone()),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(hsla(t.c.fg2))
                        .child(d.title.clone()),
                )
                .child(status_pill(t, &d.status))
        });
        div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(ctitle(t, path::LINK, "Depends on"))
            .when(deps.is_empty(), |d| {
                d.child(empty(t, "No task dependencies."))
            })
            .child(div().flex().flex_col().gap(px(4.0)).children(rows))
    }

    /// What the header leaves out, as label and value pairs.
    fn side_facts(&self, facts: &[(&'static str, String)]) -> impl IntoElement {
        let t = &self.theme;
        let rows = facts.iter().map(|(label, value)| {
            div()
                .flex()
                .flex_row()
                .gap(px(8.0))
                .text_size(px(12.0))
                .child(
                    div()
                        .w(px(96.0))
                        .flex_none()
                        .text_color(hsla(t.c.fg3))
                        .child(*label),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .text_color(hsla(t.c.fg2))
                        .child(if *label == "Parent" {
                            self.link("detail-parent", Ref::Task(value.clone()))
                                .child(value.clone())
                                .into_any_element()
                        } else {
                            div().child(value.clone()).into_any_element()
                        }),
                )
        });
        div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(ctitle(t, path::INFO, "Details"))
            .child(div().flex().flex_col().gap(px(4.0)).children(rows))
    }
}
