//! A sheet: a modal panel over a scrim, for forms and confirmations. The caller shows it while
//! it's open and closes it from its buttons or a click on the scrim.

use std::sync::Arc;

use gpui::{
    AnyElement, App, ClickEvent, FontWeight, IntoElement, ParentElement, RenderOnce, SharedString,
    Styled as _, Window, div, prelude::*, px,
};

use super::{hsla, pop_shadow};
use crate::theme::Theme;

type OnDismiss = Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

/// A titled panel over a scrim, filling its (relative) parent.
#[derive(IntoElement)]
pub(crate) struct Sheet {
    theme: Arc<Theme>,
    title: SharedString,
    width: f32,
    body: Vec<AnyElement>,
    footer: Vec<AnyElement>,
    on_dismiss: Option<OnDismiss>,
}

impl Sheet {
    /// A sheet titled `title`, 520 wide.
    pub(crate) fn new(theme: &Arc<Theme>, title: impl Into<SharedString>) -> Self {
        Self {
            theme: Arc::clone(theme),
            title: title.into(),
            width: 520.0,
            body: Vec::new(),
            footer: Vec::new(),
            on_dismiss: None,
        }
    }

    /// Sets the width.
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

    /// Called on a click on the scrim.
    #[must_use]
    pub(crate) fn on_dismiss(
        mut self,
        f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_dismiss = Some(Box::new(f));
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
        let mut scrim = div()
            .id("sheet-scrim")
            .absolute()
            .inset_0()
            .bg(hsla(c.scrim))
            .occlude();
        if let Some(f) = self.on_dismiss {
            scrim = scrim.on_click(f);
        }
        let panel = div()
            .id("sheet")
            .occlude()
            .flex()
            .flex_col()
            .w(px(self.width))
            .max_w_full()
            .rounded(px(t.radii.window + 2.0))
            .bg(hsla(c.win))
            .shadow(pop_shadow(t.is_dark()))
            .text_size(px(t.sizes.ui))
            .text_color(hsla(c.fg))
            .child(
                div()
                    .px(px(20.0))
                    .pt(px(18.0))
                    .pb(px(8.0))
                    .text_size(px(15.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(self.title),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(10.0))
                    .px(px(20.0))
                    .pb(px(16.0))
                    .children(self.body),
            )
            .when(!self.footer.is_empty(), |p| {
                p.child(
                    div()
                        .flex()
                        .flex_row()
                        .justify_end()
                        .gap(px(8.0))
                        .px(px(20.0))
                        .py(px(12.0))
                        .border_t_1()
                        .border_color(hsla(c.line))
                        .children(self.footer),
                )
            });
        div()
            .absolute()
            .inset_0()
            .flex()
            .items_start()
            .justify_center()
            .pt(px(80.0))
            .child(scrim)
            .child(panel)
    }
}
