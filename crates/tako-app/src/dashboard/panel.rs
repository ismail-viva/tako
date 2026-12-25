//! The Dashboard's side panel: the agents by what they are doing, then the latest activity;
//! collapsed, a rail of the agents' faces.

use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, ClickEvent, FontWeight, HighlightStyle, InteractiveElement as _, IntoElement,
    ParentElement as _, Rgba, SharedString, StatefulInteractiveElement as _, Styled as _,
    StyledText, div, px,
};

use super::model::{AGENTS_SHOWN, ActivityRow, Doing, Mark, Model, SessionRow};
use super::{counted, more, title};
use crate::app::TakoApp;
use crate::components::icon::{Glyph, Icon, path};
use crate::components::look::handle;
use crate::components::tooltip::Tooltip;
use crate::components::{hsla, wash};
use crate::refs::{Ref, with_app};
use crate::shell::nav::Destination;
use crate::shell::state::PanelMode;
use crate::theme::Theme;

/// The most faces on the rail.
const FACES_SHOWN: usize = 10;

impl TakoApp {
    /// The side panel: Agents and Activity; a rail of faces when collapsed.
    pub(crate) fn dashboard_panel(&self, full: bool) -> AnyElement {
        let t = Arc::clone(&self.theme);
        let m = self.dashboard_model().unwrap_or_default();
        if !full {
            return self.dash_rail(&t, &m);
        }
        let groups = Doing::ALL
            .into_iter()
            .filter_map(|what| self.agent_group(&t, &m, what));
        let last = m.activity.len().saturating_sub(1);
        let activity = m
            .activity
            .iter()
            .enumerate()
            .map(|(i, a)| self.activity_line(a, i < last));
        div()
            .id("dash-panel")
            .size_full()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(22.0))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(
                        counted(&t, path::AGENTS, t.c.fg3, "Agents", m.sessions.len())
                            .child(div().flex_1())
                            .child(panel_button(
                                &t,
                                "dash-panel-icons",
                                path::FORWARD,
                                "Collapse to icons",
                                PanelMode::Icons,
                                self.key_hint("inspector.cycle"),
                            ))
                            .child(panel_button(
                                &t,
                                "dash-panel-hide",
                                path::SIDE_RIGHT,
                                "Hide the side panel",
                                PanelMode::Hidden,
                                self.key_hint("inspector.cycle"),
                            )),
                    )
                    .children(groups)
                    .when(m.sessions.is_empty(), |d| {
                        d.child(nothing(&t, "No agent is working"))
                    }),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(
                        title(&t, path::ACTIVITY, t.c.fg3, "Activity")
                            .mb(px(8.0))
                            .child(div().flex_1())
                            .child(more(
                                &t,
                                "dash-all-activity",
                                "All".to_owned(),
                                Destination::Activity,
                            )),
                    )
                    .children(activity)
                    .when(m.activity.is_empty(), |d| {
                        d.child(nothing(&t, "Nothing yet"))
                    }),
            )
            .into_any_element()
    }

    /// The agents doing `what`, under its name; none when there are none.
    fn agent_group(&self, t: &Arc<Theme>, m: &Model, what: Doing) -> Option<AnyElement> {
        let n = m.doing(what).count();
        if n == 0 {
            return None;
        }
        let rows = m.doing(what).take(AGENTS_SHOWN).map(|s| self.agent_line(s));
        let head = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(7.0))
            .px(px(6.0))
            .pt(px(8.0))
            .pb(px(2.0))
            .text_size(px(11.5))
            .text_color(hsla(t.c.fg2))
            .child(
                div()
                    .size(px(7.0))
                    .rounded_full()
                    .bg(hsla(t.status_color(what.status()))),
            )
            .child(what.label())
            .child(div().text_color(hsla(t.c.fg3)).child(n.to_string()));
        let hidden = n.saturating_sub(AGENTS_SHOWN);
        let group = div()
            .flex()
            .flex_col()
            .child(head)
            .children(rows)
            .when(hidden > 0, |d| {
                d.child(more(
                    t,
                    match what {
                        Doing::Running => "dash-more-running",
                        Doing::Waiting => "dash-more-waiting",
                        Doing::Idle => "dash-more-idle",
                        Doing::Stopped => "dash-more-stopped",
                    },
                    format!("{hidden} more in Sessions"),
                    Destination::Sessions,
                ))
            });
        Some(group.into_any_element())
    }

    /// An agent's face, ringed in the colour of what it is doing.
    fn face(&self, s: &SessionRow, size: f32) -> impl IntoElement {
        div()
            .flex_none()
            .p(px(1.0))
            .rounded_full()
            .border(px(1.5))
            .border_color(hsla(self.theme.status_color(s.doing.status())))
            .child(self.agent_avatar(&s.handle, size).ring(false))
    }

    fn agent_line(&self, s: &SessionRow) -> AnyElement {
        let t = &self.theme;
        self.link(format!("dash-session-{}", s.handle), agent(s))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(10.0))
            .w_full()
            .p(px(6.0))
            .child(self.face(s, 25.0))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .line_height(px(17.0))
                    .child(handle(self, &s.handle))
                    .child(
                        div()
                            .truncate()
                            .text_size(px(12.0))
                            .text_color(hsla(t.c.fg3))
                            .child(s.note.clone()),
                    ),
            )
            .child(
                div()
                    .flex_none()
                    .text_size(px(12.0))
                    .text_color(hsla(t.c.fg3))
                    .child(s.age.clone()),
            )
            .into_any_element()
    }

    /// One activity line: what it is about as an icon, who and what, and how long ago; `joined`
    /// to the one under it.
    fn activity_line(&self, a: &ActivityRow, joined: bool) -> AnyElement {
        let t = &self.theme;
        let (icon, c) = look(t, &a.mark);
        let id = format!("dash-activity-{}", a.seq);
        match &a.task {
            Some(key) => self.link(id, Ref::Task(key.clone())),
            None => div().id(SharedString::from(id)),
        }
        .flex()
        .flex_row()
        .gap(px(10.0))
        .w_full()
        .text_size(px(12.0))
        .line_height(px(18.0))
        .child(
            div()
                .w(px(22.0))
                .flex_none()
                .flex()
                .flex_col()
                .items_center()
                .child(
                    div()
                        .size(px(22.0))
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_full()
                        .bg(wash(c, 0.14))
                        .child(Icon::new(icon, c).size(12.0)),
                )
                .when(joined, |d| {
                    d.child(div().w(px(1.0)).flex_1().min_h(px(8.0)).bg(hsla(t.c.line2)))
                }),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .pt(px(2.0))
                .pb(px(12.0))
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
                .pt(px(2.0))
                .text_color(hsla(t.c.fg3))
                .child(a.age.clone()),
        )
        .into_any_element()
    }

    /// The collapsed panel: a button that opens it, then the agents' faces.
    fn dash_rail(&self, t: &Arc<Theme>, m: &Model) -> AnyElement {
        let side_key = self.keys_of("inspector.cycle");
        let faces = Doing::ALL
            .into_iter()
            .flat_map(|what| m.doing(what))
            .take(FACES_SHOWN)
            .map(|s| {
                self.link(format!("dash-face-{}", s.handle), agent(s))
                    .rounded_full()
                    .tooltip(Tooltip::text(
                        t,
                        format!("{}: {}", s.handle, s.doing.label().to_lowercase()),
                    ))
                    .child(self.face(s, 25.0))
            });
        div()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(6.0))
            .child(
                div()
                    .id("rail-expand")
                    .debug_selector(|| "rail-expand".into())
                    .p(px(6.0))
                    .rounded(px(6.0))
                    .cursor_pointer()
                    .hover(|d| d.bg(hsla(t.c.hover)))
                    .tooltip(Tooltip::with_shortcut(
                        t,
                        "Open the side panel",
                        Some(side_key),
                    ))
                    .on_click(with_app(|app: &mut Self, _: &ClickEvent, cx| {
                        app.dash.panel_open = true;
                        app.set_side_panel(PanelMode::Full, cx);
                    }))
                    .child(Icon::new(path::BACK, t.c.fg3).size(16.0)),
            )
            .child(div().w(px(20.0)).h(px(1.0)).bg(hsla(t.c.line2)))
            .children(faces)
            .into_any_element()
    }
}

fn agent(s: &SessionRow) -> Ref {
    Ref::Agent {
        who: s.handle.clone(),
        task: None,
    }
}

/// An activity line's icon and colour.
fn look(t: &Theme, mark: &Mark) -> (Glyph, Rgba) {
    let c = &t.c;
    match mark {
        Mark::Status(to) => {
            let icon = match to.as_str() {
                "done" | "completed" | "passed" => path::CHECK,
                "blocked" | "failed" | "error" => path::ALERT,
                "in_progress" | "running" | "starting" => path::PLAY,
                "awaiting_approval" | "waiting_approval" => path::INBOX,
                "interrupted" => path::PAUSE,
                _ => path::ARROW_RIGHT,
            };
            (icon, t.status_color(to))
        }
        Mark::Asked => (path::QUESTION, c.orange),
        Mark::Answered => (path::CHECK, c.green),
        Mark::Made => (path::PLUS, c.accent_fg),
        Mark::Message => (path::MESSAGE, c.violet),
        Mark::Other => (path::DOT, c.fg3),
    }
}

fn nothing(t: &Theme, s: &'static str) -> impl IntoElement {
    div()
        .pt(px(6.0))
        .text_size(px(12.0))
        .text_color(hsla(t.c.fg3))
        .child(s)
}

/// A button in the panel's head that puts the panel in `mode`.
fn panel_button(
    t: &Arc<Theme>,
    id: &'static str,
    glyph: Glyph,
    tip: &'static str,
    mode: PanelMode,
    side_key: Option<String>,
) -> impl IntoElement {
    div()
        .id(id)
        .debug_selector(move || id.into())
        .p(px(3.0))
        .rounded(px(5.0))
        .cursor_pointer()
        .hover(|d| d.bg(hsla(t.c.hover)))
        .tooltip(Tooltip::with_shortcut(t, tip, side_key))
        .on_click(with_app(move |app: &mut TakoApp, _: &ClickEvent, cx| {
            app.dash.panel_open = false;
            // In a window that folds the panel by itself, folding it again is enough.
            if mode == PanelMode::Icons && app.dash.folded {
                cx.notify();
            } else {
                app.set_side_panel(mode, cx);
            }
        }))
        .child(Icon::new(glyph, t.c.fg3).size(14.0))
}
