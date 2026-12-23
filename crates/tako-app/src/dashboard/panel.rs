//! The Dashboard's side panel: a header with the collapse and hide buttons, then Needs you
//! (cards with the asker, options and decision buttons), Open sessions (plain rows) and
//! Activity; collapsed, a rail of icons with counts.

use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, ClickEvent, Context, FontWeight, HighlightStyle, InteractiveElement as _,
    IntoElement, SharedString, StatefulInteractiveElement as _, Styled as _, StyledText, Window,
    div, px,
};

use super::model::{ActivityRow, NeedRow, SessionRow};
use crate::app::TakoApp;
use crate::components::badge::{Kbd, StatusBadge};
use crate::components::button::{Button, ButtonKind};
use crate::components::hsla;
use crate::components::icon::{Glyph, Icon, path};
use crate::components::look::handle;
use crate::components::tooltip::Tooltip;
use crate::needs::model::{Act, buttons};
use crate::refs::{Ref, with_app};
use crate::selection::SelectText as _;
use crate::shell::nav::Destination;
use crate::theme::Theme;

/// Steps the side panel through its modes `n` times (full → icons → hidden → full).
fn cycle_panel(n: usize) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
    with_app(move |app, _: &ClickEvent, cx| {
        for _ in 0..n {
            app.cycle_side_panel(cx);
        }
    })
}

impl TakoApp {
    /// The side panel: Needs you, Open sessions and Activity; an icon rail when collapsed.
    pub(crate) fn dashboard_panel(&self, full: bool) -> AnyElement {
        let t = Arc::clone(&self.theme);
        let m = self.dashboard_model().unwrap_or_default();
        if !full {
            return rail(&t, m.needs.len(), m.sessions.len(), m.activity.len());
        }
        let go_all = crate::shell::actions::key("⌘2", "⌃2");
        let needs: Vec<_> = m.needs.iter().map(|n| self.need_card(n)).collect();
        let sessions: Vec<_> = m.sessions.iter().map(|s| self.session_line(s)).collect();
        let activity: Vec<_> = m.activity.iter().map(|a| self.activity_line(a)).collect();
        div()
            .flex()
            .flex_col()
            .gap(px(22.0))
            .w_full()
            .child(header(&t))
            .child(section(
                &t,
                Head {
                    icon: path::INBOX,
                    name: "Needs you",
                    n: m.needs.len(),
                    more: Some((
                        "dash-open-needs",
                        "Open all",
                        Some(go_all),
                        Destination::NeedsYou,
                    )),
                },
                div().flex().flex_col().gap(px(8.0)).children(needs),
                m.needs.is_empty().then_some("Nothing waiting on you"),
            ))
            .child(section(
                &t,
                Head {
                    icon: path::SESSIONS,
                    name: "Open sessions",
                    n: m.sessions.len(),
                    more: Some((
                        "dash-all-sessions",
                        "All sessions",
                        None,
                        Destination::Sessions,
                    )),
                },
                div().flex().flex_col().gap(px(2.0)).children(sessions),
                m.sessions.is_empty().then_some("No agent is working"),
            ))
            .child(section(
                &t,
                Head {
                    icon: path::ACTIVITY,
                    name: "Activity",
                    n: m.activity.len(),
                    more: None,
                },
                div().flex().flex_col().gap(px(10.0)).children(activity),
                m.activity.is_empty().then_some("Nothing yet"),
            ))
            .into_any_element()
    }

    /// One Needs you card: asker, type pill, task and age; what it asks; its options; buttons.
    fn need_card(&self, n: &NeedRow) -> AnyElement {
        let t = &self.theme;
        let options: Vec<String> = self
            .needs_rows()
            .into_iter()
            .find(|r| r.id == n.id)
            .map(|r| r.options.clone())
            .unwrap_or_default();
        let who = if n.from.is_empty() {
            "Tako"
        } else {
            n.from.as_str()
        };
        let task = Some(n.task.as_str()).filter(|k| !k.is_empty());
        let b = buttons(&n.approval_type);
        let mut acts = vec![(b.primary, Act::Approve, ButtonKind::Primary)];
        acts.extend(
            b.secondary
                .map(|l| (l, Act::Changes, ButtonKind::Secondary)),
        );
        acts.extend(b.reject.map(|l| (l, Act::Reject, ButtonKind::Plain)));
        let id = n.id.clone();
        div()
            .flex()
            .flex_col()
            .px(px(12.0))
            .py(px(10.0))
            .rounded(px(10.0))
            .bg(hsla(t.c.raised))
            .border_1()
            .border_color(hsla(t.c.line))
            .id(SharedString::from(format!("need-card-{}", n.id)))
            .on_click(with_app({
                let id = n.id.clone();
                move |app, e: &ClickEvent, cx| {
                    if e.click_count() > 1 {
                        app.go(Destination::NeedsYou, cx);
                        app.needs.selected = Some(id.clone());
                    }
                }
            }))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .child(self.agent_link(
                        format!("need-agent-{}", n.id),
                        who,
                        task,
                        self.agent_avatar(who, 20.0),
                    ))
                    .child(StatusBadge::new(t, n.kind.clone()).label(n.kind_label))
                    .children(task.map(|key| {
                        self.link(format!("need-task-{}", n.id), Ref::Task(key.to_owned()))
                            .font(t.fonts.mono.clone())
                            .text_size(px(11.5))
                            .text_color(hsla(t.c.fg3))
                            .child(n.task.clone())
                    }))
                    .child(div().flex_1())
                    .child(
                        div()
                            .text_size(px(11.0))
                            .text_color(hsla(t.c.fg3))
                            .child(n.age.clone()),
                    ),
            )
            .child(
                div()
                    .mt(px(7.0))
                    .font_weight(FontWeight::MEDIUM)
                    .line_height(px(18.0))
                    .child(n.title.clone()),
            )
            .when(!options.is_empty(), |d| {
                d.child(
                    div().flex().flex_col().gap(px(3.0)).mt(px(8.0)).children(
                        options
                            .iter()
                            .enumerate()
                            .map(|(i, o)| option(t, &id, i, o)),
                    ),
                )
            })
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .gap(px(6.0))
                    .mt(px(9.0))
                    .children(acts.into_iter().map(|(label, act, kind)| {
                        let id = id.clone();
                        Button::new(t, SharedString::from(format!("need-{id}-{label}")), label)
                            .kind(kind)
                            .on_click(with_app(move |app, _: &ClickEvent, cx| {
                                app.dashboard_need_decide(&id, act, cx)
                            }))
                    })),
            )
            .into_any_element()
    }

    /// Decides the approval `id` from its card; one that needs words, or one that isn't the
    /// oldest of its task, opens in Needs you.
    pub(crate) fn dashboard_need_decide(&mut self, id: &str, act: Act, cx: &mut Context<Self>) {
        let rows = self.needs_rows();
        let Some(task) = rows
            .iter()
            .find(|r| r.id == id)
            .and_then(|r| r.task.clone())
        else {
            self.go(Destination::NeedsYou, cx);
            return;
        };
        let oldest = rows
            .iter()
            .find(|r| r.task.as_deref() == Some(task.as_str()))
            .map(|r| r.id.as_str());
        let at = self
            .dashboard_model()
            .and_then(|m| m.rows().position(|r| r.key == task));
        match at {
            Some(at) if oldest == Some(id) => {
                self.dash_sel = at;
                self.dashboard_decide(act, cx);
            }
            _ => self.needs_open_for(&task, cx),
        }
    }

    /// A question's option, picked from its card: opens it in Needs you with that answer.
    fn dashboard_need_pick(&mut self, id: &str, text: String, cx: &mut Context<Self>) {
        let task = self
            .needs_rows()
            .into_iter()
            .find(|r| r.id == id)
            .and_then(|r| r.task.clone());
        match task {
            Some(task) => self.needs_open_for(&task, cx),
            None => self.go(Destination::NeedsYou, cx),
        }
        self.needs.note = text;
        cx.notify();
    }

    /// A live session as a plain row: 28px avatar, handle and note, status pill.
    fn session_line(&self, s: &SessionRow) -> AnyElement {
        let t = &self.theme;
        self.link(
            format!("dash-session-{}", s.handle),
            Ref::Agent {
                who: s.handle.clone(),
                task: None,
            },
        )
        .flex()
        .flex_row()
        .items_start()
        .gap(px(10.0))
        .w_full()
        .px(px(10.0))
        .py(px(7.0))
        .rounded(px(7.0))
        .child(div().mt(px(1.0)).child(self.agent_avatar(&s.handle, 28.0)))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(1.0))
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .font_weight(FontWeight::MEDIUM)
                        .child(handle(self, &s.handle)),
                )
                .child(
                    div()
                        .truncate()
                        .text_size(px(12.0))
                        .text_color(hsla(t.c.fg2))
                        .child(s.note.clone()),
                ),
        )
        .child(
            div()
                .mt(px(1.0))
                .child(StatusBadge::new(t, s.status.clone())),
        )
        .into_any_element()
    }

    /// One activity line: 18px avatar, who (bold) and what, age.
    fn activity_line(&self, a: &ActivityRow) -> AnyElement {
        let t = &self.theme;
        let id = format!("dash-activity-line-{}", a.seq);
        match &a.task {
            Some(key) => self.link(id, Ref::Task(key.clone())),
            None => div().id(SharedString::from(id)),
        }
        .flex()
        .flex_row()
        .items_start()
        .gap(px(10.0))
        .w_full()
        .text_size(px(12.0))
        .child(self.agent_link(
            format!("dash-activity-{}", a.seq),
            &a.who,
            a.task.as_deref(),
            self.agent_avatar(&a.who, 18.0),
        ))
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
                .line_height(px(18.0))
                .text_color(hsla(t.c.fg3))
                .child(a.age.clone()),
        )
        .into_any_element()
    }
}

/// A section's heading: icon, name, count and an optional link to a full screen.
struct Head {
    icon: Glyph,
    name: &'static str,
    n: usize,
    more: Option<(
        &'static str,
        &'static str,
        Option<&'static str>,
        Destination,
    )>,
}

fn section(t: &Arc<Theme>, h: Head, body: gpui::Div, empty: Option<&str>) -> impl IntoElement {
    let title = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .mb(px(8.0))
        .text_size(px(11.5))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(hsla(t.c.fg2))
        .child(Icon::new(h.icon, t.c.fg3).size(14.0))
        .child(h.name)
        .child(
            div()
                .font_weight(FontWeight::MEDIUM)
                .text_color(hsla(t.c.fg3))
                .child(h.n.to_string()),
        )
        .child(div().flex_1())
        .children(h.more.map(|(id, label, key, to)| {
            let colour = if key.is_some() {
                t.c.fg2
            } else {
                t.c.accent_fg
            };
            div()
                .id(id)
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .px(px(6.0))
                .py(px(2.0))
                .rounded(px(6.0))
                .cursor_pointer()
                .text_size(px(11.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(hsla(colour))
                .hover(|d| d.bg(hsla(t.c.hover)))
                .on_click(with_app(move |app, _: &ClickEvent, cx| app.go(to, cx)))
                .child(label)
                .children(key.map(|k| Kbd::new(t, k)))
        }));
    div()
        .flex()
        .flex_col()
        .w_full()
        .child(title)
        .children(empty.map(|e| {
            div()
                .text_size(px(12.0))
                .text_color(hsla(t.c.fg3))
                .child(e.to_owned())
        }))
        .child(body)
}

/// The panel's header: its title, collapse to icons and hide.
fn header(t: &Arc<Theme>) -> impl IntoElement {
    let side_key = crate::shell::actions::key("⌥⌘B", "Alt+⌃B");
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(2.0))
        .mt(px(-6.0))
        .mb(px(-10.0))
        .mr(px(-8.0))
        .child(
            div()
                .text_size(px(11.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(hsla(t.c.fg3))
                .child("Overview"),
        )
        .child(div().flex_1())
        .child(panel_button(
            t,
            "dash-panel-icons",
            path::FORWARD,
            Tooltip::with_shortcut(t, "Collapse to icons", Some(side_key)),
            1,
        ))
        .child(panel_button(
            t,
            "dash-panel-hide",
            path::SIDE_RIGHT,
            Tooltip::text(t, "Hide the side panel"),
            2,
        ))
}

fn panel_button(
    t: &Arc<Theme>,
    id: &'static str,
    glyph: Glyph,
    tip: impl Fn(&mut Window, &mut App) -> gpui::AnyView + 'static,
    cycles: usize,
) -> impl IntoElement {
    div()
        .id(id)
        .p(px(3.0))
        .rounded(px(5.0))
        .cursor_pointer()
        .hover(|d| d.bg(hsla(t.c.hover)))
        .tooltip(tip)
        .on_click(cycle_panel(cycles))
        .child(Icon::new(glyph, t.c.fg3).size(14.0))
}

/// A question's option as a numbered row (the design's `.opt`).
fn option(t: &Arc<Theme>, id: &str, i: usize, text: &str) -> impl IntoElement {
    let (id, owned) = (id.to_owned(), text.to_owned());
    div()
        .id(SharedString::from(format!("need-{id}-opt-{i}")))
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .px(px(8.0))
        .py(px(5.0))
        .rounded(px(6.0))
        .border_1()
        .border_color(hsla(t.c.line))
        .cursor_pointer()
        .text_size(px(12.0))
        .text_color(hsla(t.c.fg2))
        .hover(|d| d.bg(hsla(t.c.hover)))
        .on_click(with_app(move |app, _: &ClickEvent, cx| {
            app.dashboard_need_pick(&id, owned.clone(), cx)
        }))
        .child(Kbd::new(t, (i + 1).to_string()))
        .child(div().min_w_0().truncate().child(text.to_owned()))
}

/// The collapsed panel: expand, then Needs you, Open sessions and Activity with counts.
fn rail(t: &Arc<Theme>, needs: usize, sessions: usize, activity: usize) -> AnyElement {
    let side_key = crate::shell::actions::key("⌥⌘B", "Alt+⌃B");
    let items = [
        (
            "rail-needs",
            path::INBOX,
            "Needs you",
            needs,
            Destination::NeedsYou,
        ),
        (
            "rail-sessions",
            path::SESSIONS,
            "Open sessions",
            sessions,
            Destination::Sessions,
        ),
        (
            "rail-activity",
            path::ACTIVITY,
            "Activity",
            activity,
            Destination::Activity,
        ),
    ];
    div()
        .flex()
        .flex_col()
        .items_center()
        .gap(px(4.0))
        .child(
            rail_button(t, "rail-expand", path::BACK, 0)
                .tooltip(Tooltip::with_shortcut(
                    t,
                    "Expand the side panel",
                    Some(side_key),
                ))
                .on_click(cycle_panel(2)),
        )
        .child(div().w(px(20.0)).h(px(1.0)).my(px(4.0)).bg(hsla(t.c.line)))
        .children(items.into_iter().map(|(id, glyph, label, n, to)| {
            rail_button(t, id, glyph, n)
                .tooltip(Tooltip::text(t, label))
                .on_click(with_app(move |app, _: &ClickEvent, cx| app.go(to, cx)))
        }))
        .into_any_element()
}

fn rail_button(
    t: &Arc<Theme>,
    id: &'static str,
    glyph: Glyph,
    n: usize,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .relative()
        .size(px(32.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(8.0))
        .cursor_pointer()
        .hover(|d| d.bg(hsla(t.c.hover)))
        .child(Icon::new(glyph, t.c.fg2).size(16.0))
        .when(n > 0, |d| {
            d.child(
                div()
                    .absolute()
                    .top(px(1.0))
                    .right(px(1.0))
                    .min_w(px(14.0))
                    .h(px(14.0))
                    .px(px(3.0))
                    .rounded(px(7.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(hsla(t.c.accent))
                    .text_size(px(9.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(gpui::white())
                    .child(n.to_string()),
            )
        })
}
