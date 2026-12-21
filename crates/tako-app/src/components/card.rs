//! A card (the design's `.card`): a raised panel with a hairline edge.

use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{AnyElement, App, IntoElement, ParentElement, RenderOnce, Styled as _, Window, div, px};

use super::hsla;
use crate::theme::Theme;

/// A raised panel.
#[derive(IntoElement)]
pub(crate) struct Card {
    theme: Arc<Theme>,
    grow: bool,
    children: Vec<AnyElement>,
}

impl Card {
    /// An empty card.
    pub(crate) fn new(theme: &Arc<Theme>) -> Self {
        Self {
            theme: Arc::clone(theme),
            grow: false,
            children: Vec::new(),
        }
    }

    /// Fills the space it's given.
    #[must_use]
    pub(crate) fn grow(mut self) -> Self {
        self.grow = true;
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
            .border_color(hsla(t.c.line))
            .when(self.grow, |d| d.flex_1())
            .children(self.children)
    }
}
