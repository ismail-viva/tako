//! A list row (the design's `.row`): 36 high, washes on hover, accent-outlined when selected.

use std::sync::Arc;

use gpui::{
    AnyElement, App, ClickEvent, ElementId, IntoElement, ParentElement as _, RenderOnce,
    SharedString, Styled as _, Window, div, prelude::*, px,
};

use super::hsla;
use crate::theme::Theme;

type OnClick = Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

/// A row: an optional leading element, a title, an optional detail line, and trailing
/// elements pushed to the right.
#[derive(IntoElement)]
pub(crate) struct ListRow {
    theme: Arc<Theme>,
    id: ElementId,
    leading: Option<AnyElement>,
    title: SharedString,
    detail: Option<SharedString>,
    trailing: Vec<AnyElement>,
    selected: bool,
    on_click: Option<OnClick>,
}

impl ListRow {
    /// A row titled `title`.
    pub(crate) fn new(
        theme: &Arc<Theme>,
        id: impl Into<ElementId>,
        title: impl Into<SharedString>,
    ) -> Self {
        Self {
            theme: Arc::clone(theme),
            id: id.into(),
            leading: None,
            title: title.into(),
            detail: None,
            trailing: Vec::new(),
            selected: false,
            on_click: None,
        }
    }

    /// An avatar, icon or dot before the title.
    #[must_use]
    pub(crate) fn leading(mut self, el: impl IntoElement) -> Self {
        self.leading = Some(el.into_any_element());
        self
    }

    /// A secondary line under the title.
    #[must_use]
    pub(crate) fn detail(mut self, detail: impl Into<SharedString>) -> Self {
        self.detail = Some(detail.into());
        self
    }

    /// An element on the right (badges, times); call again for more.
    #[must_use]
    pub(crate) fn trailing(mut self, el: impl IntoElement) -> Self {
        self.trailing.push(el.into_any_element());
        self
    }

    /// Marks the row selected.
    #[must_use]
    pub(crate) fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    /// Runs `f` on click.
    #[must_use]
    pub(crate) fn on_click(
        mut self,
        f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Box::new(f));
        self
    }
}

impl RenderOnce for ListRow {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let t = &self.theme;
        let c = &t.c;
        let text = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .child(div().truncate().text_color(hsla(c.fg)).child(self.title))
            .children(self.detail.map(|d| {
                div()
                    .truncate()
                    .text_size(px(12.0))
                    .text_color(hsla(c.fg2))
                    .child(d)
            }));
        let mut el = div()
            .id(self.id)
            .flex()
            .flex_row()
            .items_center()
            .gap(px(10.0))
            .w_full()
            .min_h(px(36.0))
            .px(px(12.0))
            .py(px(4.0))
            .rounded(px(t.radii.control))
            .text_size(px(t.sizes.ui))
            .children(self.leading)
            .child(text)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_none()
                    .items_center()
                    .gap(px(8.0))
                    .children(self.trailing),
            );
        if self.selected {
            el = el
                .bg(hsla(c.accent_soft))
                .border_1()
                .border_color(hsla(c.accent_ring));
        } else {
            el = el.hover(|s| s.bg(hsla(c.hover)));
        }
        if let Some(f) = self.on_click {
            el = el.on_click(f);
        }
        el
    }
}
