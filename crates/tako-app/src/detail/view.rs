//! Draws the task page's header with what waits for you, its Overview tab, the task's activity
//! and its own details in the right panel.

use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, Div, FontWeight, InteractiveElement as _, IntoElement, Rgba, SharedString,
    StatefulInteractiveElement as _, Styled as _, div, px,
};

use super::act::LEVELS;
use super::blocks::{TEXT, checks, decision, result, ticks};
use super::model::{
    Checklist, Dep, Event, Iteration, Kind, Line as Row, Model, Need, Note, Person, Workspace,
};
use super::runs::Tab;
use super::stage::Check;
use crate::app::TakoApp;
use crate::components::badge::{Kbd, StatusBadge, status_label};
use crate::components::button::{Button, ButtonKind};
use crate::components::icon::{Glyph, Icon, path};
use crate::components::look::handle;
use crate::components::segmented::Segmented;
use crate::components::tooltip::Tooltip;
use crate::components::{hsla, wash};
use crate::flow::view::color;
use crate::live::Line;
use crate::needs::model::Act;
use crate::prose::{boxed, line, mono, prose};
use crate::refs::Ref;
use crate::selection::SelectText as _;
use crate::theme::Theme;

/// The widest a column of text reads well.
const COLUMN: f32 = 860.0;
/// Around the page's content.
pub(super) const PAD: f32 = 24.0;

/// Dim words after a heading (`5 · all done`).
pub(super) fn dim(t: &Theme, text: impl Into<SharedString>) -> Div {
    div()
        .text_size(px(t.sizes.small))
        .font_weight(FontWeight::NORMAL)
        .text_color(hsla(t.c.fg3))
        .child(text.into())
}

/// A pill with no dot, in `col`.
pub(super) fn pill(t: &Theme, text: impl Into<SharedString>, col: Rgba) -> Div {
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
}

/// The profile a click on the profile pill sets: from the project's (`None`) through Economy,
/// Balanced and Performance, and back to the project's.
pub(super) fn next_profile(own: Option<&str>) -> Option<&'static str> {
    match own {
        None => Some("economy"),
        Some("economy") => Some("balanced"),
        Some("balanced") => Some("performance"),
        Some(_) => None,
    }
}

/// A status as a plain pill in its colour.
fn status_pill(t: &Theme, status: &str) -> AnyElement {
    pill(t, status_label(status), color(t, status)).into_any_element()
}

/// What a section says while it has nothing.
fn empty(t: &Theme, text: &'static str) -> Div {
    div()
        .text_size(px(12.5))
        .text_color(hsla(t.c.fg3))
        .child(text)
}

/// A part of the page: its heading, `right` at the end of it, then its content.
fn section(t: &Theme, title: &'static str, right: Option<AnyElement>) -> Div {
    div().flex().flex_col().gap(px(9.0)).min_w_0().child(
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .min_h(px(22.0))
            .text_size(px(13.0))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(hsla(t.c.fg))
            .child(title)
            .when_some(right, |d, r| d.child(div().flex_1()).child(r)),
    )
}

/// A part of the right panel, with a quieter heading.
fn part(t: &Theme, title: &'static str) -> Div {
    div().flex().flex_col().gap(px(8.0)).child(
        div()
            .text_size(px(t.sizes.small))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(hsla(t.c.fg2))
            .child(title),
    )
}

/// Two parts beside each other when there is room, one under the other otherwise.
fn pair(left: Div, right: Div) -> Div {
    let half = |d: Div| d.flex_1().flex_basis(px(280.0)).min_w(px(280.0));
    div()
        .flex()
        .flex_row()
        .flex_wrap()
        .gap_x(px(28.0))
        .gap_y(px(22.0))
        .child(half(left))
        .child(half(right))
}

/// A paragraph that wraps.
fn para(text: String, size: f32, col: Rgba) -> Div {
    div()
        .text_size(px(size))
        .text_color(hsla(col))
        .whitespace_normal()
        .child(text)
}

/// `#RRGGBB` as a colour, else grey.
fn tint(t: &Theme, hex: &str) -> Rgba {
    Rgba::try_from(hex).map_or(t.c.gray, |c| t.readable(c))
}

/// A workspace's short code as the design's `.wchip`, in its colour.
pub(super) fn wchip(app: &TakoApp, code: &str) -> AnyElement {
    let t = &app.theme;
    let c = app.ws_color_of(code).map_or(t.c.fg2, |c| t.readable(c));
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
    /// The header: key, pills and actions, the title, who and where, what needs you, the tabs.
    pub(super) fn detail_header(&self, m: &Model, tab: Tab, cx: &mut Context<Self>) -> Div {
        let t = Arc::clone(&self.theme);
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
            .child(StatusBadge::new(&t, m.place.state()).label(m.place.label()))
            .child(pill(
                &t,
                format!("P{}", m.priority),
                t.priority_color(m.priority),
            ))
            .children(
                m.kind
                    .as_ref()
                    .map(|(name, hex)| pill(&t, name.clone(), tint(&t, hex))),
            )
            .children(
                (m.iteration > 1).then(|| pill(&t, format!("Iteration {}", m.iteration), t.c.gray)),
            )
            .child(self.level_pill(m, cx))
            .children((!m.profile.is_empty()).then(|| {
                // The profile the next run starts on; a click moves it on: the project's,
                // then Economy, Balanced and Performance set on this task.
                let label = status_label(&m.profile);
                let next = next_profile(m.profile_own.then_some(m.profile.as_str()));
                let id = m.key.clone();
                pill(
                    &t,
                    if m.profile_own {
                        format!("{label} profile")
                    } else {
                        format!("{label} profile · project's")
                    },
                    crate::components::badge::profile_color(&t, &m.profile),
                )
                .id("detail-profile")
                .cursor_pointer()
                .on_click(cx.listener(move |app, _, _, cx| {
                    app.wf_send(
                        crate::connection::Request::Configure(
                            tako_proto::setup::TaskConfigureParams {
                                id: id.clone(),
                                field: "profile".into(),
                                workspace: None,
                                value: serde_json::json!(next),
                            },
                        ),
                        cx,
                    );
                }))
            }))
            .child(div().flex_1())
            .child(self.detail_buttons(m, cx));
        // Who does what now says more than who leads it.
        let now = self.page_line();
        let (who, words) = match (&now, &m.lead) {
            (Some(l), _) if l.doing.is_empty() => (
                Some(l.agent.clone()),
                format!("{} is at {}", l.agent, l.at()),
            ),
            (Some(l), _) => (Some(l.agent.clone()), format!("{}: {}", l.agent, l.doing)),
            (None, Some(who)) => (Some(who.clone()), format!("{who} leads")),
            (None, None) if m.branch.is_empty() => (None, "No lead yet".to_owned()),
            (None, None)
                if matches!(
                    m.place,
                    crate::live::Place::Done | crate::live::Place::Archived
                ) =>
            {
                (None, String::new())
            }
            // It has run, and nobody works on it now.
            (None, None) => (None, "No agent on it now".to_owned()),
        };
        let said = words.clone();
        let lead = div()
            .flex()
            .flex_row()
            .items_center()
            .min_w_0()
            .gap(px(6.0))
            .when_some(who.as_deref(), |d, who| {
                d.child(self.agent_avatar(who, 18.0))
            })
            .child(div().min_w_0().truncate().child(words));
        let lead = match who.as_deref() {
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
            .when(!said.is_empty(), |d| d.child(lead))
            .when(!m.branch.is_empty(), |d| {
                d.child(
                    div()
                        .font(t.fonts.mono.clone())
                        .text_size(px(t.sizes.small))
                        .child(m.branch.clone()),
                )
            })
            .children(m.meta.iter().map(|s| div().child(s.clone())));
        let need = m.need.as_ref().map(|n| self.need_view(n, cx));
        let tabs = Tab::ALL.iter().enumerate().map(|(i, x)| {
            let (x, on) = (*x, *x == tab);
            div()
                .id(("detail-tab", i))
                .debug_selector(move || format!("detail-tab-{i}"))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(7.0))
                .h(px(36.0))
                .border_b_2()
                .border_color(if on {
                    hsla(t.c.accent_fg)
                } else {
                    gpui::transparent_black()
                })
                .text_size(px(13.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(hsla(if on { t.c.fg } else { t.c.fg2 }))
                .cursor_pointer()
                .hover(|s| s.text_color(hsla(t.c.fg)))
                .on_click(cx.listener(move |app, _, _, cx| app.detail_tab(x, cx)))
                .child(x.label())
                .child(Kbd::new(&t, (i + 1).to_string()))
        });
        div()
            .flex()
            .flex_none()
            .flex_col()
            .gap(px(7.0))
            .px(px(PAD))
            .pt(px(16.0))
            .border_b_1()
            .border_color(hsla(t.c.line))
            .child(pills)
            .child(
                div()
                    .text_size(px(21.0))
                    .line_height(px(28.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(hsla(t.c.fg))
                    .whitespace_normal()
                    .child(m.title.clone()),
            )
            .child(meta)
            .children(need)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap(px(20.0))
                    .mt(px(3.0))
                    .children(tabs),
            )
    }

    fn detail_buttons(&self, m: &Model, cx: &mut Context<Self>) -> Div {
        let t = &self.theme;
        let hint = |id: &str| self.key_hint(id);
        let button = |id: &'static str, label: &'static str, icon: Glyph| {
            Button::new(t, id, label)
                .kind(ButtonKind::Secondary)
                .icon(icon)
        };
        div()
            .flex()
            .flex_row()
            .flex_none()
            .gap(px(6.0))
            .when(crate::rewrite::can_rewrite(&m.status), |d| {
                d.child(
                    button("detail-rewrite", "Rewrite", path::SPARKLES)
                        .shortcut(self.keys_of("task.rewrite@task"))
                        .on_click(cx.listener(|app, _, _, cx| app.rewrite_open(cx))),
                )
            })
            .child(
                button("detail-attach", "Attach", path::ATTACH)
                    .when_some(hint("session.attach@task"), Button::shortcut)
                    .on_click(cx.listener(|app, _, _, cx| app.attach_key(cx))),
            )
            .child(
                button("detail-watch", "Watch", path::WATCH)
                    .when_some(hint("session.watch@task"), Button::shortcut)
                    .on_click(cx.listener(|app, _, _, cx| app.watch_key(cx))),
            )
            .child(
                button("detail-terminal", "Terminal", path::SESSIONS)
                    .when_some(hint("session.shell@task"), Button::shortcut)
                    .on_click(cx.listener(|app, _, _, cx| app.terminal_key_task(cx))),
            )
            .when(!matches!(m.status.as_str(), "done" | "archived"), |d| {
                d.child(
                    Button::new(t, "detail-cancel", "Cancel task")
                        .kind(ButtonKind::Danger)
                        .when_some(hint("task.cancel@task"), Button::shortcut)
                        .on_click(cx.listener(|app, _, _, cx| app.task_cancel(cx))),
                )
            })
    }

    /// The line of the task that has an agent at work, as the board has it.
    fn page_line(&self) -> Option<Line> {
        let id = &self.detail.as_ref()?.task;
        let tasks = &self.store.board.as_ref()?.tasks;
        let t = tasks.iter().find(|t| t.key == *id || t.id == *id)?;
        crate::live::lines(t)
            .into_iter()
            .find(|l| !l.agent.is_empty())
    }

    /// When Tako asks you about the task; a click goes on to the next level.
    fn level_pill(&self, m: &Model, cx: &mut Context<Self>) -> AnyElement {
        let t = &self.theme;
        let (level, own) = &m.autonomy;
        let words = LEVELS
            .iter()
            .find(|(name, ..)| name == level)
            .map_or("Asks before merge", |(_, words, _)| words);
        pill(t, words, t.c.gray)
            .id("detail-autonomy")
            .cursor_pointer()
            .hover(|d| d.text_color(hsla(t.c.fg)))
            .tooltip(Tooltip::with_shortcut(
                t,
                if *own {
                    "When Tako asks you, set for this task"
                } else {
                    "When Tako asks you, as the project does"
                },
                Some(self.keys_of("task.autonomy@task")),
            ))
            .on_click(cx.listener(|app, _, _, cx| app.task_autonomy_next(cx)))
            .into_any_element()
    }

    /// What waits for you, with its answers, and the note while you write one.
    fn need_view(&self, n: &Need, cx: &mut Context<Self>) -> Div {
        let t = &self.theme;
        let c = color(t, n.status);
        let icon = if n.stuck { path::ALERT } else { path::PAUSE };
        let note = self.detail.as_ref().and_then(|d| d.note.as_ref());
        let button = |id: &'static str, label: &'static str, kind, command: &str| {
            Button::new(t, id, label)
                .kind(kind)
                .shortcut(self.keys_of(command))
        };
        let act = |id, label: Option<&'static str>, kind, command: &str, act: Act| {
            label.map(|label| {
                button(id, label, kind, command)
                    .on_click(cx.listener(move |app, _, _, cx| app.need_decide(act, cx)))
            })
        };
        let first = n.acts.approve.is_none();
        let acts = [
            act(
                "need-approve",
                n.acts.approve,
                ButtonKind::Primary,
                "approval.approve@task",
                Act::Approve,
            ),
            act(
                "need-changes",
                n.acts.changes,
                ButtonKind::Secondary,
                "approval.request_changes@task",
                Act::Changes,
            ),
            // Cancel task is in the header already.
            act(
                "need-reject",
                n.acts.reject.filter(|_| !n.stuck),
                ButtonKind::Plain,
                "approval.deny@task",
                Act::Reject,
            ),
            Some(
                button(
                    "detail-need",
                    if first { "Answer" } else { "Show" },
                    if first {
                        ButtonKind::Primary
                    } else {
                        ButtonKind::Plain
                    },
                    "task.needs@task",
                )
                .on_click(cx.listener(|app, _, _, cx| app.detail_needs(cx))),
            ),
        ];
        div()
            .debug_selector(|| "detail-banner".into())
            .flex()
            .flex_col()
            .gap(px(10.0))
            .my(px(6.0))
            .px(px(12.0))
            .py(px(10.0))
            .rounded(px(t.radii.panel + 1.0))
            .bg(wash(c, 0.12))
            .border_1()
            .border_color(wash(c, 0.42))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .gap_x(px(12.0))
                    .gap_y(px(8.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(260.0))
                            .flex()
                            .flex_row()
                            .items_start()
                            .gap(px(9.0))
                            .child(div().pt(px(2.0)).child(Icon::new(icon, c).size(15.0)))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_size(px(13.0))
                                    .line_height(px(19.0))
                                    .child(
                                        div()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(n.title.clone()),
                                    )
                                    .when(!n.text.is_empty(), |d| {
                                        d.child(
                                            div()
                                                .line_clamp(3)
                                                .text_color(hsla(t.c.fg2))
                                                .child(n.text.clone()),
                                        )
                                    }),
                            ),
                    )
                    .when(note.is_none(), |d| {
                        d.child(
                            div()
                                .flex()
                                .flex_none()
                                .flex_row()
                                .flex_wrap()
                                .gap(px(6.0))
                                .children(acts.into_iter().flatten()),
                        )
                    }),
            )
            .children(note.map(|x| self.note_box(x, cx)))
    }

    /// The note, with what sends it.
    fn note_box(&self, n: &super::act::Note, cx: &mut Context<Self>) -> Div {
        let t = &self.theme;
        let inside = if n.text.is_empty() {
            div()
                .flex()
                .flex_row()
                .items_center()
                .text_color(hsla(t.c.fg3))
                .child(div().w(px(1.5)).h(px(15.0)).bg(hsla(t.c.accent_fg)))
                .child("What must change? The agent reads this first.")
                .into_any_element()
        } else {
            let edit = crate::new_task::Editing::of(
                n.caret,
                Some(cx.entity().downgrade()),
                |app, at, extend| {
                    if let Some(n) = app.detail.as_mut().and_then(|d| d.note.as_mut()) {
                        n.caret.place(&n.text, at, extend);
                    }
                },
            );
            crate::new_task::edited_text(t, &n.text, edit)
        };
        div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(
                div()
                    .id("detail-note")
                    .debug_selector(|| "detail-note".into())
                    .w_full()
                    .min_h(px(58.0))
                    .max_h(px(160.0))
                    .overflow_y_scroll()
                    .px(px(10.0))
                    .py(px(8.0))
                    .rounded(px(7.0))
                    .bg(hsla(t.c.content))
                    .border_1()
                    .border_color(hsla(if n.empty { t.c.red } else { t.c.accent }))
                    .text_size(px(13.0))
                    .child(inside),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(6.0))
                    .when(n.empty, |d| {
                        d.child(
                            div()
                                .text_size(px(12.0))
                                .text_color(hsla(t.c.red))
                                .child("Write what must change first"),
                        )
                    })
                    .child(div().flex_1())
                    .child(
                        Button::new(t, "note-close", "Not now")
                            .kind(ButtonKind::Plain)
                            .shortcut("esc")
                            .on_click(cx.listener(|app, _, _, cx| app.note_close(cx))),
                    )
                    .child(
                        Button::new(t, "note-send", "Send back")
                            .kind(ButtonKind::Primary)
                            .shortcut(crate::shell::actions::key("⌘⏎", "⌃⏎"))
                            .on_click(cx.listener(|app, _, _, cx| app.note_send(cx))),
                    ),
            )
    }

    /// The Overview tab.
    pub(super) fn detail_overview(&self, m: &Model, cx: &mut Context<Self>) -> AnyElement {
        let t = Arc::clone(&self.theme);
        let source = self.detail.as_ref().is_some_and(|d| d.source);
        let written = m.goal.is_some() || m.description.is_some();
        let toggle = written.then(|| {
            Button::new(
                &t,
                "detail-source",
                if source { "Formatted" } else { "Markdown" },
            )
            .shortcut(self.keys_of("task.source@task"))
            .on_click(cx.listener(|app, _, _, cx| app.detail_source(cx)))
            .into_any_element()
        });
        let goal = section(&t, "The ask", toggle);
        let goal = if source && written {
            let text = [m.goal.clone(), m.description.clone()]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join("\n\n");
            goal.child(boxed(&t).child(mono(&t, &text).px(px(12.0)).py(px(9.0))))
        } else {
            goal.child(match &m.goal {
                Some(g) => prose(&t, g, 15.0)
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(hsla(t.c.fg)),
                None => empty(&t, "No goal written yet."),
            })
            .children(
                m.description
                    .as_ref()
                    .map(|d| prose(&t, d, TEXT).text_color(hsla(t.c.fg2))),
            )
        };
        let text = |title, text: &Option<String>, none| {
            section(&t, title, None).child(match text {
                Some(s) => prose(&t, s, TEXT),
                None => empty(&t, none),
            })
        };
        div()
            .flex()
            .flex_col()
            .gap(px(24.0))
            .max_w(px(COLUMN))
            .px(px(PAD))
            .pt(px(20.0))
            .pb(px(32.0))
            .text_size(px(TEXT))
            .child(goal)
            .child(criteria(&t, "Acceptance criteria", &m.criteria))
            .children((!m.delivery.is_empty()).then(|| checks(&t, "Delivery", &m.delivery)))
            .children(results(&t, &m.iterations))
            .child(pair(
                text("Scope", &m.scope, "No scope written yet."),
                done(&t, &m.done),
            ))
            .children(
                m.risks
                    .is_some()
                    .then(|| text("Risks", &m.risks, "No risks written yet.")),
            )
            .children((!m.approvals.is_empty()).then(|| approvals(&t, &m.approvals)))
            .children((!m.notes.is_empty()).then(|| self.notes_view(&m.notes)))
            .into_any_element()
    }

    /// Decisions as records and other notes as messages.
    fn notes_view(&self, notes: &[Note]) -> Div {
        let t = &self.theme;
        section(t, "Decisions and notes", None).children(notes.iter().map(|n| {
            let pinned = if n.pinned { ", pinned" } else { "" };
            if n.kind == "Decision" {
                decision(
                    t,
                    &n.body,
                    &format!("{} decided this {}{pinned}", n.who, n.age),
                )
            } else {
                let what = if n.kind == "Feedback" {
                    "gave feedback"
                } else {
                    "wrote a note"
                };
                self.message(&n.who, &format!("{what}{pinned}"), &n.age, &n.body)
            }
        }))
    }

    /// Everything that happened on the task, newest first, or one kind of it.
    pub(super) fn task_activity(&self, m: &Model, cx: &mut Context<Self>) -> Div {
        let t = Arc::clone(&self.theme);
        let filter = self.detail.as_ref().map(|d| d.filter).unwrap_or_default();
        let rows: Vec<AnyElement> = m
            .timeline
            .iter()
            .filter(|e| filter == Kind::All || e.kind == filter)
            .enumerate()
            .map(|(i, e)| self.event_row(&m.key, i, e))
            .collect();
        let app = cx.entity().downgrade();
        let bar = div()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(px(8.0))
            .child(super::line::heading(
                &t,
                "Whole task",
                "everything that happened",
            ))
            .child(div().flex_1())
            .child(
                Segmented::new(
                    &t,
                    "activity-filter",
                    Kind::ALL.iter().map(|k| k.label()),
                    Kind::ALL.iter().position(|k| *k == filter).unwrap_or(0),
                )
                .on_select(move |i, _, cx| {
                    let _gone = app.update(cx, |app, cx| {
                        app.detail_filter(Some(Kind::ALL[i]), cx);
                    });
                }),
            )
            .child(Kbd::new(&t, self.keys_of("task.filter@task")));
        div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(bar)
            .when(rows.is_empty(), |d| {
                d.child(empty(&t, "Nothing here yet.").pt(px(8.0)))
            })
            .child(div().flex().flex_col().children(rows))
    }

    /// One thing that happened: an icon in its colour, who and what, and when.
    fn event_row(&self, task: &str, i: usize, e: &Event) -> AnyElement {
        let t = &self.theme;
        let c = if e.status.is_empty() {
            t.c.gray
        } else {
            color(t, e.status)
        };
        let icon = match (e.kind, e.status) {
            (_, "passed") => path::CHECK,
            (_, "failed") => path::CLOSE,
            (_, "blocked") => path::ALERT,
            (_, "waiting") => path::PAUSE,
            (_, "running") => path::PLAY,
            (Kind::Checks, _) => path::SHIELD,
            (Kind::Decisions, _) => path::FLAG,
            _ => path::ACTIVITY,
        };
        div()
            .flex()
            .flex_row()
            .items_start()
            .gap(px(12.0))
            .py(px(9.0))
            .when(i > 0, |d| d.border_t_1().border_color(hsla(t.c.line)))
            .text_size(px(TEXT))
            .line_height(px(20.0))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .size(px(26.0))
                    .rounded(px(t.radii.panel))
                    .bg(wash(c, 0.15))
                    .child(Icon::new(icon, c).size(14.0)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .pt(px(3.0))
                    .flex()
                    .flex_row()
                    .items_start()
                    .gap(px(6.0))
                    .child(
                        self.agent_link(
                            format!("event-agent-{i}"),
                            &e.who,
                            Some(task),
                            div()
                                .flex()
                                .flex_none()
                                .flex_row()
                                .items_center()
                                .gap(px(6.0))
                                .child(self.agent_avatar(&e.who, 18.0))
                                .child(div().font_weight(FontWeight::MEDIUM).child(e.who.clone())),
                        ),
                    )
                    .child(line(t, &e.text).flex_1().text_color(hsla(t.c.fg2))),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .flex_row()
                    .items_center()
                    .gap(px(12.0))
                    .pt(px(3.0))
                    .child(
                        div()
                            .font(t.fonts.mono.clone())
                            .text_size(px(10.5))
                            .text_color(hsla(t.c.fg3))
                            .child(e.action.clone()),
                    )
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .w(px(34.0))
                            .child(dim(t, e.age.clone())),
                    ),
            )
            .into_any_element()
    }

    /// The task's own details: how far it is, its properties, workspaces, agents and links.
    pub(super) fn detail_side(&self, m: &Model, cx: &mut Context<Self>) -> Div {
        let t = &self.theme;
        div()
            .flex()
            .flex_col()
            .gap(px(22.0))
            .px(px(18.0))
            .pt(px(18.0))
            .pb(px(28.0))
            .when(!m.progress.is_empty(), |d| {
                d.child(part(t, "Progress").children(self.progress_view(&m.progress)))
            })
            .child(self.side_deps(&m.deps))
            .child(self.side_level(m, cx))
            .child(self.side_facts(&m.facts))
            .child(self.side_workspaces(&m.workspaces))
            .child(self.side_people(&m.key, &m.people))
    }

    /// When Tako asks you about the task: as its project does, or one of three levels.
    fn side_level(&self, m: &Model, cx: &mut Context<Self>) -> impl IntoElement {
        let t = &self.theme;
        let (level, own) = &m.autonomy;
        let project = LEVELS
            .iter()
            .find(|(name, ..)| !*own && name == level)
            .map(|(_, words, _)| words.to_lowercase());
        let all = std::iter::once((
            None,
            "As the project does",
            project.map_or_else(
                || "Its setting in Settings".to_owned(),
                |w| format!("It {w}"),
            ),
        ))
        .chain(
            LEVELS
                .iter()
                .map(|(name, words, about)| (Some(*name), *words, (*about).to_owned())),
        );
        let rows = all.enumerate().map(|(i, (name, words, about))| {
            let on = match name {
                None => !*own,
                Some(name) => *own && name == level,
            };
            div()
                .id(("level", i))
                .debug_selector(move || format!("level-{i}"))
                .role(gpui::Role::RadioButton)
                .aria_label(SharedString::from(words))
                .aria_selected(on)
                .flex()
                .flex_row()
                .items_start()
                .gap(px(9.0))
                .mx(px(-8.0))
                .px(px(8.0))
                .py(px(5.0))
                .rounded(px(6.0))
                .cursor_pointer()
                .hover(|d| d.bg(hsla(t.c.hover)))
                .on_click(cx.listener(move |app, _, _, cx| app.task_autonomy(name, cx)))
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .justify_center()
                        .mt(px(2.0))
                        .size(px(14.0))
                        .rounded_full()
                        .border_1()
                        .border_color(hsla(if on { t.c.accent_fg } else { t.c.fg3 }))
                        .when(on, |d| {
                            d.child(div().size(px(7.0)).rounded_full().bg(hsla(t.c.accent_fg)))
                        }),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(12.5))
                        .line_height(px(18.0))
                        .child(words)
                        .child(
                            div()
                                .text_size(px(11.5))
                                .line_height(px(16.0))
                                .text_color(hsla(t.c.fg3))
                                .child(about),
                        ),
                )
        });
        part(t, "When Tako asks you").child(div().flex().flex_col().children(rows))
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
        part(t, "Workspaces")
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
        part(t, "Agents")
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
        part(t, "Dependencies")
            .when(deps.is_empty(), |d| {
                d.child(empty(t, "It waits for no task, and none waits for it."))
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
        part(t, "Properties").child(div().flex().flex_col().gap(px(4.0)).children(rows))
    }
}

/// A checklist with how much of it is met, as a bar once something ticks it.
fn criteria(t: &Arc<Theme>, title: &'static str, c: &Checklist) -> Div {
    let col = if c.all_met() { t.c.green } else { t.c.gray };
    let tally = (!c.ticks.is_empty()).then(|| pill(t, c.tally(), col).into_any_element());
    let list: Vec<(bool, String)> = c.ticks.iter().map(|k| (k.met, k.text.clone())).collect();
    section(t, title, tally)
        .when(c.ticks.is_empty(), |d| {
            d.child(empty(t, "No acceptance criteria yet."))
        })
        .when(c.marked, |d| {
            d.child(
                div()
                    .flex()
                    .flex_row()
                    .gap(px(3.0))
                    .children(c.ticks.iter().map(|k| {
                        div()
                            .flex_1()
                            .h(px(6.0))
                            .rounded(px(3.0))
                            .bg(hsla(if k.met { t.c.green } else { t.c.raised2 }))
                    })),
            )
        })
        .child(ticks(t, &list))
}

fn done(t: &Arc<Theme>, c: &Checklist) -> Div {
    let list: Vec<(bool, String)> = c.ticks.iter().map(|k| (k.met, k.text.clone())).collect();
    section(t, "Definition of done", None)
        .when(c.ticks.is_empty(), |d| {
            d.child(empty(t, "No definition of done yet."))
        })
        .child(ticks(t, &list))
}

/// Check runs: a card for each iteration, newest first, two to a row when there is room.
fn results(t: &Arc<Theme>, its: &[Iteration]) -> Option<Div> {
    if its.is_empty() {
        return None;
    }
    let cards = its.iter().map(|i| {
        let list: Vec<Check> = i
            .runs
            .iter()
            .map(|r| Check {
                status: r.status.clone(),
                name: r.kind.clone(),
                note: if r.summary.is_empty() {
                    r.age.clone()
                } else {
                    format!("{} ({})", r.summary, r.age)
                },
                more: r.details.clone().unwrap_or_default(),
            })
            .collect();
        div()
            .flex_1()
            .flex_basis(px(320.0))
            .min_w(px(300.0))
            .child(checks(t, &format!("Iteration {}", i.n), &list))
    });
    Some(
        section(t, "Results", None).child(
            div()
                .flex()
                .flex_row()
                .flex_wrap()
                .items_start()
                .gap(px(14.0))
                .children(cards),
        ),
    )
}

/// What was asked of you and what you said.
fn approvals(t: &Arc<Theme>, list: &[Row]) -> Div {
    section(t, "Approvals", None).children(list.iter().map(|l| {
        let status = match l.status.as_deref() {
            Some("approved") => "passed",
            Some("denied" | "rejected") => "failed",
            Some("pending") => "waiting",
            _ => "cancelled",
        };
        let mut text = l.meta.clone();
        if let Some(b) = &l.body {
            text = format!("{b}\n\n*{text}*");
        }
        result(t, status, &l.text, &text)
    }))
}

#[cfg(test)]
mod tests {
    use super::next_profile;

    #[test]
    fn a_click_on_the_profile_pill_goes_round_and_back_to_the_projects() {
        let mut at = None;
        let mut seen = vec![];
        for _ in 0..4 {
            at = next_profile(at);
            seen.push(at);
        }
        assert_eq!(
            seen,
            [Some("economy"), Some("balanced"), Some("performance"), None]
        );
    }
}
