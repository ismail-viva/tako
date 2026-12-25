//! The top of the Dashboard: the team and what each agent does now, then the tasks under way,
//! each with its stages, who is at it and its latest step.

use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, ClickEvent, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, div, px,
};

use super::counted;
use super::lists::{At, Rows, head, mono, name};
use super::model::{AGENTS_SHOWN, AgentRow, Model, NowRow, State, Track};
use crate::app::TakoApp;
use crate::components::badge::Kbd;
use crate::components::button::{Button, ButtonKind};
use crate::components::hsla;
use crate::components::icon::{Icon, path, type_glyph};
use crate::components::strip::Strip;
use crate::components::tooltip::Tooltip;
use crate::refs::{Ref, with_app};
use crate::shell::nav::Destination;
use crate::tasks::card::ws_chip;
use crate::theme::Theme;
use crate::usage::card;

impl TakoApp {
    /// The team as cards side by side: who is at work, waits for you or is idle.
    pub(super) fn dash_team(&self, m: &Model) -> Option<AnyElement> {
        if m.agents.is_empty() {
            return None;
        }
        let hidden = m.agents.len().saturating_sub(AGENTS_SHOWN);
        let cards = m
            .agents
            .iter()
            .take(AGENTS_SHOWN)
            .map(|a| self.team_card(a));
        Some(
            div()
                .flex()
                .flex_row()
                .flex_wrap()
                .gap(px(10.0))
                .children(cards)
                .when(hidden > 0, |d| {
                    d.child(super::more(
                        &self.theme,
                        "dash-more-agents",
                        format!("{hidden} more"),
                        Destination::Agents,
                    ))
                })
                .into_any_element(),
        )
    }

    fn team_card(&self, a: &AgentRow) -> AnyElement {
        let t = &self.theme;
        let (dot, words) = match a.state {
            State::Waiting => (t.c.orange, "waits for you"),
            State::Working => (t.c.blue, "working"),
            State::Idle => (t.c.gray, "idle"),
        };
        let small = |s: &str| {
            div()
                .truncate()
                .text_size(px(12.0))
                .line_height(px(17.0))
                .child(s.to_owned())
        };
        let to = Ref::Agent {
            who: a.name.clone(),
            task: a
                .task
                .split(' ')
                .next()
                .map(str::to_owned)
                .filter(|k| !k.is_empty()),
        };
        self.link(format!("dash-agent-{}", a.name), to)
            .role(gpui::Role::Button)
            .aria_label(SharedString::from(format!(
                "{}, {words}: {} {}",
                a.name, a.doing, a.task
            )))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(10.0))
            .flex_1()
            .flex_basis(px(170.0))
            .min_w(px(150.0))
            .max_w(px(420.0))
            .px(px(12.0))
            .min_h(px(76.0))
            .py(px(10.0))
            .rounded(px(11.0))
            .bg(hsla(t.c.raised))
            .border_1()
            .border_color(hsla(t.c.line))
            .child(self.agent_avatar(&a.name, 30.0))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(a.name.clone()),
                            )
                            .child(div().size(px(7.0)).flex_none().rounded_full().bg(hsla(dot))),
                    )
                    .child(small(&a.doing).text_color(hsla(if a.state == State::Idle {
                        t.c.fg3
                    } else {
                        t.c.fg2
                    })))
                    .when(!a.task.is_empty(), |d| {
                        d.child(
                            small(&a.task)
                                .font(t.fonts.mono.clone())
                                .text_size(px(11.0))
                                .text_color(hsla(t.c.fg3)),
                        )
                    }),
            )
            .into_any_element()
    }

    /// The tasks under way.
    pub(super) fn dash_now(&self, m: &Model, rows: &mut Rows) -> AnyElement {
        let t = &self.theme;
        let mut items = Vec::new();
        for (i, r) in m.running.iter().enumerate() {
            let at = rows.at();
            if i > 0 {
                let line = div().mx(px(10.0)).h(px(1.0)).bg(hsla(t.c.line));
                items.push(line.into_any_element());
            }
            items.push(self.now_row(r, at));
        }
        let none = items.is_empty().then(|| {
            div()
                .px(px(16.0))
                .pb(px(16.0))
                .text_size(px(12.5))
                .text_color(hsla(t.c.fg3))
                .child(if m.queue.is_empty() {
                    "Nothing is running."
                } else {
                    "Nothing is running. The queue starts when there is room."
                })
        });
        card(t)
            .child(head(counted(
                t,
                path::PLAY,
                t.c.blue,
                "Now",
                m.running.len(),
            )))
            .children(none)
            .child(super::lists::list().children(items))
            .into_any_element()
    }

    fn now_row(&self, r: &NowRow, at: At) -> AnyElement {
        let t = &self.theme;
        let (kind, icon) = r
            .kind
            .as_ref()
            .map_or(("Task", path::TASKS), |(name, icon)| {
                (name.as_str(), type_glyph(icon))
            });
        let last = r.tracks.len();
        let single = last == 1;
        self.dash_row(&r.id, at)
            .flex()
            .flex_col()
            .gap(px(9.0))
            .px(px(10.0))
            .py(px(10.0))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        div()
                            .id(SharedString::from(format!("dash-type-{}", r.id)))
                            .tooltip(Tooltip::text(t, kind.to_owned()))
                            .child(Icon::new(icon, t.c.fg3).size(14.0)),
                    )
                    .child(mono(t, &r.key))
                    .child(name(&r.title).font_weight(FontWeight::SEMIBOLD))
                    .when(single, |d| d.child(self.since(&r.tracks[0], at))),
            )
            .children(
                r.tracks
                    .iter()
                    .enumerate()
                    .map(|(i, k)| self.now_track(r, (i, single), k, at)),
            )
            .into_any_element()
    }

    /// How long a track has been where it is.
    fn since(&self, k: &Track, at: At) -> gpui::Div {
        let t = &self.theme;
        div()
            .flex_none()
            .text_size(px(12.0))
            .text_color(hsla(if at.on { t.c.fg2 } else { t.c.fg3 }))
            .child(k.age.clone())
    }

    /// One workspace: its stages, then its agent and what it does.
    fn now_track(&self, r: &NowRow, (i, single): (usize, bool), k: &Track, at: At) -> AnyElement {
        let t = &self.theme;
        let line = &k.line;
        let chip = (!line.workspace.is_empty()).then(|| {
            let c = self.ws_color_of(&line.workspace).unwrap_or(t.c.fg2);
            ws_chip(t, &line.workspace, c)
        });
        let soft = if at.on { t.c.fg2 } else { t.c.fg3 };
        let strip = (!line.steps.is_empty()).then(|| {
            div()
                .flex()
                .flex_row()
                .items_start()
                .gap(px(10.0))
                .children(chip)
                .child(Strip::new(t, format!("dash-strip-{}-{i}", r.key), &line.steps).names())
                .when(!single, |d| d.child(self.since(k, at)))
        });
        let who = (!line.agent.is_empty()).then(|| {
            self.agent_link(
                format!("dash-now-{}-{i}", r.id),
                &line.agent,
                Some(&r.key),
                div()
                    .flex()
                    .flex_none()
                    .flex_row()
                    .items_center()
                    .gap(px(7.0))
                    .child(self.agent_avatar(&line.agent, 20.0))
                    .child(
                        div()
                            .font_weight(FontWeight::MEDIUM)
                            .child(line.agent.clone()),
                    ),
            )
        });
        let doing = if k.doing.is_empty() && line.agent.is_empty() {
            "Starting".to_owned()
        } else {
            k.doing.clone()
        };
        let watch = line.session.is_some().then(|| {
            let (key, session) = (r.key.clone(), line.session.clone());
            div()
                .id(SharedString::from(format!("dash-watch-{}-{i}", r.key)))
                .debug_selector({
                    let key = r.key.clone();
                    move || format!("dash-watch-{key}-{i}")
                })
                .role(gpui::Role::Button)
                .aria_label(SharedString::from(format!("Watch {}", line.agent)))
                .flex()
                .flex_none()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .px(px(6.0))
                .py(px(1.0))
                .rounded(px(5.0))
                .cursor_pointer()
                .text_size(px(12.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(hsla(t.c.accent_fg))
                .hover(|d| d.bg(hsla(t.c.hover)))
                .on_click(with_app(move |app: &mut Self, _: &ClickEvent, cx| {
                    cx.stop_propagation();
                    app.dashboard_watch(&key, session.as_deref(), cx);
                }))
                .child("Watch")
                // The key is the selected row's.
                .when(at.on && i == 0, |d| {
                    d.child(Kbd::new(t, self.keys_of("session.watch")))
                })
        });
        div()
            .flex()
            .flex_col()
            .gap(px(7.0))
            .when(i > 0, |d| d.pt(px(3.0)))
            .children(strip)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .min_h(px(22.0))
                    .text_size(px(12.5))
                    .children(who)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(hsla(if k.asks {
                                t.c.orange
                            } else if line.agent.is_empty() {
                                soft
                            } else {
                                t.c.fg2
                            }))
                            .child(doing),
                    )
                    .children(watch),
            )
            .into_any_element()
    }
}

/// What shows in place of Now and Needs you when nothing runs and nothing waits.
pub(super) fn all_quiet(t: &Arc<Theme>, m: &Model, key: String) -> impl IntoElement {
    let queued = !m.queue.is_empty();
    card(t)
        .items_center()
        .gap(px(6.0))
        .px(px(24.0))
        .py(px(36.0))
        .child(Icon::new(path::CHECK, t.c.green).size(28.0))
        .child(
            div()
                .mt(px(4.0))
                .text_size(px(16.0))
                .line_height(px(22.0))
                .font_weight(FontWeight::SEMIBOLD)
                .child("All quiet"),
        )
        .child(
            div()
                .max_w(px(420.0))
                .text_center()
                .line_height(px(20.0))
                .text_color(hsla(t.c.fg2))
                .child(if queued {
                    "Nothing runs and nothing waits for you. The queue starts when there is room."
                } else {
                    "Nothing runs and nothing waits for you. Your agents are free for the next task."
                }),
        )
        .child(
            div().mt(px(8.0)).child(
                Button::new(t, "dash-quiet-new", "New task")
                    .kind(ButtonKind::Primary)
                    .icon(path::PLUS)
                    .shortcut(key)
                    .on_click(with_app(|app: &mut TakoApp, _: &ClickEvent, cx| {
                        app.open_new_task(cx);
                    })),
            ),
        )
}
