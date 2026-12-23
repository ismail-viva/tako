//! Small pieces the Agents, Inbox and Needs you screens share: the design's card title
//! (`.ctitle`) with its icon, and a plain card.

use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{AnyElement, FontWeight, IntoElement, SharedString, Styled as _, div, px};

use crate::components::badge::Kbd;
use crate::components::hsla;
use crate::components::icon::{Glyph, Icon};
use crate::selection::SelectText as _;
use crate::theme::Theme;

/// The design's `.ctitle`: a 14px icon, the title (11.5px, semibold, fg2), a dim note and keys
/// at the right.
pub(crate) fn ctitle(
    t: &Arc<Theme>,
    glyph: Glyph,
    title: impl Into<SharedString>,
    note: &str,
    keys: &str,
) -> AnyElement {
    let c = &t.c;
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .mt(px(6.0))
        .text_size(px(11.5))
        .child(Icon::new(glyph, c.fg3).size(14.0))
        .child(
            div()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(hsla(c.fg2))
                .child(title.into()),
        )
        .when(!note.is_empty(), |e| {
            e.child(
                div()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(hsla(c.fg3))
                    .child(note.to_owned()),
            )
        })
        .child(div().flex_1())
        .when(!keys.is_empty(), |e| e.child(Kbd::new(t, keys.to_owned())))
        .into_any_element()
}

/// A plain raised card (the design's `.card`) for a block of controls.
pub(crate) fn section_card(t: &Arc<Theme>) -> gpui::Div {
    div()
        .px(px(16.0))
        .py(px(12.0))
        .rounded(px(t.radii.window))
        .bg(hsla(t.c.raised))
        .border_1()
        .border_color(hsla(t.c.line))
}
