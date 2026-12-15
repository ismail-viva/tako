//! A toast (the design's `.toast`): a short note at the bottom centre that clears itself.

use std::sync::Arc;
use std::time::Duration;

use gpui::{
    App, FontWeight, IntoElement, ParentElement as _, RenderOnce, SharedString, Styled as _,
    Window, div, px,
};

use super::{hsla, pop_shadow};
use crate::theme::Theme;

/// How long a toast stays up.
pub(crate) const TOAST_FOR: Duration = Duration::from_secs(4);

/// What a toast says it's about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ToastKind {
    /// Something finished.
    Success,
    /// Something to know.
    Info,
    /// Something failed.
    Error,
}

/// The toast itself; a screen keeps it in its state and clears it after [`TOAST_FOR`].
#[derive(IntoElement)]
pub(crate) struct Toast {
    theme: Arc<Theme>,
    kind: ToastKind,
    text: SharedString,
}

impl Toast {
    /// A toast saying `text`.
    pub(crate) fn new(theme: &Arc<Theme>, kind: ToastKind, text: impl Into<SharedString>) -> Self {
        Self {
            theme: Arc::clone(theme),
            kind,
            text: text.into(),
        }
    }

    /// Placed at the bottom centre of its (relative) parent, 44 px up.
    pub(crate) fn floating(self) -> impl IntoElement {
        div()
            .absolute()
            .bottom(px(44.0))
            .left_0()
            .right_0()
            .flex()
            .justify_center()
            .child(self)
    }
}

impl RenderOnce for Toast {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let t = &self.theme;
        let dot = match self.kind {
            ToastKind::Success => t.c.green,
            ToastKind::Info => t.c.blue,
            ToastKind::Error => t.c.red,
        };
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .px(px(14.0))
            .py(px(9.0))
            .rounded(px(t.radii.panel + 1.0))
            .bg(hsla(t.c.raised2))
            .shadow(pop_shadow(t.is_dark()))
            .text_size(px(t.sizes.ui))
            .font_weight(FontWeight::MEDIUM)
            .text_color(hsla(t.c.fg))
            .child(div().size(px(8.0)).rounded_full().bg(hsla(dot)))
            .child(self.text)
    }
}
