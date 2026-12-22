//! Where a setting's value came from (plan step 11.1), one chip on every screen: Inherited
//! (grey, names the level it came from), AI (violet sparkle, hover gives intake's reason) or
//! Override (accent, with a reset button back to the inherited value).

use std::rc::Rc;
use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    App, ClickEvent, ElementId, FontWeight, InteractiveElement as _, IntoElement, RenderOnce,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, px,
};

use super::icon::{Icon, path};
use super::tooltip::Tooltip;
use super::{hsla, wash};
use crate::selection::SelectText as _;
use crate::theme::Theme;

/// Where a value came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Origin {
    /// Taken from a level above: `global`, `project`, `workspace`, `source`.
    Inherited(SharedString),
    /// Set by the intake agent, with its reason when it gave one.
    Ai(Option<SharedString>),
    /// Set by you here.
    Override,
}

impl Origin {
    /// The chip's words.
    #[must_use]
    pub(crate) fn label(&self) -> SharedString {
        match self {
            Self::Inherited(level) => format!("Inherited · {level}").into(),
            Self::Ai(_) => "AI".into(),
            Self::Override => "Override".into(),
        }
    }
}

type Reset = Rc<dyn Fn(&mut Window, &mut App)>;

/// The chip.
#[derive(IntoElement)]
pub(crate) struct OriginChip {
    theme: Arc<Theme>,
    id: ElementId,
    origin: Origin,
    on_reset: Option<Reset>,
}

impl OriginChip {
    /// A chip for `origin`.
    pub(crate) fn new(theme: &Arc<Theme>, id: impl Into<ElementId>, origin: Origin) -> Self {
        Self {
            theme: Arc::clone(theme),
            id: id.into(),
            origin,
            on_reset: None,
        }
    }

    /// The Override chip's reset button (Backspace does the same on the screens).
    #[must_use]
    pub(crate) fn on_reset(mut self, f: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_reset = Some(Rc::new(f));
        self
    }
}

impl RenderOnce for OriginChip {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let t = &self.theme;
        let c = &t.c;
        let (fg, bg, border, glyph) = match &self.origin {
            Origin::Inherited(_) => (c.fg2, wash(c.gray, 0.14), wash(c.gray, 0.28), path::INHERIT),
            Origin::Ai(_) => (
                c.violet,
                wash(c.violet, 0.14),
                wash(c.violet, 0.34),
                path::SPARKLES,
            ),
            Origin::Override => (
                c.accent_fg,
                hsla(c.accent_soft),
                hsla(c.accent_ring),
                path::PENCIL,
            ),
        };
        let reason = match &self.origin {
            Origin::Ai(Some(r)) => Some(r.clone()),
            Origin::Inherited(level) => Some(format!("Inherited from the {level} setting").into()),
            _ => None,
        };
        let reset = self.on_reset.clone();
        let is_override = self.origin == Origin::Override;
        div()
            .id(self.id.clone())
            .flex()
            .flex_row()
            .flex_none()
            .items_center()
            .gap(px(4.0))
            .h(px(20.0))
            .pl(px(6.0))
            .pr(px(if is_override && reset.is_some() {
                2.0
            } else {
                7.0
            }))
            .rounded(px(10.0))
            .bg(bg)
            .border_1()
            .border_color(border)
            .text_size(px(11.0))
            .font_weight(FontWeight::MEDIUM)
            .text_color(hsla(fg))
            .child(Icon::new(glyph, fg).size(11.0))
            .child(self.origin.label())
            .when_some(reason, |d, r| d.tooltip(Tooltip::text(t, r)))
            .when_some(reset.filter(|_| is_override), |d, reset| {
                d.child(
                    div()
                        .id(ElementId::Name(SharedString::from(format!(
                            "{}-reset",
                            self.id
                        ))))
                        .flex()
                        .items_center()
                        .justify_center()
                        .size(px(16.0))
                        .rounded_full()
                        .cursor_pointer()
                        .hover(|s| s.bg(wash(c.accent, 0.25)))
                        .tooltip(Tooltip::with_shortcut(t, "Reset to inherited", Some("⌫")))
                        .on_click(move |_: &ClickEvent, window, cx| reset(window, cx))
                        .child(Icon::new(path::UNDO, fg).size(10.0)),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_chip_names_where_the_value_came_from() {
        assert_eq!(
            Origin::Inherited("workspace".into()).label().as_ref(),
            "Inherited · workspace"
        );
        assert_eq!(Origin::Ai(None).label().as_ref(), "AI");
        assert_eq!(Origin::Override.label().as_ref(), "Override");
    }
}
