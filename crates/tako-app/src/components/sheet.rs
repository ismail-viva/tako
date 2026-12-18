//! A sheet: a form shown in place, as a page filling the screen's main area (no popup). The
//! caller shows it instead of the main area while it's open and closes it from its buttons.

use std::sync::Arc;

use gpui::{
    AnyElement, App, FontWeight, IntoElement, ParentElement, RenderOnce, SharedString, Styled as _,
    Window, div, prelude::*, px,
};

use super::hsla;
use crate::theme::Theme;

/// A titled form page, filling its parent.
#[derive(IntoElement)]
pub(crate) struct Sheet {
    theme: Arc<Theme>,
    title: SharedString,
    width: f32,
    body: Vec<AnyElement>,
    footer: Vec<AnyElement>,
}

impl Sheet {
    /// A sheet titled `title`, at most 520 wide.
    pub(crate) fn new(theme: &Arc<Theme>, title: impl Into<SharedString>) -> Self {
        Self {
            theme: Arc::clone(theme),
            title: title.into(),
            width: 520.0,
            body: Vec::new(),
            footer: Vec::new(),
        }
    }

    /// Sets the most width.
    #[must_use]
    pub(crate) fn width(mut self, width: f32) -> Self {
        self.width = width;
        self
    }

    /// A button (or anything) in the footer, right-aligned in order.
    #[must_use]
    pub(crate) fn footer(mut self, el: impl IntoElement) -> Self {
        self.footer.push(el.into_any_element());
        self
    }
}

impl ParentElement for Sheet {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.body.extend(elements);
    }
}

impl RenderOnce for Sheet {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let t = &self.theme;
        let c = &t.c;
        div()
            .id("sheet")
            .size_full()
            .overflow_y_scroll()
            .bg(hsla(c.content))
            .text_size(px(t.sizes.ui))
            .text_color(hsla(c.fg))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(10.0))
                    .max_w(px(self.width))
                    .px(px(28.0))
                    .pt(px(22.0))
                    .pb(px(30.0))
                    .child(
                        div()
                            .pb(px(4.0))
                            .text_size(px(16.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(self.title),
                    )
                    .children(self.body)
                    .when(!self.footer.is_empty(), |p| {
                        p.child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .justify_end()
                                .gap(px(8.0))
                                .mt(px(6.0))
                                .pt(px(12.0))
                                .border_t_1()
                                .border_color(hsla(c.line))
                                .children(self.footer),
                        )
                    }),
            )
    }
}
