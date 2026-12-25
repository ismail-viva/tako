//! A segmented control (the design's `.seg`): one choice of a few, the chosen one lifted.

use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    App, ElementId, IntoElement, ParentElement as _, RenderOnce, SharedString, Styled as _, Window,
    div, prelude::*, px,
};

use super::hsla;
use crate::theme::Theme;

type OnSelect = Rc<dyn Fn(usize, &mut Window, &mut App) + 'static>;

/// A row of options; the caller keeps which one is selected.
#[derive(IntoElement)]
pub(crate) struct Segmented {
    theme: Arc<Theme>,
    id: ElementId,
    options: Vec<SharedString>,
    selected: Option<usize>,
    counts: Vec<usize>,
    height: Option<f32>,
    on_select: Option<OnSelect>,
}

impl Segmented {
    /// `options`, with `selected` chosen.
    pub(crate) fn new(
        theme: &Arc<Theme>,
        id: impl Into<ElementId>,
        options: impl IntoIterator<Item = impl Into<SharedString>>,
        selected: usize,
    ) -> Self {
        Self {
            theme: Arc::clone(theme),
            id: id.into(),
            options: options.into_iter().map(Into::into).collect(),
            selected: Some(selected),
            counts: Vec::new(),
            height: None,
            on_select: None,
        }
    }

    /// How many each option has, dim after its label.
    #[must_use]
    pub(crate) fn counts(mut self, counts: impl IntoIterator<Item = usize>) -> Self {
        self.counts = counts.into_iter().collect();
        self
    }

    /// None of them is chosen, when `none`.
    #[must_use]
    pub(crate) fn none(mut self, none: bool) -> Self {
        if none {
            self.selected = None;
        }
        self
    }

    /// Another height than the usual one, in pixels.
    #[must_use]
    pub(crate) fn height(mut self, height: Option<f32>) -> Self {
        self.height = height;
        self
    }

    /// Called with the option's index on click.
    #[must_use]
    pub(crate) fn on_select(mut self, f: impl Fn(usize, &mut Window, &mut App) + 'static) -> Self {
        self.on_select = Some(Rc::new(f));
        self
    }
}

impl RenderOnce for Segmented {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let t = &self.theme;
        let c = &t.c;
        let selector = self.id.to_string();
        // The control's own edge and padding are 6 px.
        let tall = self.height.map_or(22.0, |h| h - 6.0);
        let counts = self.counts;
        let options = self.options.into_iter().enumerate().map(|(i, label)| {
            let on = Some(i) == self.selected;
            let selector = format!("{selector}-{i}");
            let mut seg = div()
                .id(i)
                .debug_selector(move || selector)
                .flex()
                .items_center()
                .h(px(tall))
                .px(px(10.0))
                .rounded(px(5.0))
                .text_size(px(12.0))
                .text_color(hsla(if on { c.fg } else { c.fg2 }))
                .whitespace_nowrap()
                .gap(px(6.0))
                .child(label)
                .children(
                    counts
                        .get(i)
                        .map(|n| div().text_color(hsla(c.fg3)).child(n.to_string())),
                );
            if on {
                seg = seg.bg(hsla(c.content)).shadow_sm();
            } else {
                seg = seg.hover(|s| s.text_color(hsla(c.fg)));
            }
            if let Some(f) = self.on_select.clone() {
                seg = seg.on_click(move |_, w, cx| f(i, w, cx));
            }
            seg
        });
        div()
            .id(self.id)
            .flex()
            .flex_row()
            .flex_none()
            .p(px(2.0))
            .gap(px(2.0))
            .rounded(px(t.radii.control))
            .bg(hsla(c.raised2))
            .border_1()
            .border_color(hsla(c.line2))
            .children(options)
    }
}
