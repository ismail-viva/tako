//! The Dashboard (step 7.1): four cards on top, the project's tasks grouped by what they wait
//! on, and a side panel with what needs you, the live sessions and the latest activity. It reads
//! takod's `dashboard.summary`, re-read on every event, so it is always live.
//!
//! Keys (the `dashboard` context): j/k or the arrows move, Enter opens, A shows only active
//! tasks, a, c and x decide the selected task's oldest approval (see [`crate::needs`]).

pub(crate) mod model;

use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, ClickEvent, Context, FontWeight, HighlightStyle, InteractiveElement as _,
    IntoElement, ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _,
    StyledText, div, px,
};

use self::model::{ActivityRow, Model, NeedRow, SessionRow, TaskRow, Tone};
use crate::app::TakoApp;
use crate::components::badge::StatusBadge;
use crate::components::card::Card;
use crate::components::feedback::StateView;
use crate::components::hsla;
use crate::components::icon::{Icon, path};
use crate::shell::nav::Destination;
use crate::theme::Theme;

impl TakoApp {
    /// The model for the project on show.
    pub(crate) fn dashboard_model(&self) -> Option<Model> {
        let summary = self.store.summary.as_ref()?;
        let project = self.current_project().map(|p| p.id.as_str());
        Some(model::build(summary, project, self.active_only))
    }

    /// The selected row, clamped to the rows on show.
    fn dashboard_selected(&self, m: &Model) -> Option<usize> {
        let n = m.row_count();
        (n > 0).then(|| self.dash_sel.min(n - 1))
    }

    /// Moves the selection by `by` rows (j/k).
    pub(crate) fn dashboard_move(&mut self, by: isize, cx: &mut Context<Self>) {
        let Some(m) = self.dashboard_model() else {
            return;
        };
        let n = m.row_count();
        if n == 0 {
            return;
        }
        let at = self.dash_sel.min(n - 1);
        self.dash_sel = at.saturating_add_signed(by).min(n - 1);
        cx.notify();
    }

    /// Opens the selected task (Enter). Task detail is step 7.4, so this goes to Tasks.
    pub(crate) fn dashboard_open(&mut self, cx: &mut Context<Self>) {
        let Some(m) = self.dashboard_model() else {
            return;
        };
        let Some(at) = self.dashboard_selected(&m) else {
            return;
        };
        let Some(row) = m.rows().nth(at) else {
            return;
        };
        let key = row.key.clone();
        self.open_detail(key, cx);
    }

    /// The selected task's key.
    pub(crate) fn dashboard_selected_key(&self) -> Option<String> {
        let m = self.dashboard_model()?;
        let at = self.dashboard_selected(&m)?;
        m.rows().nth(at).map(|r| r.key.clone())
    }

    /// Shows only active tasks, or all (A).
    pub(crate) fn dashboard_toggle_active(&mut self, cx: &mut Context<Self>) {
        self.active_only = !self.active_only;
        self.dash_sel = 0;
        cx.notify();
    }

    /// The main area.
    pub(crate) fn dashboard_view(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = Arc::clone(&self.theme);
        let Some(m) = self.dashboard_model() else {
            return StateView::loading(&t, "Loading the dashboard…").into_any_element();
        };
        let title = self
            .current_project()
            .map_or_else(|| "Dashboard".to_owned(), |p| p.name.clone());
        let selected = self.dashboard_selected(&m);
        let mut index = 0;
        let mut list = div().flex().flex_col().gap(px(14.0));
        for g in &m.groups {
            let mut rows = div().flex().flex_col().gap(px(2.0));
            for row in &g.rows {
                rows = rows.child(task_row(&t, row, index, selected == Some(index), cx));
                index += 1;
            }
            list = list.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .gap(px(6.0))
                            .px(px(12.0))
                            .pt(px(4.0))
                            .text_size(px(t.sizes.small))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(hsla(t.c.fg2))
                            .child(g.kind.name())
                            .child(
                                div()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(hsla(t.c.fg3))
                                    .child(g.rows.len().to_string()),
                            ),
                    )
                    .child(rows),
            );
        }
        if m.groups.is_empty() {
            let (head, body) = if self.active_only {
                (
                    "No active tasks",
                    "Press A to show queued and finished tasks too.",
                )
            } else {
                (
                    "No tasks yet",
                    crate::shell::actions::key(
                        "Add one with ⌘N or `tako task create`.",
                        "Add one with Ctrl+N or `tako task create`.",
                    ),
                )
            };
            list = list.child(StateView::empty(&t, head, body));
        }
        let mut cards = Vec::with_capacity(m.stats.len());
        for (i, s) in m.stats.iter().enumerate() {
            cards.push(stat_card(&t, i, s, self.active_only, cx));
        }
        div()
            .id("dashboard")
            .size_full()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(18.0))
            .p(px(22.0))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(10.0))
                    .child(
                        div()
                            .text_size(px(18.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(title),
                    )
                    .child(div().flex_1())
                    .child(
                        div()
                            .text_size(px(t.sizes.small))
                            .text_color(hsla(t.c.fg3))
                            .child(if self.active_only {
                                "Active only · A shows all"
                            } else {
                                "All tasks · A shows active only"
                            }),
                    ),
            )
            .child(div().flex().flex_row().gap(px(12.0)).children(cards))
            .child(list)
            .into_any_element()
    }

    /// The side panel: Needs you, Live sessions and Activity; icons with counts when narrow.
    pub(crate) fn dashboard_panel(&self, full: bool) -> AnyElement {
        let t = Arc::clone(&self.theme);
        let m = self.dashboard_model().unwrap_or_default();
        if !full {
            let icon = |d: &'static str, n: usize| {
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(2.0))
                    .child(Icon::new(d, t.c.fg2))
                    .child(
                        div()
                            .text_size(px(10.0))
                            .text_color(hsla(t.c.fg3))
                            .child(n.to_string()),
                    )
            };
            return div()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(14.0))
                .child(icon(path::INBOX, m.needs.len()))
                .child(icon(path::SESSIONS, m.sessions.len()))
                .child(icon(path::ACTIVITY, m.activity.len()))
                .into_any_element();
        }
        let section =
            |icon: &'static str, name: &str, n: usize, body: Vec<AnyElement>, empty: &str| {
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .w_full()
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(8.0))
                            .text_size(px(t.sizes.small))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(hsla(t.c.fg2))
                            .child(Icon::new(icon, t.c.fg2).size(14.0))
                            .child(name.to_owned())
                            .child(
                                div()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(hsla(t.c.fg3))
                                    .child(n.to_string()),
                            ),
                    )
                    .when(body.is_empty(), |d| {
                        d.child(
                            div()
                                .text_size(px(t.sizes.small))
                                .text_color(hsla(t.c.fg3))
                                .child(empty.to_owned()),
                        )
                    })
                    .children(body)
            };
        let needs = m.needs.iter().map(|n| need_card(&t, n)).collect();
        let sessions = m.sessions.iter().map(|s| session_line(&t, s)).collect();
        let activity = m.activity.iter().map(|a| activity_line(&t, a)).collect();
        div()
            .flex()
            .flex_col()
            .gap(px(18.0))
            .w_full()
            .child(section(
                path::INBOX,
                "Needs you",
                m.needs.len(),
                needs,
                "Nothing waiting on you",
            ))
            .child(section(
                path::SESSIONS,
                "Live sessions",
                m.sessions.len(),
                sessions,
                "No agent is working",
            ))
            .child(section(
                path::ACTIVITY,
                "Activity",
                m.activity.len(),
                activity,
                "Nothing yet",
            ))
            .into_any_element()
    }
}

fn tone(t: &Theme, tone: Tone) -> gpui::Rgba {
    match tone {
        Tone::Orange => t.c.orange,
        Tone::Blue => t.c.blue,
        Tone::Plain => t.c.fg,
    }
}

fn stat_card(
    t: &Arc<Theme>,
    i: usize,
    s: &model::Stat,
    active_only: bool,
    cx: &mut Context<TakoApp>,
) -> AnyElement {
    let pressed = i == 1 && active_only;
    div()
        .id(SharedString::from(format!("stat-{i}")))
        .flex_1()
        .flex()
        .flex_col()
        .min_w(px(150.0))
        .rounded(px(t.radii.window))
        .when(pressed, |d| {
            d.border_1().border_color(hsla(t.c.accent_ring))
        })
        .when(i < 2, |d| d.cursor_pointer())
        .on_click(cx.listener(move |app, _: &ClickEvent, _, cx| match i {
            0 => app.go(Destination::NeedsYou, cx),
            1 => app.dashboard_toggle_active(cx),
            _ => {}
        }))
        .child(
            Card::new(t).grow().child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .child(
                        div()
                            .text_size(px(t.sizes.small))
                            .text_color(hsla(t.c.fg2))
                            .child(s.label),
                    )
                    .child(
                        div()
                            .text_size(px(26.0))
                            .line_height(px(32.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(hsla(tone(t, s.tone)))
                            .child(s.value.to_string()),
                    )
                    .child(
                        div()
                            .text_size(px(t.sizes.small))
                            .text_color(hsla(t.c.fg3))
                            .child(s.sub.clone()),
                    ),
            ),
        )
        .into_any_element()
}

fn chip(t: &Theme, text: &str) -> impl IntoElement {
    div()
        .flex_none()
        .px(px(7.0))
        .py(px(1.0))
        .rounded(px(t.radii.chip))
        .bg(hsla(t.c.raised2))
        .border_1()
        .border_color(hsla(t.c.line))
        .text_size(px(11.0))
        .text_color(hsla(t.c.fg2))
        .child(text.to_owned())
}

/// An agent's initial in a circle (the full avatars come with the agent rows in 7.10).
pub(crate) fn initial(t: &Theme, name: &str) -> gpui::Div {
    let letter: String = name
        .chars()
        .next()
        .map(|c| c.to_uppercase().collect())
        .unwrap_or_default();
    div()
        .size(px(20.0))
        .rounded_full()
        .flex()
        .items_center()
        .justify_center()
        .flex_none()
        .bg(hsla(t.c.raised2))
        .border_1()
        .border_color(hsla(t.c.line))
        .text_size(px(10.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(hsla(t.c.fg2))
        .child(letter)
}

fn task_row(
    t: &Arc<Theme>,
    row: &TaskRow,
    index: usize,
    selected: bool,
    cx: &mut Context<TakoApp>,
) -> AnyElement {
    let dot = match row.status.as_str() {
        "done" => t.c.green,
        "blocked" => t.c.red,
        "clarifying" | "awaiting_approval" => t.c.orange,
        "todo" | "backlog" => t.c.fg3,
        _ => t.c.blue,
    };
    div()
        .id(SharedString::from(format!("task-{}", row.id)))
        .flex()
        .flex_row()
        .items_center()
        .gap(px(10.0))
        .min_h(px(36.0))
        .px(px(12.0))
        .rounded(px(t.radii.control))
        .cursor_pointer()
        .hover(|d| d.bg(hsla(t.c.hover)))
        .when(selected, |d| {
            d.bg(hsla(t.c.accent_soft))
                .border_1()
                .border_color(hsla(t.c.accent_ring))
        })
        .on_click(cx.listener(move |app, e: &ClickEvent, _, cx| {
            app.dash_sel = index;
            cx.notify();
            if e.click_count() > 1 {
                app.dashboard_open(cx);
            }
        }))
        .child(div().size(px(7.0)).flex_none().rounded_full().bg(hsla(dot)))
        .child(
            div()
                .w(px(64.0))
                .flex_none()
                .font(t.fonts.mono.clone())
                .text_size(px(t.sizes.mono))
                .text_color(hsla(t.c.fg3))
                .child(row.key.clone()),
        )
        .child(
            div()
                .flex_1()
                .min_w(px(160.0))
                .truncate()
                .child(row.title.clone()),
        )
        .child(
            div()
                .max_w(px(170.0))
                .min_w_0()
                .truncate()
                .text_size(px(t.sizes.small))
                .text_color(hsla(t.c.fg2))
                .child(row.meta.clone()),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .flex_none()
                .gap(px(4.0))
                .children(row.workspaces.iter().map(|w| chip(t, w))),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .flex_none()
                .gap(px(2.0))
                .children(row.agents.iter().take(3).map(|a| initial(t, a))),
        )
        .child(
            div()
                .w(px(128.0))
                .flex_none()
                .flex()
                .justify_end()
                .child(StatusBadge::new(t, row.status.clone()).label(row.status_label.clone())),
        )
        .child(
            div()
                .w(px(32.0))
                .flex_none()
                .flex()
                .justify_end()
                .text_size(px(t.sizes.small))
                .text_color(hsla(t.c.fg3))
                .child(row.age.clone()),
        )
        .into_any_element()
}

fn need_card(t: &Arc<Theme>, n: &NeedRow) -> AnyElement {
    let head = if n.task.is_empty() {
        n.kind_label.to_owned()
    } else {
        format!("{} · {}", n.kind_label, n.task)
    };
    let from = if n.from.is_empty() {
        n.age.clone()
    } else {
        format!("{} · {}", n.from, n.age)
    };
    Card::new(t)
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(3.0))
                .child(
                    div()
                        .text_size(px(11.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(hsla(t.c.orange))
                        .child(head),
                )
                .child(div().truncate().child(n.title.clone()))
                .child(
                    div()
                        .text_size(px(t.sizes.small))
                        .text_color(hsla(t.c.fg3))
                        .child(from),
                ),
        )
        .into_any_element()
}

fn session_line(t: &Arc<Theme>, s: &SessionRow) -> AnyElement {
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(9.0))
        .w_full()
        .px(px(10.0))
        .py(px(7.0))
        .rounded(px(t.radii.panel))
        .bg(hsla(t.c.raised))
        .border_1()
        .border_color(hsla(t.c.line))
        .child(initial(t, &s.handle))
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .truncate()
                        .font(t.fonts.mono.clone())
                        .text_size(px(t.sizes.mono))
                        .font_weight(FontWeight::MEDIUM)
                        .child(s.handle.clone()),
                )
                .child(
                    div()
                        .truncate()
                        .text_size(px(12.0))
                        .text_color(hsla(t.c.fg2))
                        .child(s.note.clone()),
                ),
        )
        .child(StatusBadge::new(t, s.status.clone()))
        .into_any_element()
}

fn activity_line(t: &Theme, a: &ActivityRow) -> AnyElement {
    div()
        .flex()
        .flex_row()
        .items_start()
        .gap(px(8.0))
        .w_full()
        .text_size(px(12.0))
        .child(initial(t, &a.who).size(px(18.0)))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .line_height(px(18.0))
                .text_color(hsla(t.c.fg2))
                .child(
                    StyledText::new(format!("{} {}", a.who, a.text)).with_highlights([(
                        0..a.who.len(),
                        HighlightStyle {
                            color: Some(hsla(t.c.fg)),
                            font_weight: Some(FontWeight::MEDIUM),
                            ..HighlightStyle::default()
                        },
                    )]),
                ),
        )
        .child(
            div()
                .flex_none()
                .text_color(hsla(t.c.fg3))
                .child(a.age.clone()),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use futures::channel::mpsc::unbounded;
    use gpui::TestAppContext;
    use tako_proto::setup::Counts;

    use super::*;
    use crate::store::{ProjectInfo, Update};

    /// The dashboard draws takod's summary; j/k move, A filters, Enter opens.
    #[gpui::test]
    fn keys_move_filter_and_open(cx: &mut TestAppContext) {
        let (tx, rx) = unbounded();
        let (view, cx) = cx.add_window_view(move |window, cx| TakoApp::new(rx, None, window, cx));
        let send = |u: Update| tx.unbounded_send(u).unwrap();
        send(Update::Connected {
            daemon_version: "0.1.0".into(),
            counts: Counts {
                projects: 2,
                seq: 1,
                ..Counts::default()
            },
        });
        send(Update::Projects(vec![ProjectInfo {
            id: "p1".into(),
            name: "Shop".into(),
            key: "SHOP".into(),
            workspaces: 2,
            ..ProjectInfo::default()
        }]));
        cx.run_until_parked();
        view.read_with(cx, |app, _| assert!(app.dashboard_model().is_none()));
        send(Update::Summary(model::tests::summary()));
        cx.run_until_parked();

        let selected = |cx: &mut gpui::VisualTestContext| {
            view.read_with(cx, |app, _| {
                let m = app.dashboard_model().unwrap();
                let at = app.dashboard_selected(&m).unwrap();
                m.rows().nth(at).unwrap().key.clone()
            })
        };
        assert_eq!(selected(cx), "SHOP-1");
        cx.simulate_keystrokes("j j j");
        assert_eq!(selected(cx), "SHOP-4");
        cx.simulate_keystrokes("k");
        assert_eq!(selected(cx), "SHOP-2");
        for _ in 0..10 {
            cx.simulate_keystrokes("j");
        }
        assert_eq!(selected(cx), "SHOP-7", "stops at the last row");

        cx.simulate_keystrokes("shift-a");
        view.read_with(cx, |app, _| {
            assert!(app.active_only);
            assert_eq!(app.dashboard_model().unwrap().row_count(), 3);
        });
        assert_eq!(selected(cx), "SHOP-1");
        cx.simulate_keystrokes("j enter");
        view.read_with(cx, |app, _| {
            assert_eq!(app.shell.destination, Destination::Dashboard);
            assert_eq!(app.detail.as_ref().unwrap().task, "SHOP-3");
            assert!(app.on_detail(), "the detail opens over the Dashboard");
        });
        // On the detail, j is not the Dashboard's key.
        cx.simulate_keystrokes("j");
        view.read_with(cx, |app, _| assert_eq!(app.dash_sel, 1));
    }
}
