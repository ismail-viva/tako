//! A menu panel (the design's `.menu` and `.mi`): items with an optional shortcut, separators,
//! and red danger items; the highlighted item is filled with the accent. The caller places it
//! (with `anchored` for a popup) and closes it.

use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    App, IntoElement, ParentElement as _, RenderOnce, SharedString, Styled as _, Window, div,
    prelude::*, px,
};

use super::{hsla, pop_shadow};
use crate::theme::Theme;

type OnPick = Rc<dyn Fn(usize, &mut Window, &mut App) + 'static>;

/// One entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum MenuItem {
    /// An action, with an optional shortcut.
    Action {
        /// The label.
        label: SharedString,
        /// A shortcut shown on the right.
        shortcut: Option<SharedString>,
        /// Red (deletes or stops something).
        danger: bool,
    },
    /// A line between groups.
    Separator,
}

impl MenuItem {
    /// An action.
    pub(crate) fn action(label: impl Into<SharedString>) -> Self {
        Self::Action {
            label: label.into(),
            shortcut: None,
            danger: false,
        }
    }

    /// An action with a shortcut.
    pub(crate) fn with_shortcut(
        label: impl Into<SharedString>,
        keys: impl Into<SharedString>,
    ) -> Self {
        Self::Action {
            label: label.into(),
            shortcut: Some(keys.into()),
            danger: false,
        }
    }

    /// A red action.
    pub(crate) fn danger(label: impl Into<SharedString>) -> Self {
        Self::Action {
            label: label.into(),
            shortcut: None,
            danger: true,
        }
    }
}

/// The menu's panel.
#[derive(IntoElement)]
pub(crate) struct Menu {
    theme: Arc<Theme>,
    items: Vec<MenuItem>,
    highlighted: Option<usize>,
    on_pick: Option<OnPick>,
}

impl Menu {
    /// A menu of `items`.
    pub(crate) fn new(theme: &Arc<Theme>, items: Vec<MenuItem>) -> Self {
        Self {
            theme: Arc::clone(theme),
            items,
            highlighted: None,
            on_pick: None,
        }
    }

    /// Fills item `i` with the accent (keyboard selection); the mouse highlights on hover.
    #[must_use]
    pub(crate) fn highlighted(mut self, i: Option<usize>) -> Self {
        self.highlighted = i;
        self
    }

    /// Called with the item's index on click.
    #[must_use]
    pub(crate) fn on_pick(mut self, f: impl Fn(usize, &mut Window, &mut App) + 'static) -> Self {
        self.on_pick = Some(Rc::new(f));
        self
    }
}

impl RenderOnce for Menu {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let t = &self.theme;
        let c = t.c;
        let rows = self
            .items
            .into_iter()
            .enumerate()
            .map(|(i, item)| match item {
                MenuItem::Separator => div()
                    .id(i)
                    .h(px(1.0))
                    .mx(px(8.0))
                    .my(px(4.0))
                    .bg(hsla(c.line2))
                    .into_any_element(),
                MenuItem::Action {
                    label,
                    shortcut,
                    danger,
                } => {
                    let on = self.highlighted == Some(i);
                    let fg = if on {
                        gpui::white()
                    } else if danger {
                        hsla(c.red)
                    } else {
                        hsla(c.fg)
                    };
                    let mut row = div()
                        .id(i)
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(9.0))
                        .px(px(8.0))
                        .py(px(5.0))
                        .rounded(px(5.0))
                        .text_color(fg)
                        .child(div().flex_1().child(label))
                        .children(shortcut.map(|k| {
                            div()
                                .font(t.fonts.mono.clone())
                                .text_size(px(11.0))
                                .text_color(if on {
                                    gpui::white().opacity(0.8)
                                } else {
                                    hsla(c.fg3)
                                })
                                .child(k)
                        }))
                        .hover(move |s| s.bg(hsla(c.accent)).text_color(gpui::white()));
                    if on {
                        row = row.bg(hsla(c.accent));
                    }
                    if let Some(f) = self.on_pick.clone() {
                        row = row.on_click(move |_, w, cx| f(i, w, cx));
                    }
                    row.into_any_element()
                }
            });
        div()
            .flex()
            .flex_col()
            .min_w(px(230.0))
            .p(px(5.0))
            .rounded(px(t.radii.panel + 1.0))
            .bg(hsla(c.raised2))
            .shadow(pop_shadow(t.is_dark()))
            .text_size(px(t.sizes.ui))
            .children(rows)
    }
}
