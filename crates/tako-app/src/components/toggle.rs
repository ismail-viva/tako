//! A switch (the design's `.sw`): 32 by 19, accent when on.

use std::sync::Arc;

use gpui::{
    App, ElementId, IntoElement, ParentElement as _, RenderOnce, Styled as _, Window, div,
    prelude::*, px,
};

use super::hsla;
use crate::theme::Theme;

type OnToggle = Box<dyn Fn(bool, &mut Window, &mut App) + 'static>;

/// An on/off switch; the caller keeps the value.
#[derive(IntoElement)]
pub(crate) struct Toggle {
    theme: Arc<Theme>,
    id: ElementId,
    on: bool,
    disabled: bool,
    on_toggle: Option<OnToggle>,
}

impl Toggle {
    /// A switch showing `on`.
    pub(crate) fn new(theme: &Arc<Theme>, id: impl Into<ElementId>, on: bool) -> Self {
        Self {
            theme: Arc::clone(theme),
            id: id.into(),
            on,
            disabled: false,
            on_toggle: None,
        }
    }

    /// Greys it out.
    #[must_use]
    pub(crate) fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Called with the new value on click.
    #[must_use]
    pub(crate) fn on_toggle(mut self, f: impl Fn(bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_toggle = Some(Box::new(f));
        self
    }
}

impl RenderOnce for Toggle {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let c = &self.theme.c;
        let on = self.on;
        let knob = div()
            .absolute()
            .top(px(2.0))
            .left(px(if on { 15.0 } else { 2.0 }))
            .size(px(15.0))
            .rounded_full()
            .bg(gpui::white())
            .shadow_sm();
        let mut el = div()
            .id(self.id)
            .relative()
            .flex_none()
            .w(px(32.0))
            .h(px(19.0))
            .rounded(px(10.0))
            .bg(hsla(if on { c.accent } else { c.raised2 }))
            .border_1()
            .border_color(hsla(if on { c.accent } else { c.line2 }))
            .child(knob);
        if self.disabled {
            return el.opacity(0.45);
        }
        if let Some(f) = self.on_toggle {
            el = el.on_click(move |_, w, cx| f(!on, w, cx));
        }
        el
    }
}
