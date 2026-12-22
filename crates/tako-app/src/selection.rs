//! Selecting text with the mouse on every screen: drag over any text and it is copied on release.
//!
//! GPUI draws text but can't select it. Views import [`SelectText`] in place of GPUI's
//! `ParentElement`, so every string they show goes in as a [`Selectable`]. Each one records where it
//! was painted; [`tracker`], the window's topmost element, turns the mouse into a selection over
//! those records. Buttons, menus and the sidebar keep GPUI's trait: their labels are for clicking.

use std::ops::Range;

use gpui::{
    AnyElement, App, Bounds, Element, ElementId, Entity, Global, GlobalElementId, Hitbox,
    HitboxBehavior, Hsla, InspectorElementId, IntoElement, LayoutId, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, Pixels, Point, SharedString, StyledText, TextAlign, TextLayout,
    Window, canvas, deferred, fill, point, px, size,
};

use crate::app::TakoApp;

/// How far the mouse moves before a press is a selection and not a click.
const THRESHOLD: f64 = 4.0;

/// GPUI's `ParentElement::child` and `children`, with strings made selectable.
pub(crate) trait SelectText: gpui::ParentElement + Sized {
    /// Adds a child.
    fn child(self, child: impl IntoElement) -> Self {
        gpui::ParentElement::child(self, selectable(child))
    }

    /// Adds children.
    fn children(self, children: impl IntoIterator<Item = impl IntoElement>) -> Self {
        gpui::ParentElement::children(self, children.into_iter().map(selectable))
    }
}

impl<T: gpui::ParentElement> SelectText for T {}

fn selectable(child: impl IntoElement) -> AnyElement {
    let mut any = child.into_any_element();
    let (text, source) = if let Some(s) = any.downcast_mut::<SharedString>() {
        (StyledText::new(s.clone()), Some(s.clone()))
    } else if let Some(s) = any.downcast_mut::<&'static str>() {
        (StyledText::new(*s), Some(SharedString::from(*s)))
    } else if let Some(s) = any.downcast_mut::<StyledText>() {
        (std::mem::replace(s, StyledText::new("")), None)
    } else {
        return any;
    };
    Selectable { text, source }.into_any_element()
}

/// Text that records where it is painted and shows the part that is selected.
struct Selectable {
    text: StyledText,
    /// The whole text, when what is shown may be cut short.
    source: Option<SharedString>,
}

/// One text as painted in the last frame.
struct Painted {
    layout: TextLayout,
    /// The text on show, cut short where it doesn't fit.
    shown: SharedString,
    source: Option<SharedString>,
    /// The part of it that is on screen.
    visible: Bounds<Pixels>,
    /// How far alignment moves its line to the right.
    shift: Pixels,
    hitbox: Hitbox,
}

/// A place in a text: which one in paint order, and the byte in what it shows.
#[derive(Clone, PartialEq)]
struct Spot {
    ix: usize,
    shown: SharedString,
    at: usize,
}

/// The window's texts and what is selected in them.
#[derive(Default)]
struct Selection {
    texts: Vec<Painted>,
    color: Hsla,
    /// Where the mouse went down.
    down: Point<Pixels>,
    dragging: bool,
    anchor: Option<Spot>,
    head: Option<Spot>,
}

impl Global for Selection {}

impl Selection {
    /// The selected ends, first in paint order first.
    fn ends(&self) -> Option<(&Spot, &Spot)> {
        let (a, b) = (self.anchor.as_ref()?, self.head.as_ref()?);
        match (a.ix, a.at).cmp(&(b.ix, b.at)) {
            std::cmp::Ordering::Less => Some((a, b)),
            std::cmp::Ordering::Equal => None,
            std::cmp::Ordering::Greater => Some((b, a)),
        }
    }

    /// The selected bytes of text `ix`, which shows `len` bytes.
    fn range(&self, ix: usize, len: usize) -> Option<Range<usize>> {
        let (a, b) = self.ends()?;
        if ix < a.ix || ix > b.ix {
            return None;
        }
        let start = if ix == a.ix { a.at } else { 0 };
        let end = if ix == b.ix { b.at } else { len };
        (start < end && end <= len).then_some(start..end)
    }

    /// Whether the ends still sit in the texts they were put in.
    fn stale(&self) -> bool {
        [&self.anchor, &self.head]
            .into_iter()
            .flatten()
            .any(|s| self.texts.get(s.ix).is_none_or(|t| t.shown != s.shown))
    }

    fn clear(&mut self) {
        self.dragging = false;
        self.anchor = None;
        self.head = None;
    }

    fn spot(&self, ix: usize, at: Point<Pixels>) -> Option<Spot> {
        let t = self.texts.get(ix)?;
        Some(Spot {
            ix,
            shown: t.shown.clone(),
            at: t.index_at(at),
        })
    }

    /// The text under `at`, unless something covers it.
    fn under(&self, at: Point<Pixels>, window: &Window) -> Option<usize> {
        self.texts
            .iter()
            .rposition(|t| t.visible.contains(&at) && t.hitbox.is_hovered_at(at, window))
    }

    /// The text nearest to `at` that nothing covers: same row first.
    fn nearest(&self, at: Point<Pixels>, window: &Window) -> Option<usize> {
        let gap = |v: Pixels, from: Pixels, to: Pixels| f32::from((from - v).max(v - to)).max(0.0);
        let mut by_distance: Vec<(f32, f32, usize)> = self
            .texts
            .iter()
            .enumerate()
            .filter(|(_, t)| t.visible.size.width > px(1.0) && t.visible.size.height > px(1.0))
            .map(|(i, t)| {
                let v = &t.visible;
                (
                    gap(at.y, v.top(), v.bottom()),
                    gap(at.x, v.left(), v.right()),
                    i,
                )
            })
            .collect();
        by_distance.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
        by_distance.into_iter().map(|(_, _, i)| i).find(|i| {
            self.texts
                .get(*i)
                .is_some_and(|t| t.hitbox.is_hovered_at(t.visible.center(), window))
        })
    }

    /// The selected text: a space between texts on one row, else a new line.
    fn text(&self) -> String {
        let mut out = String::new();
        let mut last: Option<Bounds<Pixels>> = None;
        for (ix, t) in self.texts.iter().enumerate() {
            let Some(range) = self.range(ix, t.shown.len()) else {
                continue;
            };
            let bounds = t.layout.bounds();
            if let Some(last) = last {
                let center = bounds.center().y;
                let same_row = center > last.top() && center < last.bottom();
                out.push(if same_row { ' ' } else { '\n' });
            }
            out.push_str(t.copy(range));
            last = Some(bounds);
        }
        out
    }
}

impl Painted {
    /// The byte boundary nearest to `at`.
    fn index_at(&self, at: Point<Pixels>) -> usize {
        let at = point(at.x - self.shift, at.y);
        let i = match self.layout.index_for_position(at) {
            Err(i) => return boundary(&self.shown, i),
            Ok(i) => boundary(&self.shown, i),
        };
        let next = boundary_after(&self.shown, i);
        let (Some(a), Some(b)) = (
            self.layout.position_for_index(i),
            self.layout.position_for_index(next),
        ) else {
            return i;
        };
        // Past the middle of a character counts as after it.
        if a.y == b.y && at.x > a.x + (b.x - a.x) / 2.0 {
            next
        } else {
            i
        }
    }

    /// What `range` of the text on show copies: past the cut, the whole rest of the text.
    fn copy(&self, range: Range<usize>) -> &str {
        match &self.source {
            Some(source) if *source != self.shown => uncut(source, &self.shown, range),
            _ => self.shown.get(range).unwrap_or(""),
        }
    }
}

/// `range` of `shown`, taken from `source`, which `shown` cuts short at its end.
fn uncut<'a>(source: &'a str, shown: &str, range: Range<usize>) -> &'a str {
    let same: usize = source
        .chars()
        .zip(shown.chars())
        .take_while(|(a, b)| a == b)
        .map(|(a, _)| a.len_utf8())
        .sum();
    let end = if range.end > same {
        source.len()
    } else {
        range.end
    };
    source.get(range.start.min(same)..end).unwrap_or("")
}

fn boundary(s: &str, at: usize) -> usize {
    let mut at = at.min(s.len());
    while !s.is_char_boundary(at) {
        at -= 1;
    }
    at
}

fn boundary_after(s: &str, at: usize) -> usize {
    s.get(at..)
        .and_then(|rest| rest.chars().next())
        .map_or(s.len(), |c| at + c.len_utf8())
}

impl Element for Selectable {
    type RequestLayoutState = ();
    type PrepaintState = Hitbox;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        self.text.request_layout(id, inspector, window, cx)
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        state: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Hitbox {
        self.text.prepaint(id, inspector, bounds, state, window, cx);
        window.insert_hitbox(bounds, HitboxBehavior::Normal)
    }

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        state: &mut (),
        hitbox: &mut Hitbox,
        window: &mut Window,
        cx: &mut App,
    ) {
        let layout = self.text.layout().clone();
        let lines = layout.line_layouts();
        let factor = match window.text_style().text_align {
            TextAlign::Left => 0.0,
            TextAlign::Center => 0.5,
            TextAlign::Right => 1.0,
        };
        // shortcut: aligned text that wraps is treated as left aligned, until a screen has some.
        let shift = match lines.as_slice() {
            [line] if factor > 0.0 && line.wrap_boundaries().is_empty() => {
                (bounds.size.width - line.size(layout.line_height()).width) * factor
            }
            _ => px(0.0),
        };
        let painted = Painted {
            shown: layout.text().into(),
            source: self.source.clone(),
            visible: bounds.intersect(&window.content_mask().bounds),
            shift,
            hitbox: hitbox.clone(),
            layout,
        };
        let sel = cx.default_global::<Selection>();
        let range = sel.range(sel.texts.len(), painted.shown.len());
        let color = sel.color;
        if let Some(range) = range {
            for r in rows(&painted, range) {
                window.paint_quad(fill(r, color));
            }
        }
        cx.default_global::<Selection>().texts.push(painted);
        self.text
            .paint(id, inspector, bounds, state, &mut (), window, cx);
    }
}

/// The highlight behind `range`: one box per row it covers.
fn rows(t: &Painted, range: Range<usize>) -> Vec<Bounds<Pixels>> {
    let (Some(a), Some(b)) = (
        t.layout.position_for_index(range.start),
        t.layout.position_for_index(range.end),
    ) else {
        return Vec::new();
    };
    let (bounds, high) = (t.layout.bounds(), t.layout.line_height());
    let row = |from: Pixels, to: Pixels, y: Pixels, h: Pixels| {
        Bounds::new(point(from + t.shift, y), size((to - from).max(px(0.0)), h))
    };
    if a.y == b.y {
        return vec![row(a.x, b.x, a.y, high)];
    }
    vec![
        row(a.x, bounds.right(), a.y, high),
        row(bounds.left(), bounds.right(), a.y + high, b.y - a.y - high),
        row(bounds.left(), b.x, b.y, high),
    ]
}

/// Forgets the last frame's texts; the root view calls it before it builds the next.
pub(crate) fn begin_frame(color: Hsla, cx: &mut App) {
    let sel = cx.default_global::<Selection>();
    sel.texts.clear();
    sel.color = color;
}

/// Follows the mouse. It must be painted last, so that on release it can keep the click from what
/// is under the selection after every element has seen the button go up.
pub(crate) fn tracker(app: Entity<TakoApp>) -> impl IntoElement {
    deferred(canvas(
        |_, _, _| (),
        move |_, (), window, cx| {
            if cx.default_global::<Selection>().stale() {
                // The text changed, or another screen shows.
                cx.default_global::<Selection>().clear();
                window.on_next_frame(|window, _| window.refresh());
            }
            window.on_mouse_event(|e: &MouseDownEvent, phase, window, cx| {
                if !phase.capture() {
                    return;
                }
                let sel = cx.default_global::<Selection>();
                if sel.ends().is_some() {
                    window.refresh();
                }
                sel.clear();
                if e.button == MouseButton::Left {
                    sel.down = e.position;
                    sel.anchor = sel
                        .under(e.position, window)
                        .and_then(|ix| sel.spot(ix, e.position));
                }
            });
            window.on_mouse_event(|e: &MouseMoveEvent, phase, window, cx| {
                if !phase.capture() || e.pressed_button != Some(MouseButton::Left) {
                    return;
                }
                let card_moves = cx.has_active_drag();
                let sel = cx.default_global::<Selection>();
                if sel.anchor.is_none() {
                    return;
                }
                if card_moves {
                    sel.clear();
                    window.refresh();
                    return;
                }
                if !sel.dragging && (e.position - sel.down).magnitude() < THRESHOLD {
                    return;
                }
                sel.dragging = true;
                let head = sel
                    .under(e.position, window)
                    .or_else(|| sel.nearest(e.position, window))
                    .and_then(|ix| sel.spot(ix, e.position));
                if head != sel.head {
                    sel.head = head;
                    window.refresh();
                }
            });
            window.on_mouse_event(move |e: &MouseUpEvent, phase, _, cx| {
                if !phase.capture() || e.button != MouseButton::Left {
                    return;
                }
                let card_moves = cx.has_active_drag();
                let sel = cx.default_global::<Selection>();
                if !std::mem::take(&mut sel.dragging) || card_moves {
                    return;
                }
                let text = sel.text();
                if text.trim().is_empty() {
                    return;
                }
                cx.stop_propagation();
                app.update(cx, |app, cx| app.copy_text(text, cx));
            });
        },
    ))
    .with_priority(usize::MAX)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use gpui::{Modifiers, TestAppContext, VisualTestContext};

    use super::*;
    use crate::store::Update;

    #[test]
    fn cut_text_copies_whole() {
        assert_eq!(uncut("héllo world", "héllo…", 0..9), "héllo world");
        assert_eq!(uncut("héllo world", "héllo…", 1..6), "éllo");
        assert_eq!(uncut("héllo world", "héllo…", 6..9), " world");
    }

    /// Where the text that shows `s` starts and ends.
    fn edges(cx: &mut VisualTestContext, s: &str) -> (Point<Pixels>, Point<Pixels>) {
        cx.update(|_, cx| {
            let sel = cx.global::<Selection>();
            let t = sel.texts.iter().find(|t| t.shown.contains(s)).unwrap();
            let at = t.shown.find(s).unwrap();
            let mid = point(px(0.0), t.layout.line_height() / 2.0);
            let a = t.layout.position_for_index(at).unwrap() + mid;
            (a, t.layout.position_for_index(at + s.len()).unwrap() + mid)
        })
    }

    fn drag(cx: &mut VisualTestContext, from: Point<Pixels>, to: Point<Pixels>) {
        let none = Modifiers::default();
        cx.simulate_mouse_move(from, None, none);
        cx.simulate_mouse_down(from, MouseButton::Left, none);
        cx.simulate_mouse_move(to, MouseButton::Left, none);
        cx.simulate_mouse_up(to, MouseButton::Left, none);
        cx.run_until_parked();
    }

    fn copied(cx: &mut VisualTestContext) -> Option<String> {
        cx.read_from_clipboard().and_then(|c| c.text())
    }

    #[gpui::test]
    fn a_drag_over_task_details_copies_it(cx: &mut TestAppContext) {
        let (view, cx, _asked) = crate::tasks::tests::open(5, cx);
        view.update(cx, |app, cx| app.open_detail("SHOP-42".into(), cx));
        let mut d = crate::detail::model::tests::full();
        d.task.goal = Some("Ship the basket".into());
        d.task.scope = Some("Only the web shop".into());
        view.update(cx, |app, cx| {
            app.store.apply(Update::Detail(Ok(Box::new(d))));
            cx.notify();
        });
        cx.run_until_parked();

        // A click copies nothing.
        let (from, to) = edges(cx, "the basket");
        drag(cx, from, from);
        assert_eq!(copied(cx), None);

        // Part of one text, in either direction.
        drag(cx, from, to);
        assert_eq!(copied(cx).as_deref(), Some("the basket"));
        let (from, to) = edges(cx, "Ship");
        drag(cx, to, from);
        assert_eq!(copied(cx).as_deref(), Some("Ship"));

        // Across texts.
        let (from, _) = edges(cx, "basket");
        let (_, to) = edges(cx, "Only the");
        drag(cx, from, to);
        let text = copied(cx).unwrap();
        assert!(text.starts_with("basket"), "{text:?}");
        assert!(text.ends_with("Only the"), "{text:?}");

        // Another screen drops the selection.
        view.update(cx, |app, cx| {
            app.go(crate::shell::nav::Destination::Usage, cx);
        });
        cx.run_until_parked();
        cx.update(|_, cx| assert!(cx.global::<Selection>().ends().is_none()));
    }

    #[gpui::test]
    fn a_selection_is_not_a_click(cx: &mut TestAppContext) {
        let (view, cx, _asked) = crate::tasks::tests::open(5, cx);
        view.update(cx, |app, cx| {
            app.go(crate::shell::nav::Destination::Settings, cx);
        });
        cx.run_until_parked();
        let section =
            |cx: &mut VisualTestContext| view.read_with(cx, |app, _| app.settings_ui.section);
        let before = section(cx);
        let (from, to) = edges(cx, "Automation");
        drag(cx, from, to);
        assert_eq!(copied(cx).as_deref(), Some("Automation"));
        assert_eq!(section(cx), before);
        // A plain click still works.
        drag(cx, from, from);
        assert_ne!(section(cx), before);
    }
}
