//! A card (the design's `.card`): a raised panel with a hairline edge.

use std::sync::Arc;

use gpui::{
    AnyElement, App, FontWeight, IntoElement, ParentElement, RenderOnce, SharedString, Styled as _,
    Window, div, px,
};

use super::hsla;
use crate::theme::Theme;

/// A raised panel with an optional title.
#[derive(IntoElement)]
pub(crate) struct Card {
    theme: Arc<Theme>,
    title: Option<SharedString>,
    children: Vec<AnyElement>,
}

impl Card {
    /// An empty card.
    pub(crate) fn new(theme: &Arc<Theme>) -> Self {
        Self {
            theme: Arc::clone(theme),
            title: None,
            children: Vec::new(),
        }
    }

    /// A small heading over the content.
    #[must_use]
    pub(crate) fn title(mut self, title: impl Into<SharedString>) -> Self {
        self.title = Some(title.into());
        self
    }
}

impl ParentElement for Card {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for Card {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let t = &self.theme;
        div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .p(px(14.0))
            .rounded(px(t.radii.window))
            .bg(hsla(t.c.raised))
            .border_1()
            .border_color(hsla(t.c.line2))
            .children(self.title.map(|title| {
                div()
                    .text_size(px(t.sizes.small))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(hsla(t.c.fg2))
                    .child(title)
            }))
            .children(self.children)
    }
}
