//! A split pane: two panes side by side (or stacked) with a divider you drag; the split is kept
//! between 15% and 85%.

use std::sync::Arc;

use gpui::{
    AnyView, Context, IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    ParentElement as _, Pixels, Render, Styled as _, Window, canvas, div, prelude::*, px,
};

use super::hsla;
use crate::theme::Theme;

/// The smallest and largest share of the first pane.
pub(crate) const LIMITS: (f32, f32) = (0.15, 0.85);

/// Which way the panes sit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Axis {
    /// Side by side.
    Horizontal,
    /// One over the other.
    Vertical,
}

/// The first pane's share after a drag to `pos` along a split of `len` starting at `start`.
#[must_use]
pub(crate) fn ratio_at(pos: f32, start: f32, len: f32) -> f32 {
    if len <= 0.0 {
        return 0.5;
    }
    ((pos - start) / len).clamp(LIMITS.0, LIMITS.1)
}

/// Two views with a draggable divider.
pub(crate) struct SplitPane {
    theme: Arc<Theme>,
    axis: Axis,
    first: AnyView,
    second: AnyView,
    ratio: f32,
    dragging: bool,
    bounds: gpui::Bounds<Pixels>,
}

impl SplitPane {
    /// `first` and `second`, split evenly.
    pub(crate) fn new(theme: &Arc<Theme>, axis: Axis, first: AnyView, second: AnyView) -> Self {
        Self {
            theme: Arc::clone(theme),
            axis,
            first,
            second,
            ratio: 0.5,
            dragging: false,
            bounds: gpui::Bounds::default(),
        }
    }

    /// The first pane's share, 0 to 1.
    #[must_use]
    pub(crate) fn ratio(&self) -> f32 {
        self.ratio
    }

    /// Sets the share (kept within [`LIMITS`]).
    pub(crate) fn set_ratio(&mut self, ratio: f32, cx: &mut Context<Self>) {
        self.ratio = ratio.clamp(LIMITS.0, LIMITS.1);
        cx.notify();
    }

    /// Follows a theme change.
    pub(crate) fn set_theme(&mut self, theme: &Arc<Theme>, cx: &mut Context<Self>) {
        self.theme = Arc::clone(theme);
        cx.notify();
    }

    fn drag_to(&mut self, pos: gpui::Point<Pixels>, cx: &mut Context<Self>) {
        let b = self.bounds;
        let r = match self.axis {
            Axis::Horizontal => {
                ratio_at(pos.x.as_f32(), b.origin.x.as_f32(), b.size.width.as_f32())
            }
            Axis::Vertical => ratio_at(pos.y.as_f32(), b.origin.y.as_f32(), b.size.height.as_f32()),
        };
        self.set_ratio(r, cx);
    }
}

impl Render for SplitPane {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = &self.theme.c;
        let horizontal = self.axis == Axis::Horizontal;
        let line = if self.dragging { c.accent } else { c.line2 };
        let divider = div()
            .id("split-divider")
            .flex_none()
            .bg(hsla(line))
            .hover(|s| s.bg(hsla(c.accent_ring)))
            .when(horizontal, |d| {
                d.w(px(1.0)).h_full().px(px(1.5)).cursor_col_resize()
            })
            .when(!horizontal, |d| {
                d.h(px(1.0)).w_full().py(px(1.5)).cursor_row_resize()
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &MouseDownEvent, _, cx| {
                    this.dragging = true;
                    cx.notify();
                }),
            );
        let pane = |view: AnyView, share: f32| {
            div()
                .overflow_hidden()
                .flex_basis(gpui::relative(share))
                .flex_grow_0()
                .min_w_0()
                .min_h_0()
                .child(view)
        };
        let this = cx.entity();
        let measure = canvas(
            move |bounds, _, cx| {
                this.update(cx, |s, _| s.bounds = bounds);
            },
            |_, (), _, _| {},
        )
        .absolute()
        .size_full();
        div()
            .id("split")
            .relative()
            .flex()
            .size_full()
            .when(horizontal, |d| d.flex_row())
            .when(!horizontal, |d| d.flex_col())
            .child(measure)
            .child(pane(self.first.clone(), self.ratio))
            .child(divider)
            .child(pane(self.second.clone(), 1.0 - self.ratio))
            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _, cx| {
                if this.dragging && e.dragging() {
                    this.drag_to(e.position, cx);
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, cx| {
                    this.dragging = false;
                    cx.notify();
                }),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_split_follows_the_pointer_within_limits() {
        assert!((ratio_at(300.0, 100.0, 400.0) - 0.5).abs() < 1e-6);
        assert!((ratio_at(0.0, 100.0, 400.0) - LIMITS.0).abs() < 1e-6);
        assert!((ratio_at(900.0, 100.0, 400.0) - LIMITS.1).abs() < 1e-6);
        assert!((ratio_at(5.0, 0.0, 0.0) - 0.5).abs() < 1e-6);
    }
}
