//! A tooltip: a small raised label, built as a view for GPUI's `.tooltip(...)`.

use std::sync::Arc;

use gpui::{
    AnyView, App, AppContext as _, Context, IntoElement, ParentElement as _, Render, SharedString,
    Styled as _, Window, div, px,
};

use super::{badge::Kbd, hsla, pop_shadow};
use crate::theme::Theme;

/// A tooltip's content: text and an optional shortcut.
pub(crate) struct Tooltip {
    theme: Arc<Theme>,
    text: SharedString,
    shortcut: Option<SharedString>,
}

impl Tooltip {
    /// For `.tooltip(Tooltip::text(&theme, "…"))`.
    pub(crate) fn text(
        theme: &Arc<Theme>,
        text: impl Into<SharedString>,
    ) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
        Self::with_shortcut(theme, text, None::<SharedString>)
    }

    /// For `.tooltip(...)`, with a shortcut keycap.
    pub(crate) fn with_shortcut(
        theme: &Arc<Theme>,
        text: impl Into<SharedString>,
        shortcut: Option<impl Into<SharedString>>,
    ) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
        let theme = Arc::clone(theme);
        let text = text.into();
        let shortcut = shortcut.map(Into::into);
        move |_, cx| {
            cx.new(|_| Self {
                theme: Arc::clone(&theme),
                text: text.clone(),
                shortcut: shortcut.clone(),
            })
            .into()
        }
    }

    /// The label itself, for the gallery (a tooltip only shows on hover).
    pub(crate) fn element(&self) -> impl IntoElement {
        let t = &self.theme;
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.0))
            .px(px(8.0))
            .py(px(4.0))
            .rounded(px(t.radii.control - 1.0))
            .bg(hsla(t.c.raised2))
            .shadow(pop_shadow(t.is_dark()))
            .text_size(px(12.0))
            .text_color(hsla(t.c.fg))
            .child(self.text.clone())
            .children(self.shortcut.clone().map(|k| Kbd::new(t, k)))
    }

    /// A tooltip value for drawing in place.
    pub(crate) fn preview(theme: &Arc<Theme>, text: &str, shortcut: Option<&str>) -> Self {
        Self {
            theme: Arc::clone(theme),
            text: text.to_owned().into(),
            shortcut: shortcut.map(|s| s.to_owned().into()),
        }
    }
}

impl Render for Tooltip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().pl(px(4.0)).pt(px(6.0)).child(self.element())
    }
}
