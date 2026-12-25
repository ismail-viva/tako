//! The latest activity on the Dashboard: a few lines, the rest on Activity.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, FontWeight, HighlightStyle, InteractiveElement as _, IntoElement,
    ParentElement as _, Rgba, SharedString, Styled as _, StyledText, div, px,
};

use super::model::{ActivityRow, Mark, Model};
use super::{more, title};
use crate::app::TakoApp;
use crate::components::icon::{Glyph, Icon, path};
use crate::components::{hsla, wash};
use crate::refs::Ref;
use crate::shell::nav::Destination;
use crate::theme::Theme;
use crate::usage::card;

/// How many lines it has.
const SHOWN: usize = 6;

impl TakoApp {
    /// What happened last.
    pub(super) fn dash_activity(&self, m: &Model) -> AnyElement {
        let t = &self.theme;
        let last = m.activity.len().min(SHOWN).saturating_sub(1);
        let lines = m
            .activity
            .iter()
            .take(SHOWN)
            .enumerate()
            .map(|(i, a)| self.activity_line(a, i < last));
        card(t)
            .px(px(14.0))
            .pt(px(12.0))
            .pb(px(4.0))
            .child(
                title(t, path::ACTIVITY, t.c.fg3, "Latest")
                    .mb(px(10.0))
                    .child(div().flex_1())
                    .child(more(
                        t,
                        "dash-all-activity",
                        "All in Activity".to_owned(),
                        Destination::Activity,
                    )),
            )
            .children(lines)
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
