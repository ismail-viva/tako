//! A board card's face, on the Tasks board: type, key, priority and flags; the title; the
//! stages of a task under way; and why it is where it is, with who is at it.

use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, FontWeight, InteractiveElement as _, IntoElement, Rgba, SharedString,
    StatefulInteractiveElement as _, Styled as _, div, px, rgb,
};

use super::model::Card;
use crate::components::badge::PriorityBadge;
use crate::components::icon::{Icon, path, type_glyph};
use crate::components::strip::Strip;
use crate::components::tooltip::Tooltip;
use crate::components::{hsla, wash};
use crate::live::{Place, Tone};
use crate::selection::SelectText as _;
use crate::theme::Theme;

/// How many strips a card shows before `+N`.
pub(super) const STRIPS: usize = 2;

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

/// A thin progress bar.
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

/// A line's colour.
pub(crate) fn tone_color(t: &Theme, tone: Tone) -> Rgba {
    match tone {
        Tone::Quiet => t.c.fg3,
        Tone::Work => t.c.blue,
        Tone::You => t.c.orange,
        Tone::Ask => t.c.yellow,
        Tone::Bad => t.c.red,
    }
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
    let type_icon = c.task_type.as_ref().map(|ty| {
        let color = hex_color(&ty.color).unwrap_or(col.fg2);
        div()
            .id(SharedString::from(format!("type-{}", c.id)))
            .flex_none()
            .tooltip(Tooltip::text(t, ty.name.clone()))
            .child(Icon::new(type_glyph(&ty.icon), t.readable(color)).size(13.0))
    });
    let head = div()
        .flex()
        .flex_row()
        .flex_none()
        .items_center()
        .gap(px(6.0))
        .h(px(18.0))
        .overflow_hidden()
        .children(type_icon)
        .child(
            div()
                .flex_none()
                .font(t.fonts.mono.clone())
                .text_size(px(12.0))
                .text_color(hsla(col.fg2))
                .child(c.key.clone()),
        )
        .child(PriorityBadge::new(t, u8::try_from(c.priority).unwrap_or(4)))
        .children(
            c.profile
                .as_deref()
                .map(|p| crate::components::badge::ProfileBadge::new(t, p)),
        )
        .child(div().flex_1())
        .when(c.ai && c.place == Place::Backlog, |d| {
            d.child(flag(
                t,
                format!("ai-{}", c.id),
                path::SPARKLES,
                "AI",
                col.violet,
                "Intake set its type, workspaces or agents",
            ))
        })
        .children(
            c.workspaces
                .iter()
                .take(3)
                .map(|w| ws_chip(t, w, t.readable(ws_color(w)))),
        );
    let title = div()
        .flex_none()
        .overflow_hidden()
        .text_size(px(13.0))
        .line_height(px(18.0))
        .font_weight(FontWeight::MEDIUM)
        .text_color(hsla(col.fg))
        .line_clamp(2)
        .child(c.title.clone());
    // A task that waits for you says what for; its stages show once it goes on.
    let strips = (c.place == Place::Running).then(|| {
        let several = c.lines.len() > 1;
        c.lines
            .iter()
            .filter(|l| !l.steps.is_empty())
            .take(STRIPS)
            .enumerate()
            .map(|(i, l)| {
                div()
                    .flex()
                    .flex_none()
                    .flex_row()
                    .items_center()
                    .gap(px(7.0))
                    .when(several && !l.workspace.is_empty(), |d| {
                        d.child(
                            div()
                                .w(px(26.0))
                                .flex_none()
                                .truncate()
                                .font(t.fonts.mono.clone())
                                .text_size(px(10.5))
                                .line_height(px(11.0))
                                .text_color(hsla(t.readable(ws_color(&l.workspace))))
                                .child(l.workspace.clone()),
                        )
                    })
                    .child(Strip::new(t, format!("strip-{}-{i}", c.key), &l.steps))
            })
            .collect::<Vec<_>>()
    });
    let tone = tone_color(t, c.why.tone);
    let why = div()
        .id(SharedString::from(format!("why-{}", c.id)))
        .flex_1()
        .min_w_0()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .text_size(px(12.0))
        .text_color(hsla(tone))
        .tooltip(Tooltip::text(t, c.why.text.clone()))
        .children(
            c.why
                .icon
                .map(|g| div().flex_none().child(Icon::new(g, tone).size(13.0))),
        )
        .child(div().min_w_0().truncate().child(c.why.text.clone()));
    let edge = match c.place {
        _ if selected => hsla(col.accent_fg),
        Place::NeedsYou => wash(
            if c.why.tone == Tone::Bad {
                col.red
            } else {
                col.orange
            },
            0.42,
        ),
        _ => hsla(col.line2),
    };
    div()
        .size_full()
        .py(px(10.0))
        .px(px(12.0))
        .flex()
        .flex_col()
        .gap(px(7.0))
        .rounded(px(10.0))
        .bg(hsla(col.raised))
        .border_1()
        .border_color(edge)
        // The edge's second pixel is outside the card's own, so nothing in it moves.
        .when(selected, |d| {
            d.shadow(vec![gpui::BoxShadow {
                color: hsla(col.accent_fg),
                offset: gpui::point(px(0.0), px(0.0)),
                blur_radius: px(0.0),
                spread_radius: px(1.0),
                inset: false,
            }])
        })
        .child(head)
        .child(title)
        .child(div().flex_1())
        .children(strips.into_iter().flatten())
        .child(
            div()
                .flex()
                .flex_row()
                .flex_none()
                .items_center()
                .gap(px(8.0))
                .h(px(18.0))
                .child(why)
                .child(avatars),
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
