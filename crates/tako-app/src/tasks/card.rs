//! A board card's face (step 11.1), on the Tasks board: type icon, key,
//! priority and flags (AI, waits on another task, needs your answer); the title; one chip per
//! workspace track with its stage and a small progress line; the overall progress bar; agents,
//! the card line and its age.

use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, FontWeight, InteractiveElement as _, IntoElement, Rgba, SharedString,
    StatefulInteractiveElement as _, Styled as _, div, px, rgb,
};

use super::model::{Card, Track};
use crate::components::badge::PriorityBadge;
use crate::components::icon::{Icon, path, type_glyph};
use crate::components::tooltip::Tooltip;
use crate::components::{hsla, wash};
use crate::selection::SelectText as _;
use crate::theme::Theme;

/// How many track chips a card shows before `+N`.
const MAX_TRACKS: usize = 3;

/// `#RRGGBB` as a colour.
#[must_use]
pub(crate) fn hex_color(s: &str) -> Option<Rgba> {
    let hex = s.strip_prefix('#')?;
    (hex.len() == 6)
        .then(|| u32::from_str_radix(hex, 16).ok())
        .flatten()
        .map(rgb)
}

/// A workspace's code as a chip in its colour (the design's `.wchip`).
pub(crate) fn ws_chip(t: &Theme, code: &str, color: Rgba) -> gpui::Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .h(px(18.0))
        .px(px(6.0))
        .rounded(px(4.0))
        .bg(wash(color, 0.15))
        .font(t.fonts.mono.clone())
        .text_size(px(11.0))
        .font_weight(FontWeight::MEDIUM)
        .text_color(hsla(color))
        .child(code.to_owned())
}

/// One workspace track: code, stage, and its progress as a line along the bottom.
fn track_chip(t: &Arc<Theme>, id: &str, tr: &Track, color: Rgba) -> AnyElement {
    let c = &t.c;
    let tone = match tr.status.as_str() {
        "failed" | "blocked" => c.red,
        "done" => c.green,
        "waiting" | "pending" => c.fg3,
        _ => color,
    };
    #[allow(clippy::cast_precision_loss)]
    let share = tr.progress.min(100) as f32 / 100.0;
    div()
        .id(SharedString::from(format!("track-{id}-{}", tr.workspace)))
        .relative()
        .flex()
        .flex_row()
        .flex_none()
        .items_center()
        .gap(px(5.0))
        .h(px(20.0))
        .pl(px(6.0))
        .pr(px(7.0))
        .rounded(px(5.0))
        .overflow_hidden()
        .bg(wash(color, 0.10))
        .border_1()
        .border_color(wash(color, 0.26))
        .tooltip(Tooltip::text(
            t,
            format!("{}: {} · {}%", tr.workspace, tr.stage, tr.progress),
        ))
        .child(
            div()
                .font(t.fonts.mono.clone())
                .text_size(px(10.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(hsla(color))
                .child(tr.workspace.clone()),
        )
        .child(
            div()
                .text_size(px(11.0))
                .text_color(hsla(if tone == color { c.fg2 } else { tone }))
                .child(tr.stage.clone()),
        )
        .child(
            div()
                .absolute()
                .bottom_0()
                .left_0()
                .w(gpui::relative(share))
                .h(px(2.0))
                .bg(hsla(tone)),
        )
        .into_any_element()
}

/// A small flag pill: icon and word in one colour.
fn flag(
    t: &Arc<Theme>,
    id: String,
    glyph: crate::components::icon::Glyph,
    word: &str,
    color: Rgba,
    tip: &str,
) -> AnyElement {
    div()
        .id(SharedString::from(id))
        .flex()
        .flex_row()
        .flex_none()
        .items_center()
        .gap(px(3.0))
        .h(px(17.0))
        .px(px(5.0))
        .rounded(px(8.0))
        .bg(wash(color, 0.14))
        .text_size(px(10.5))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(hsla(color))
        .tooltip(Tooltip::text(t, tip.to_owned()))
        .child(Icon::new(glyph, color).size(10.5))
        .when(!word.is_empty(), |d| d.child(word.to_owned()))
        .into_any_element()
}

/// The overall progress bar (the design's `.kprog`).
pub(crate) fn progress_bar(t: &Theme, percent: u32, color: Rgba) -> gpui::Div {
    #[allow(clippy::cast_precision_loss)]
    let share = percent.min(100) as f32 / 100.0;
    div()
        .w_full()
        .flex_none()
        .h(px(3.0))
        .rounded(px(2.0))
        .bg(hsla(t.c.raised2))
        .overflow_hidden()
        .child(
            div()
                .w(gpui::relative(share))
                .h_full()
                .rounded(px(2.0))
                .bg(hsla(color)),
        )
}

/// The card's face. `ws_color` gives a workspace code's colour; `avatars` is the agents row.
pub(crate) fn card_face(
    t: &Arc<Theme>,
    c: &Card,
    selected: bool,
    ws_color: &dyn Fn(&str) -> Rgba,
    avatars: AnyElement,
) -> gpui::Div {
    let col = &t.c;
    let has_tracks = !c.tracks.is_empty();
    let title = div()
        .flex_none()
        .overflow_hidden()
        .text_size(px(12.5))
        .line_height(px(17.0))
        .font_weight(FontWeight::MEDIUM)
        .text_color(hsla(col.fg))
        .map(|d| {
            if has_tracks && c.progress.is_some() {
                d.truncate()
            } else {
                d.line_clamp(2)
            }
        })
        .child(c.title.clone());
    let type_icon = c.task_type.as_ref().map(|ty| {
        let color = hex_color(&ty.color).unwrap_or(col.fg2);
        div()
            .id(SharedString::from(format!("type-{}", c.id)))
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(18.0))
            .rounded(px(5.0))
            .bg(wash(color, 0.16))
            .tooltip(Tooltip::text(t, ty.name.clone()))
            .child(Icon::new(type_glyph(&ty.icon), color).size(12.0))
    });
    let mut head = div()
        .flex()
        .flex_row()
        .flex_none()
        .items_center()
        .gap(px(6.0))
        .h(px(18.0))
        .children(type_icon)
        .child(
            div()
                .font(t.fonts.mono.clone())
                .text_size(px(11.5))
                .text_color(hsla(col.fg3))
                .child(c.key.clone()),
        )
        .child(PriorityBadge::new(t, u8::try_from(c.priority).unwrap_or(4)))
        .children(
            c.profile
                .as_deref()
                .map(|p| crate::components::badge::ProfileBadge::new(t, p)),
        )
        .child(div().flex_1());
    if c.needs_answer {
        head = head.child(flag(
            t,
            format!("ask-{}", c.id),
            path::QUESTION,
            "",
            col.orange,
            "An agent asked a question only you can answer",
        ));
    }
    if c.waiting {
        head = head.child(flag(
            t,
            format!("lock-{}", c.id),
            path::LOCK,
            "",
            col.fg2,
            "Waits for another task to finish",
        ));
    }
    if c.ai {
        head = head.child(flag(
            t,
            format!("ai-{}", c.id),
            path::SPARKLES,
            "AI",
            col.violet,
            "Intake set its type, workspaces or agents",
        ));
    }
    if !has_tracks {
        head = head.children(
            c.workspaces
                .iter()
                .take(3)
                .map(|w| ws_chip(t, w, ws_color(w))),
        );
    }
    let tracks = has_tracks.then(|| {
        // Three fit; past that, two and a count.
        let shown = if c.tracks.len() > MAX_TRACKS {
            MAX_TRACKS - 1
        } else {
            MAX_TRACKS
        };
        let more = c.tracks.len().saturating_sub(shown);
        div()
            .flex()
            .flex_row()
            .flex_none()
            .items_center()
            .gap(px(5.0))
            .overflow_hidden()
            .children(
                c.tracks
                    .iter()
                    .take(shown)
                    .map(|tr| track_chip(t, &c.id, tr, ws_color(&tr.workspace))),
            )
            .when(more > 0, |d| {
                d.child(
                    div()
                        .text_size(px(11.0))
                        .text_color(hsla(col.fg3))
                        .child(format!("+{more}")),
                )
            })
    });
    let bar_color = t.lifecycle_color(&c.lifecycle);
    div()
        .size_full()
        .pt(px(9.0))
        .px(px(10.0))
        .pb(px(9.0))
        .flex()
        .flex_col()
        .gap(px(7.0))
        .rounded(px(9.0))
        .bg(hsla(col.content))
        .border_1()
        .shadow_sm()
        .border_color(hsla(if selected { col.accent_fg } else { col.line2 }))
        .when(selected, |d| d.border_2())
        .hover(|d| d.shadow_md())
        .child(head)
        .child(title)
        .children(tracks)
        .children(c.progress.map(|p| progress_bar(t, p, bar_color)))
        .child(div().flex_1())
        .child(
            div()
                .flex()
                .flex_row()
                .flex_none()
                .items_center()
                .gap(px(8.0))
                .h(px(20.0))
                .child(avatars)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(px(11.5))
                        .text_color(hsla(if c.needs_answer { col.orange } else { col.fg2 }))
                        .child(c.meta.clone()),
                )
                .child(
                    div()
                        .flex_none()
                        .text_size(px(11.0))
                        .text_color(hsla(col.fg3))
                        .child(c.age.clone()),
                ),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn type_colours_parse() {
        assert_eq!(hex_color("#ff0000"), Some(rgb(0x00ff_0000)));
        assert_eq!(hex_color("ff0000"), None);
        assert_eq!(hex_color("#ff00"), None);
        assert_eq!(hex_color("#gg0000"), None);
    }
}
