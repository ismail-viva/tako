//! A row of Activity: when, an icon on the line that joins the rows, and what happened in a
//! sentence, each kind in its own way (a message as a bubble, tool calls as chips, a stage on the
//! strip of its workflow). Its details open under it.

use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, ClickEvent, Context, Div, FontWeight, HighlightStyle, InteractiveElement as _,
    IntoElement, Rgba, SharedString, StatefulInteractiveElement as _, Styled as _, StyledText, div,
    px,
};
use jiff::tz::TimeZone;

use super::model::{self, Actor, Outcome, Target};
use super::story::{Row, RowId, Stage, Step};
use crate::app::TakoApp;
use crate::components::badge::StatusBadge;
use crate::components::button::{Button, ButtonKind};
use crate::components::icon::{Icon, path};
use crate::components::{hsla, wash};
use crate::selection::SelectText as _;
use crate::shell::nav::Destination;
use crate::theme::Theme;

/// Lines of a message, a reason or a sentence shown before its details are open.
const LINES: usize = 3;

/// Where a row stands and how it shows.
#[derive(Debug, Clone, Copy)]
pub(super) struct Place {
    /// The first under its heading.
    pub(super) first: bool,
    /// The last before the next.
    pub(super) last: bool,
    /// The keys act on it.
    pub(super) selected: bool,
    /// Its details show.
    pub(super) open: bool,
    /// On a small window.
    pub(super) small: bool,
}

/// The heading over a stretch of time.
pub(super) fn heading(t: &Theme, label: &'static str) -> AnyElement {
    div()
        .pt(px(18.0))
        .pb(px(6.0))
        .text_size(px(11.5))
        .line_height(px(16.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(hsla(t.c.fg3))
        .child(label)
        .into_any_element()
}

fn color(t: &Theme, o: Outcome) -> Rgba {
    t.status_color(o.status())
}

/// A row's part of an element's id.
fn key(id: &RowId) -> String {
    match id {
        RowId::Event(seq) => format!("e{seq}"),
        RowId::Message(m) => format!("m{m}"),
        RowId::Tools(s, slot) => format!("t{s}-{slot}"),
    }
}

impl TakoApp {
    /// The row `r`, with its details when they are open.
    pub(super) fn activity_event(
        &self,
        r: &Row,
        place: Place,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = &self.theme;
        let c = &t.c;
        let key = key(&r.id);
        let tone = r.outcome.map(|o| color(t, o));
        let time = model::when(self.activity.now(), r.at, &TimeZone::system());
        // What failed or waits for you stands out as a card of its colour.
        let alert = tone.filter(|_| matches!(r.outcome, Some(Outcome::Failed | Outcome::Needs)));
        let rail = |on: bool| div().w(px(1.0)).when(on, |d| d.bg(hsla(c.line2)));
        let disc = div()
            .flex_none()
            .size(px(28.0))
            .flex()
            .items_center()
            .justify_center()
            .map(|d| {
                if r.kind == "tool" {
                    d.rounded(px(7.0))
                } else {
                    d.rounded_full()
                }
            })
            .bg(tone.map_or_else(|| hsla(c.raised2), |x| wash(x, 0.16)))
            .child(Icon::new(r.icon, tone.unwrap_or(c.fg2)).size(15.0));
        let id = r.id.clone();
        let top = div()
            .id(SharedString::from(format!("activity-row-{key}")))
            .debug_selector({
                let key = key.clone();
                move || format!("activity-row-{key}")
            })
            .flex()
            .cursor_pointer()
            .map(|d| {
                if place.small {
                    d.flex_col()
                } else {
                    d.flex_row().gap(px(10.0))
                }
            })
            .on_click(cx.listener(move |app, e: &ClickEvent, _, cx| {
                app.activity.selected = Some(id.clone());
                if e.click_count() > 1 {
                    app.activity_open(cx);
                } else {
                    app.activity.fold(&id);
                }
                cx.notify();
            }))
            .child(self.activity_said(r, place, &key))
            .child(self.activity_meta(r, place, &time, &key, cx));
        let id = r.id.clone();
        let body = div()
            .id(SharedString::from(format!("activity-body-{key}")))
            .flex_1()
            .min_w_0()
            .my(px(2.0))
            .rounded(px(8.0))
            .border_1()
            .map(|d| match alert {
                Some(x) => d.bg(wash(x, 0.07)).border_color(wash(x, 0.4)),
                None if place.open => d.bg(hsla(c.raised)).border_color(hsla(c.line2)),
                None if place.selected => d.bg(hsla(c.sel)).border_color(gpui::transparent_black()),
                None => d
                    .border_color(gpui::transparent_black())
                    .hover(|s| s.bg(hsla(c.hover))),
            })
            .when(place.selected, |d| d.border_color(hsla(c.accent_ring)))
            .child(top)
            .when(place.open, |d| {
                d.on_click(cx.listener(move |app, _, _, cx| {
                    app.activity.selected = Some(id.clone());
                    cx.notify();
                }))
                .child(self.activity_details(r, &key, cx))
            });
        div()
            .flex()
            .flex_row()
            .gap(px(10.0))
            .when(!place.small, |d| {
                d.child(
                    div()
                        .w(px(42.0))
                        .flex_none()
                        .pt(px(13.0))
                        .text_right()
                        .text_size(px(11.5))
                        .line_height(px(20.0))
                        .text_color(hsla(c.fg3))
                        .child(time),
                )
            })
            .child(
                div()
                    .w(px(28.0))
                    .flex_none()
                    .flex()
                    .flex_col()
                    .items_center()
                    .child(rail(!place.first).h(px(8.0)).flex_none())
                    .child(disc)
                    .child(rail(!place.last).flex_1()),
            )
            .child(body)
            .into_any_element()
    }

    /// The sentence and what shows of it at a glance.
    fn activity_said(&self, r: &Row, place: Place, key: &str) -> Div {
        let t = &self.theme;
        let c = &t.c;
        let tone = r.outcome.map(|o| color(t, o));
        let avatar = match r.actor {
            Actor::Agent => self.agent_link(
                format!("activity-agent-{key}"),
                &r.who,
                r.task.as_deref(),
                self.agent_avatar(&r.who, 20.0),
            ),
            Actor::You => face(t, path::PERSON),
            Actor::Tako => Icon::new(path::TAKO, c.fg).size(20.0).into_any_element(),
        };
        let bold = HighlightStyle {
            font_weight: Some(FontWeight::SEMIBOLD),
            color: Some(hsla(c.fg)),
            ..HighlightStyle::default()
        };
        let sentence = StyledText::new(r.sentence()).with_highlights([(0..r.who.len(), bold)]);
        let quiet = r.kind == "setting";
        let clamp = !place.open;
        let moved = r.moved.as_ref().map(|(from, to)| {
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(6.0))
                .text_size(px(12.0))
                .when(!from.is_empty(), |d| {
                    d.child(div().text_color(hsla(c.fg3)).child(from.clone()))
                })
                .child(Icon::new(path::ARROW_RIGHT, c.fg3).size(13.0))
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(hsla(tone.unwrap_or(c.fg)))
                        .child(to.clone()),
                )
        });
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .pl(px(11.0))
            .py(px(9.0))
            .when(place.small, |d| d.pr(px(11.0)).pb(px(0.0)))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_start()
                    .gap(px(7.0))
                    .line_height(px(20.0))
                    .child(
                        // An agent's ring reaches past its picture: one box for every face.
                        div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .justify_center()
                            .w(px(24.0))
                            .h(px(20.0))
                            .child(avatar),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_row()
                            .flex_wrap()
                            .gap_x(px(8.0))
                            .child(
                                div()
                                    .min_w_0()
                                    .max_w_full()
                                    .text_color(hsla(if quiet { c.fg3 } else { c.fg }))
                                    .when(clamp, |d| d.line_clamp(LINES))
                                    .child(sentence),
                            )
                            .children(moved),
                    ),
            )
            .children(r.quote.as_ref().map(|q| {
                div().flex().child(
                    div()
                        .min_w_0()
                        .max_w(px(760.0))
                        .px(px(12.0))
                        .py(px(8.0))
                        .rounded(px(12.0))
                        .rounded_tl(px(3.0))
                        .bg(hsla(c.accent_soft))
                        .line_height(px(19.0))
                        .child(
                            div()
                                .min_w_0()
                                .when(clamp, |d| d.line_clamp(LINES))
                                .child(q.clone()),
                        ),
                )
            }))
            .when(r.chips.len() > 1, |d| {
                d.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(px(6.0))
                        .children(r.chips.iter().map(|(glyph, text)| {
                            div()
                                .flex()
                                .flex_none()
                                .items_center()
                                .gap(px(6.0))
                                .px(px(8.0))
                                .py(px(2.0))
                                .rounded(px(5.0))
                                .border_1()
                                .border_color(hsla(c.line2))
                                .bg(hsla(c.term))
                                .font(t.fonts.mono.clone())
                                .text_size(px(11.5))
                                .line_height(px(17.0))
                                .text_color(hsla(c.fg2))
                                .child(Icon::new(*glyph, c.fg3).size(12.0))
                                .child(text.clone())
                        })),
                )
            })
            .when(!r.stages.is_empty(), |d| d.child(strip(t, &r.stages)))
            .children(r.reason.as_ref().map(|x| {
                div()
                    .line_height(px(18.0))
                    .text_color(hsla(c.fg2))
                    .when(clamp, |d| d.line_clamp(LINES))
                    .child(x.clone())
            }))
    }

    /// What stands at the end of the row: what you can do, how it came out and the task.
    fn activity_meta(
        &self,
        r: &Row,
        place: Place,
        time: &str,
        key: &str,
        cx: &mut Context<Self>,
    ) -> Div {
        let t = &self.theme;
        let c = &t.c;
        let status = r.outcome.map_or("", Outcome::status);
        let waits = r.outcome == Some(Outcome::Needs);
        let target = r.target.clone();
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.0))
            .map(|d| {
                if place.small {
                    d.flex_wrap().px(px(11.0)).pt(px(6.0)).pb(px(9.0))
                } else {
                    d.h(px(20.0)).mt(px(9.0)).pr(px(8.0))
                }
            })
            .when(place.small, |d| {
                d.child(
                    div()
                        .text_size(px(11.5))
                        .text_color(hsla(c.fg3))
                        .child(time.to_owned()),
                )
            })
            .when(waits, |d| {
                d.child(
                    div()
                        .id(SharedString::from(format!("activity-decide-{key}")))
                        .debug_selector(|| "activity-decide".into())
                        .flex()
                        .items_center()
                        .h(px(24.0))
                        .px(px(10.0))
                        .rounded(px(6.0))
                        .border_1()
                        .border_color(hsla(c.orange))
                        .hover(|s| s.bg(wash(c.orange, 0.14)))
                        .cursor_pointer()
                        .text_size(px(12.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(hsla(c.orange))
                        .on_click(cx.listener(move |app, _, _, cx| {
                            cx.stop_propagation();
                            app.activity_goto(target.clone(), cx);
                        }))
                        .child("Decide"),
                )
            })
            .children(
                r.pill
                    .as_ref()
                    .map(|p| StatusBadge::new(t, status).label(p.clone())),
            )
            .child(
                div()
                    .when(!place.small, |d| d.w(px(66.0)).truncate())
                    .font(t.fonts.mono.clone())
                    .text_size(px(11.5))
                    .text_color(hsla(c.fg2))
                    .children(r.task.clone()),
            )
            .when(place.small, |d| d.child(div().flex_1()))
            .child(
                Icon::new(
                    if place.open {
                        path::DOWN
                    } else {
                        path::FORWARD
                    },
                    c.fg3,
                )
                .size(15.0),
            )
    }

    /// What is behind the row: the answers, each step, the output and the technical facts.
    fn activity_details(&self, r: &Row, key: &str, cx: &mut Context<Self>) -> Div {
        let t = &self.theme;
        let c = &t.c;
        let opens = match &r.target {
            Target::Task(_) => Some("Open task"),
            Target::Session { .. } => Some("Open session"),
            Target::Approval(_) => Some("Open Needs you"),
            Target::Screen(Destination::Agents) => Some("Open Agents"),
            Target::Screen(Destination::Projects) => Some("Open Projects"),
            Target::Screen(_) => Some("Open Settings"),
            Target::Nothing => None,
        };
        let (target, id) = (r.target.clone(), r.id.clone());
        let facts = r.facts.iter().map(|(k, v)| {
            div()
                .flex()
                .flex_none()
                .max_w_full()
                .gap(px(5.0))
                .child(*k)
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .font(t.fonts.mono.clone())
                        .text_color(hsla(c.fg2))
                        .child(v.clone()),
                )
        });
        div()
            .mx(px(11.0))
            .mb(px(11.0))
            .pt(px(11.0))
            .border_t_1()
            .border_color(hsla(c.line))
            .flex()
            .flex_col()
            .gap(px(10.0))
            .when(r.outcome == Some(Outcome::Needs), |d| {
                d.child(choices(t, &r.options))
            })
            .when(!r.steps.is_empty(), |d| {
                d.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(5.0))
                        .children(r.steps.iter().map(|s| step(t, s))),
                )
            })
            .children(r.raw.as_ref().map(|raw| {
                div()
                    .px(px(12.0))
                    .py(px(10.0))
                    .rounded(px(7.0))
                    .border_1()
                    .border_color(hsla(c.line))
                    .bg(hsla(c.term))
                    .font(t.fonts.mono.clone())
                    .text_size(px(12.0))
                    .line_height(px(18.0))
                    .text_color(hsla(c.fg2))
                    .child(raw.clone())
            }))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_x(px(18.0))
                    .gap_y(px(6.0))
                    .text_size(px(11.5))
                    .text_color(hsla(c.fg3))
                    .children(facts)
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .ml_auto()
                            .gap(px(8.0))
                            .children(opens.map(|label| {
                                Button::new(
                                    t,
                                    SharedString::from(format!("activity-open-{key}")),
                                    label,
                                )
                                .kind(ButtonKind::Secondary)
                                .shortcut("⏎")
                                .on_click(cx.listener(
                                    move |app, _, _, cx| app.activity_goto(target.clone(), cx),
                                ))
                            }))
                            .child(
                                Button::new(
                                    t,
                                    SharedString::from(format!("activity-copy-{key}")),
                                    "Copy details",
                                )
                                .kind(ButtonKind::Secondary)
                                .shortcut(self.keys_of("activity.copy@activity"))
                                .on_click(
                                    cx.listener(move |app, _, _, cx| app.activity_copy(&id, cx)),
                                ),
                            ),
                    ),
            )
    }
}

/// You and Tako, who have no avatar of their own.
fn face(t: &Theme, glyph: crate::components::icon::Glyph) -> AnyElement {
    div()
        .size(px(20.0))
        .flex_none()
        .rounded_full()
        .flex()
        .items_center()
        .justify_center()
        .bg(hsla(t.c.raised2))
        .child(Icon::new(glyph, t.c.fg2).size(12.0))
        .into_any_element()
}

/// The workflow's stages with the one the row is about filled in.
fn strip(t: &Arc<Theme>, stages: &[Stage]) -> Div {
    let c = &t.c;
    let last = stages.len().saturating_sub(1);
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(6.0))
        .children(stages.iter().enumerate().map(|(i, s)| {
            let ink = s.outcome.map_or(c.fg3, |o| color(t, o));
            let glyph = match s.outcome {
                Some(Outcome::Done) => path::CHECK,
                Some(Outcome::Running) => path::PLAY,
                Some(Outcome::Needs) => path::QUESTION,
                Some(Outcome::Failed | Outcome::Interrupted) => path::CLOSE,
                None => path::DOT,
            };
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(6.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(5.0))
                        .h(px(22.0))
                        .pl(px(7.0))
                        .pr(px(9.0))
                        .rounded(px(11.0))
                        .border_1()
                        .map(|d| {
                            if s.here {
                                d.border_color(wash(ink, 0.45)).bg(wash(ink, 0.14))
                            } else {
                                d.border_color(hsla(c.line2))
                            }
                        })
                        .text_size(px(11.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(hsla(ink))
                        .child(Icon::new(glyph, ink).size(12.0))
                        .child(s.name.clone()),
                )
                .when(i < last, |d| {
                    d.child(div().w(px(10.0)).h(px(1.0)).bg(hsla(c.line2)))
                })
        }))
}

/// The answers Needs you offers, and where to give one.
fn choices(t: &Arc<Theme>, options: &[String]) -> Div {
    let c = &t.c;
    div()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .when(!options.is_empty(), |d| {
            d.child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(6.0))
                    .children(options.iter().enumerate().map(|(i, o)| {
                        div()
                            .flex()
                            .max_w_full()
                            .items_center()
                            .gap(px(7.0))
                            .min_h(px(26.0))
                            .py(px(3.0))
                            .pl(px(6.0))
                            .pr(px(10.0))
                            .rounded(px(6.0))
                            .border_1()
                            .border_color(hsla(c.line2))
                            .bg(hsla(c.raised))
                            .text_size(px(12.0))
                            .child(crate::components::badge::Kbd::new(t, (i + 1).to_string()))
                            .child(div().min_w_0().child(o.clone()))
                    })),
            )
        })
        .child(
            div()
                .text_size(px(12.0))
                .text_color(hsla(c.fg3))
                .child("You pick and send the answer on Needs you."),
        )
}

fn step(t: &Arc<Theme>, s: &Step) -> Div {
    let c = &t.c;
    let ink = s.tone.map_or(c.fg3, |o| color(t, o));
    div()
        .flex()
        .items_start()
        .gap(px(8.0))
        .line_height(px(18.0))
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .h(px(18.0))
                .child(Icon::new(s.icon, ink).size(14.0)),
        )
        .child(
            div()
                .min_w_0()
                .font(t.fonts.mono.clone())
                .text_size(px(12.0))
                .child(s.text.clone()),
        )
        .child(
            div()
                .flex_none()
                .text_size(px(11.5))
                .text_color(hsla(c.fg3))
                .child(s.note.clone()),
        )
}
