//! Buttons: plain (the design's `.btn`), primary (accent fill), secondary (raised with a line)
//! and danger.

use std::sync::Arc;

use gpui::{
    App, ClickEvent, ElementId, FontWeight, IntoElement, ParentElement as _, RenderOnce,
    SharedString, Styled as _, Window, div, prelude::*, px,
};

use super::{hsla, wash};
use crate::theme::{Theme, ink_on};

/// How a button looks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ButtonKind {
    /// Text only; washes on hover (toolbar and inline actions).
    Plain,
    /// The one main action: accent fill, text that reads on it.
    Primary,
    /// A second action: raised fill with a line.
    Secondary,
    /// Destroys something: red text on a red wash.
    Danger,
}

type OnClick = Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

/// A push button.
#[derive(IntoElement)]
pub(crate) struct Button {
    theme: Arc<Theme>,
    id: ElementId,
    label: SharedString,
    kind: ButtonKind,
    disabled: bool,
    shortcut: Option<SharedString>,
    icon: Option<super::icon::Glyph>,
    height: Option<f32>,
    grow: bool,
    icon_only: bool,
    on_click: Option<OnClick>,
}

impl Button {
    /// A plain button.
    pub(crate) fn new(
        theme: &Arc<Theme>,
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
    ) -> Self {
        Self {
            theme: Arc::clone(theme),
            id: id.into(),
            label: label.into(),
            kind: ButtonKind::Plain,
            disabled: false,
            shortcut: None,
            icon: None,
            height: None,
            grow: false,
            icon_only: false,
            on_click: None,
        }
    }

    /// Sets the look.
    #[must_use]
    pub(crate) fn kind(mut self, kind: ButtonKind) -> Self {
        self.kind = kind;
        self
    }

    /// Greys it out and ignores clicks.
    #[must_use]
    pub(crate) fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Shows a shortcut keycap after the label.
    #[must_use]
    pub(crate) fn shortcut(mut self, keys: impl Into<SharedString>) -> Self {
        let keys = keys.into();
        // A command without keys shows none.
        self.shortcut = (!keys.is_empty()).then_some(keys);
        self
    }

    /// Shows an icon before the label.
    #[must_use]
    pub(crate) fn icon(mut self, glyph: super::icon::Glyph) -> Self {
        self.icon = Some(glyph);
        self
    }

    /// Another height than the usual one, in pixels.
    #[must_use]
    pub(crate) fn height(mut self, height: Option<f32>) -> Self {
        self.height = height;
        self
    }

    /// Leaves the label to the screen reader: the icon says it.
    #[must_use]
    pub(crate) fn icon_only(mut self) -> Self {
        self.icon_only = true;
        self
    }

    /// Takes the room that is left in its row, its label in the middle.
    #[must_use]
    pub(crate) fn grow(mut self, grow: bool) -> Self {
        self.grow = grow;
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

impl RenderOnce for Button {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let t = &self.theme;
        let c = &t.c;
        let kind = self.kind;
        let (bg, fg, border, hover) = match kind {
            ButtonKind::Plain => (None, c.fg, None, hsla(c.hover)),
            ButtonKind::Primary => (Some(hsla(c.accent)), ink_on(c.accent), None, hsla(c.accent)),
            ButtonKind::Secondary => (
                Some(hsla(c.raised2)),
                c.fg,
                Some(hsla(c.line2)),
                hsla(c.sel),
            ),
            ButtonKind::Danger => (Some(wash(c.red, 0.15)), c.red, None, wash(c.red, 0.24)),
        };
        let mut el = div()
            .id(self.id)
            .role(gpui::Role::Button)
            .aria_label(self.label.clone())
            .when_some(self.shortcut.clone(), |d, keys| d.aria_keyshortcuts(keys))
            .flex()
            .flex_row()
            .flex_none()
            .items_center()
            .gap(px(6.0))
            .px(px(10.0))
            .h(px(self.height.unwrap_or(26.0)))
            .rounded(px(t.radii.control - 1.0))
            .text_size(px(t.sizes.ui))
            .font_weight(if kind == ButtonKind::Plain {
                FontWeight::NORMAL
            } else {
                FontWeight::MEDIUM
            })
            .text_color(hsla(fg))
            .children(self.icon.map(|g| super::icon::Icon::new(g, fg).size(14.0)))
            .children((!self.icon_only).then_some(self.label));
        if self.grow {
            el = el.flex_auto().justify_center();
        }
        if let Some(bg) = bg {
            el = el.bg(bg);
        }
        if let Some(b) = border {
            el = el.border_1().border_color(b);
        }
        if let Some(keys) = self.shortcut {
            el = if kind == ButtonKind::Primary {
                // The design's keycap on the accent: the text on a wash of its colour.
                el.child(
                    div()
                        .px(px(5.0))
                        .rounded(px(4.0))
                        .bg(wash(fg, 0.2))
                        .font(t.fonts.mono.clone())
                        .text_size(px(10.5))
                        .child(keys),
                )
            } else {
                el.child(super::badge::Kbd::new(t, keys))
            };
        }
        if self.disabled {
            return el.opacity(0.45);
        }
        el = el.hover(move |s| {
            if kind == ButtonKind::Primary {
                s.opacity(0.88)
            } else {
                s.bg(hover)
            }
        });
        if let Some(f) = self.on_click {
            el = el.on_click(f);
        }
        el
    }
}
