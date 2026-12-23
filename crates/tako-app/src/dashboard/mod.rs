//! The Dashboard (step 7.1): four cards on top, the project's tasks grouped by what they wait
//! on, and a side panel with what needs you, the live sessions and the latest activity. It reads
//! takod's `dashboard.summary`, re-read on every event, so it is always live.
//!
//! Keys (the `dashboard` context): j/k or the arrows move, Enter opens, A shows only active
//! tasks, a, c and x decide the selected task's oldest approval (see [`crate::needs`]).

pub(crate) mod model;
mod panel;

use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, ClickEvent, Context, FontWeight, InteractiveElement as _, IntoElement,
    SharedString, StatefulInteractiveElement as _, Styled as _, div, px,
};

use self::model::{GroupKind, Model, TaskRow, Tone};
use crate::app::TakoApp;
use crate::components::badge::{Kbd, StatusBadge};
use crate::components::card::Card;
use crate::components::feedback::StateView;
use crate::components::hsla;
use crate::components::icon::{Glyph, Icon, path};
use crate::components::tooltip::Tooltip;
use crate::selection::SelectText as _;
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
        self.dash_sel = crate::keys::wrap(self.dash_sel, by, n);
        self.dash_reveal.follow(by);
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
        let selected = self.dashboard_selected(&m);
        let cols = Columns::of(&m);
        let mut index = 0;
        let mut list = div().flex().flex_col();
        for g in &m.groups {
            list = list.child(group_head(&t, g.kind, g.rows.len()));
            for row in &g.rows {
                list = list.child(self.task_row(row, index, selected == Some(index), cols, cx));
                index += 1;
            }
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
                        "Add one with ⌘N or `tako task new`.",
                        "Add one with ⌃N or `tako task new`.",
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
            .track_scroll(self.dash_reveal.handle())
            .flex()
            .flex_col()
            .pt(px(20.0))
            .px(px(22.0))
            .pb(px(28.0))
            .child(
                // The cards go onto a second line where four don't fit side by side.
                div()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .gap(px(12.0))
                    .children(cards),
            )
            .when(self.active_only, |d| d.child(active_chip(&t, cx)))
            .child(div().mt(px(10.0)).child(list))
            .into_any_element()
    }

    /// One task row: dot, key, title, meta, workspaces, agents, status and age.
    fn task_row(
        &self,
        row: &TaskRow,
        index: usize,
        selected: bool,
        cols: Columns,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = &self.theme;
        let chips = row.workspaces.iter().map(|w| {
            let c = self.ws_color_of(w).unwrap_or(t.c.fg2);
            ws_tag(t, w, c)
        });
        let avatars = row.agents.iter().take(4).enumerate().map(|(i, a)| {
            div().when(i > 0, |d| d.ml(px(-5.0))).child(self.agent_link(
                format!("dash-agent-{}-{a}", row.id),
                a,
                Some(&row.key),
                self.agent_avatar(a, 20.0),
            ))
        });
        div()
            .id(SharedString::from(format!("task-{}", row.id)))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(ROW_GAP))
            .min_h(px(36.0))
            .px(px(12.0))
            .rounded(px(7.0))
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
            .children(self.dash_reveal.mark(selected))
            .child(
                div()
                    .size(px(8.0))
                    .flex_none()
                    .rounded_full()
                    .bg(hsla(t.status_color(&row.status))),
            )
            .child(
                div()
                    .w(px(64.0))
                    .flex_none()
                    .font(t.fonts.mono.clone())
                    .text_size(px(12.0))
                    .text_color(hsla(t.c.fg2))
                    .child(row.key.clone()),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(cols.title_min()))
                    .truncate()
                    .font_weight(FontWeight::MEDIUM)
                    .child(row.title.clone()),
            )
            .child(
                div()
                    .w(px(190.0))
                    .flex_shrink(1.0)
                    .min_w_0()
                    .truncate()
                    .text_size(px(12.0))
                    .text_color(hsla(t.c.fg2))
                    .child(row.meta.clone()),
            )
            .when(cols.workspaces, |d| {
                d.child(
                    div()
                        .w(px(WORKSPACES_W))
                        .flex()
                        .flex_row()
                        .flex_none()
                        .gap(px(4.0))
                        .children(chips),
                )
            })
            .when(cols.agents, |d| {
                d.child(
                    div()
                        .w(px(AGENTS_W))
                        .flex()
                        .flex_row()
                        .flex_none()
                        .children(avatars),
                )
            })
            .child(
                div()
                    .w(px(128.0))
                    .flex_none()
                    .flex()
                    .child(StatusBadge::new(t, row.status.clone()).label(row.status_label.clone())),
            )
            .child(
                div()
                    .w(px(30.0))
                    .flex_none()
                    .flex()
                    .justify_end()
                    .text_size(px(12.0))
                    .text_color(hsla(t.c.fg3))
                    .child(row.age.clone()),
            )
            .into_any_element()
    }
}

const WORKSPACES_W: f32 = 62.0;
const AGENTS_W: f32 = 74.0;
const ROW_GAP: f32 = 10.0;

/// Which of a row's optional columns the list shows: one that is empty in every row is left
/// out, and the title gets its width (a list of new tasks has no workspaces or agents yet, and
/// their titles were cut short beside two blank columns).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Columns {
    workspaces: bool,
    agents: bool,
}

impl Columns {
    fn of(m: &Model) -> Self {
        Self {
            workspaces: m.rows().any(|r| !r.workspaces.is_empty()),
            agents: m.rows().any(|r| !r.agents.is_empty()),
        }
    }

    /// The least the title keeps before the note beside it gives way: it shares a left-out
    /// column's width with the note.
    fn title_min(self) -> f32 {
        let mut w = 140.0;
        if !self.workspaces {
            w += (WORKSPACES_W + ROW_GAP) / 2.0;
        }
        if !self.agents {
            w += (AGENTS_W + ROW_GAP) / 2.0;
        }
        w
    }
}

fn tone(t: &Theme, tone: Tone) -> gpui::Rgba {
    match tone {
        Tone::Orange => t.c.orange,
        Tone::Blue => t.c.blue,
        Tone::Plain => t.c.fg,
    }
}

/// The icon of each stat card, in order: Needs you, Active tasks, Open sessions, Queued.
fn stat_icon(i: usize) -> Glyph {
    match i {
        0 => path::INBOX,
        1 => path::ACTIVITY,
        2 => path::SESSIONS,
        _ => path::CLOCK,
    }
}

/// The icon of a task group's heading.
fn group_icon(kind: GroupKind) -> Glyph {
    match kind {
        GroupKind::NeedsYou => path::INBOX,
        GroupKind::InProgress => path::PLAY,
        GroupKind::Queued => path::CLOCK,
        GroupKind::Done => path::CHECK,
    }
}

/// A group heading (the design's `.ghead`): icon, name and count.
fn group_head(t: &Theme, kind: GroupKind, n: usize) -> impl IntoElement {
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .px(px(12.0))
        .pt(px(14.0))
        .pb(px(6.0))
        .text_size(px(11.5))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(hsla(t.c.fg2))
        .child(Icon::new(group_icon(kind), t.c.fg3).size(14.0))
        .child(kind.name())
        .child(
            div()
                .font_weight(FontWeight::MEDIUM)
                .text_color(hsla(t.c.fg3))
                .child(n.to_string()),
        )
}

/// The small chip that says only active tasks show; a click (or A) shows all again.
fn active_chip(t: &Arc<Theme>, cx: &mut Context<TakoApp>) -> impl IntoElement {
    div().flex().flex_row().justify_end().mt(px(12.0)).child(
        div()
            .id("dash-active-only")
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.0))
            .h(px(22.0))
            .pl(px(8.0))
            .pr(px(4.0))
            .rounded(px(11.0))
            .cursor_pointer()
            .bg(hsla(t.c.accent_soft))
            .border_1()
            .border_color(hsla(t.c.accent_ring))
            .text_size(px(11.5))
            .font_weight(FontWeight::MEDIUM)
            .text_color(hsla(t.c.accent_fg))
            .hover(|d| d.bg(hsla(t.c.hover)))
            .tooltip(Tooltip::text(t, "Show all tasks"))
            .on_click(cx.listener(|app, _: &ClickEvent, _, cx| app.dashboard_toggle_active(cx)))
            .child(Icon::new(path::FILTER, t.c.accent_fg).size(12.0))
            .child("Active tasks only")
            .child(Kbd::new(t, "A")),
    )
}

/// A workspace code chip in its colour (the design's `.wchip`).
fn ws_tag(t: &Theme, code: &str, c: gpui::Rgba) -> impl IntoElement {
    let mut wash = hsla(c);
    wash.a = 0.15;
    div()
        .flex_none()
        .flex()
        .items_center()
        .h(px(18.0))
        .px(px(6.0))
        .rounded(px(4.0))
        .bg(wash)
        .font(t.fonts.mono.clone())
        .text_size(px(11.0))
        .font_weight(FontWeight::MEDIUM)
        .text_color(hsla(c))
        .child(code.to_owned())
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
        .rounded(px(10.0))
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
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(6.0))
                            .text_size(px(12.0))
                            .text_color(hsla(t.c.fg2))
                            .child(Icon::new(stat_icon(i), t.c.fg3).size(14.0))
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
                            .text_size(px(11.5))
                            .text_color(hsla(t.c.fg3))
                            .child(s.sub.clone()),
                    ),
            ),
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

    /// A column that is empty in every row is left out, and the title shares its width.
    #[test]
    fn empty_columns_are_left_out() {
        let mut summary = model::tests::summary();
        let full = Columns::of(&model::build(&summary, None, false));
        assert_eq!(
            full,
            Columns {
                workspaces: true,
                agents: true
            }
        );
        assert!((full.title_min() - 140.0).abs() < f32::EPSILON);
        for t in &mut summary.tasks {
            t.workspaces.clear();
            t.agents.clear();
        }
        let bare = Columns::of(&model::build(&summary, None, false));
        assert_eq!(
            bare,
            Columns {
                workspaces: false,
                agents: false
            }
        );
        assert!(bare.title_min() > 200.0);
    }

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
        cx.simulate_keystrokes("k k");
        assert_eq!(selected(cx), "SHOP-1");
        cx.simulate_keystrokes("k");
        assert_eq!(selected(cx), "SHOP-7", "before the first comes the last");
        cx.simulate_keystrokes("j");
        assert_eq!(selected(cx), "SHOP-1", "after the last comes the first");
        cx.simulate_keystrokes("$");
        assert_eq!(selected(cx), "SHOP-7");
        cx.simulate_keystrokes("0");
        assert_eq!(selected(cx), "SHOP-1");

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

        // A card's button for an approval the app doesn't hold opens Needs you.
        view.update(cx, |app, cx| {
            app.close_detail(cx);
            app.dashboard_need_decide("missing", crate::needs::model::Act::Approve, cx);
        });
        view.read_with(cx, |app, _| {
            assert_eq!(app.shell.destination, Destination::NeedsYou);
        });
    }
}
