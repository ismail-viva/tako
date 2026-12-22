//! What a screen shows instead of, or over, its content: loading, empty and error states, and
//! the banner while the daemon is away.

use std::sync::Arc;

use gpui::{
    AnyElement, App, FontWeight, InteractiveElement as _, IntoElement, RenderOnce, SharedString,
    Styled as _, Window, div, px,
};

use super::{hsla, wash};
use crate::selection::SelectText as _;
use crate::theme::Theme;

/// Which state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StateKind {
    /// Content is on its way.
    Loading,
    /// Loaded, nothing to show yet.
    Empty,
    /// It failed.
    Error,
}

/// A centred title, detail and optional action.
#[derive(IntoElement)]
pub(crate) struct StateView {
    theme: Arc<Theme>,
    kind: StateKind,
    title: SharedString,
    detail: Option<SharedString>,
    action: Option<AnyElement>,
}

impl StateView {
    /// Content is on its way.
    pub(crate) fn loading(theme: &Arc<Theme>, title: impl Into<SharedString>) -> Self {
        Self::new(theme, StateKind::Loading, title)
    }

    /// Nothing yet, and what to do about it.
    pub(crate) fn empty(
        theme: &Arc<Theme>,
        title: impl Into<SharedString>,
        hint: impl Into<SharedString>,
    ) -> Self {
        Self::new(theme, StateKind::Empty, title).detail(hint)
    }

    /// It failed, and why.
    pub(crate) fn error(
        theme: &Arc<Theme>,
        title: impl Into<SharedString>,
        detail: impl Into<SharedString>,
    ) -> Self {
        Self::new(theme, StateKind::Error, title).detail(detail)
    }

    fn new(theme: &Arc<Theme>, kind: StateKind, title: impl Into<SharedString>) -> Self {
        Self {
            theme: Arc::clone(theme),
            kind,
            title: title.into(),
            detail: None,
            action: None,
        }
    }

    /// A line under the title.
    #[must_use]
    pub(crate) fn detail(mut self, detail: impl Into<SharedString>) -> Self {
        self.detail = Some(detail.into());
        self
    }

    /// A button under the text.
    #[must_use]
    pub(crate) fn action(mut self, el: impl IntoElement) -> Self {
        self.action = Some(el.into_any_element());
        self
    }
}

impl RenderOnce for StateView {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let t = &self.theme;
        let c = &t.c;
        let (mark, title_color) = match self.kind {
            StateKind::Loading => (Some(c.fg3), c.fg2),
            StateKind::Empty => (None, c.fg),
            StateKind::Error => (Some(c.red), c.fg),
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(8.0))
            .p(px(24.0))
            .text_size(px(t.sizes.ui))
            .children(mark.map(|m| div().size(px(10.0)).rounded_full().bg(hsla(m))))
            .child(
                div()
                    .text_size(px(15.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(hsla(title_color))
                    .child(self.title),
            )
            .children(self.detail.map(|d| {
                div()
                    .max_w(px(420.0))
                    .text_center()
                    .text_color(hsla(c.fg2))
                    .child(d)
            }))
            .children(self.action.map(|a| div().pt(px(6.0)).child(a)))
    }
}

/// A full-width note over the content (the daemon is away, takod was stopped).
#[derive(IntoElement)]
pub(crate) struct Banner {
    theme: Arc<Theme>,
    text: SharedString,
    action: Option<AnyElement>,
}

impl Banner {
    /// A banner saying `text`.
    pub(crate) fn new(theme: &Arc<Theme>, text: impl Into<SharedString>) -> Self {
        Self {
            theme: Arc::clone(theme),
            text: text.into(),
            action: None,
        }
    }

    /// A button at the right end.
    #[must_use]
    pub(crate) fn action(mut self, el: impl IntoElement) -> Self {
        self.action = Some(el.into_any_element());
        self
    }
}

impl RenderOnce for Banner {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let t = &self.theme;
        let c = &t.c;
        div()
            .id("banner")
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .w_full()
            .px(px(16.0))
            .py(px(7.0))
            .bg(wash(c.orange, 0.12))
            .border_b_1()
            .border_color(wash(c.orange, 0.35))
            .text_size(px(12.5))
            .text_color(hsla(c.fg))
            .child(div().size(px(8.0)).rounded_full().bg(hsla(c.orange)))
            .child(div().flex_1().child(self.text))
            .children(self.action)
    }
}
