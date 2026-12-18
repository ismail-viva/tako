//! Small pieces the Agents and Needs you screens share: the design's card title (`.ctitle`) with
//! its icon, a segmented tab bar with a key per tab, and a disabled segmented row.

use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, ClickEvent, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, div, px,
};

use crate::components::badge::Kbd;
use crate::components::hsla;
use crate::components::icon::{Glyph, Icon};
use crate::theme::Theme;

type OnPick = std::rc::Rc<dyn Fn(usize, &mut gpui::Window, &mut gpui::App) + 'static>;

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

/// The design's `.seg` used as a tab list: each tab shows its label and its key.
pub(crate) fn tab_seg(
    t: &Arc<Theme>,
    id: &'static str,
    tabs: &[(&'static str, &'static str)],
    selected: usize,
    on_pick: impl Fn(usize, &mut gpui::Window, &mut gpui::App) + 'static,
) -> AnyElement {
    let c = &t.c;
    let on_pick: OnPick = std::rc::Rc::new(on_pick);
    let mut seg = div()
        .id(id)
        .flex()
        .flex_row()
        .flex_none()
        .p(px(2.0))
        .gap(px(2.0))
        .rounded(px(7.0))
        .bg(hsla(c.raised2))
        .border_1()
        .border_color(hsla(c.line2));
    for (i, (label, key)) in tabs.iter().enumerate() {
        let on = i == selected;
        let f = on_pick.clone();
        seg = seg.child(
            div()
                .id(i)
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .h(px(24.0))
                .px(px(10.0))
                .rounded(px(5.0))
                .text_size(px(12.0))
                .text_color(hsla(if on { c.fg } else { c.fg2 }))
                .when(on, |e| e.bg(hsla(c.content)).shadow_sm())
                .when(!on, |e| e.hover(|s| s.text_color(hsla(c.fg))))
                .cursor_pointer()
                .on_click(move |_: &ClickEvent, w, cx| f(i, w, cx))
                .child(*label)
                .child(Kbd::new(t, *key)),
        );
    }
    seg.into_any_element()
}

/// A segmented row shown but not usable (no field stores it yet): `selected` is lifted.
pub(crate) fn seg_disabled(
    t: &Arc<Theme>,
    options: &[&'static str],
    selected: usize,
) -> AnyElement {
    let c = &t.c;
    let mut seg = div()
        .flex()
        .flex_row()
        .flex_none()
        .p(px(2.0))
        .gap(px(2.0))
        .rounded(px(7.0))
        .bg(hsla(c.raised2))
        .border_1()
        .border_color(hsla(c.line2))
        .opacity(0.55);
    for (i, label) in options.iter().enumerate() {
        let on = i == selected;
        seg = seg.child(
            div()
                .flex()
                .items_center()
                .h(px(22.0))
                .px(px(10.0))
                .rounded(px(5.0))
                .text_size(px(12.0))
                .text_color(hsla(if on { c.fg } else { c.fg2 }))
                .when(on, |e| e.bg(hsla(c.content)).shadow_sm())
                .child(*label),
        );
    }
    seg.into_any_element()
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
