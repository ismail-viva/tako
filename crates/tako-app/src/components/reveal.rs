//! Keeps the selected item of a scrolling list in view when a key moves the selection.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{Bounds, IntoElement, Pixels, Point, ScrollHandle, Styled as _, canvas, point, px};

use crate::keys::FIRST;

/// The room left between a revealed item and the edge of its list.
const MARGIN: f32 = 8.0;

/// A list's scroll, and whether its selected item still has to be brought into view. The list
/// takes [`Self::handle`] and its selected item draws [`Self::mark`].
#[derive(Debug, Clone, Default)]
pub(crate) struct Reveal {
    handle: ScrollHandle,
    wanted: Rc<Cell<bool>>,
}

impl Reveal {
    /// The list's scroll handle.
    #[must_use]
    pub(crate) fn handle(&self) -> &ScrollHandle {
        &self.handle
    }

    /// The selection moved by `by` (as in [`crate::keys::wrap`]): the next frame shows it. The
    /// first item shows with what is above it, such as the list's heading.
    pub(crate) fn follow(&self, by: isize) {
        if by == FIRST {
            self.top();
        }
        self.wanted.set(true);
    }

    /// Shows the list from its top.
    pub(crate) fn top(&self) {
        self.handle.set_offset(Point::default());
    }

    /// What an item draws over itself, unseen, when it is `selected`: it scrolls the list to
    /// the item once after [`Self::follow`].
    pub(crate) fn mark(&self, selected: bool) -> Option<impl IntoElement + use<>> {
        let this = self.clone();
        selected.then(|| {
            canvas(
                move |item, window, cx| {
                    if this.wanted.take() {
                        // The list is being laid out: scroll it once this frame is done.
                        window.defer(cx, move |window, _| {
                            this.show(item);
                            window.refresh();
                        });
                    }
                },
                |_, (), _, _| {},
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full()
        })
    }

    /// Scrolls just enough to have `item` in view, both ways.
    fn show(&self, item: Bounds<Pixels>) {
        let view = self.handle.bounds();
        let aside = shift(
            (item.left(), item.right()),
            (view.left(), view.right()),
            px(MARGIN),
        );
        let by = shift(
            (item.top(), item.bottom()),
            (view.top(), view.bottom()),
            px(MARGIN),
        );
        let at = self.handle.offset();
        let most = self.handle.max_offset();
        self.handle.set_offset(point(
            (at.x + aside).clamp(-most.x, px(0.0)),
            (at.y + by).clamp(-most.y, px(0.0)),
        ));
    }
}

/// How far to move `item` (top and bottom) to have it inside `view`, `margin` from its edge.
/// An item taller than the view shows its top.
fn shift(item: (Pixels, Pixels), view: (Pixels, Pixels), margin: Pixels) -> Pixels {
    let up = view.0 + margin - item.0;
    if item.0 < view.0 {
        up
    } else if item.1 > view.1 {
        (view.1 - margin - item.1).max(up)
    } else {
        px(0.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_item_moves_only_when_it_is_out_of_view() {
        let s = |top: f32, bottom: f32| {
            f32::from(shift(
                (px(top), px(bottom)),
                (px(100.0), px(300.0)),
                px(8.0),
            ))
        };
        assert_eq!(s(120.0, 150.0), 0.0);
        assert_eq!(s(280.0, 320.0), -28.0);
        assert_eq!(s(60.0, 90.0), 48.0);
        assert_eq!(s(200.0, 600.0), -92.0, "a tall one shows its top");
    }
}
