//! Draws a [`Graph`]: lanes on a dotted canvas, stages as cards with their status, and the paths
//! between them. Zoomed by its sizes, so text stays sharp.

use std::rc::Rc;
use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, Bounds, Div, FontWeight, IntoElement, PathBuilder, Pixels, Point, Rgba,
    StatefulInteractiveElement as _, Styled as _, Window, canvas, div, fill, point,
    prelude::InteractiveElement as _, px, size,
};

use super::layout::{HEAD, Plan, Rect, Seg, Side, Wire};
use super::{Graph, Head, Node, State};
use crate::components::badge::status_label;
use crate::components::icon::{Glyph, Icon, path};
use crate::components::{hsla, wash};
use crate::selection::SelectText as _;
use crate::theme::Theme;

/// Around the graph.
pub(crate) const MARGIN: f32 = 16.0;
/// Between the canvas's dots.
const DOTS: f32 = 18.0;

/// A status as this page shows it: its colour.
#[must_use]
pub(crate) fn color(t: &Theme, status: &str) -> Rgba {
    match status {
        "waiting" | "awaiting_approval" => t.c.orange,
        "timed_out" => t.c.red,
        other => t.status_color(other),
    }
}

/// A status in words.
#[must_use]
pub(crate) fn label(status: &str) -> String {
    match status {
        "waiting" | "awaiting_approval" => "Needs you".into(),
        other => status_label(other),
    }
}

/// A status's sign: the shape says it as well as the colour.
fn sign(status: &str) -> Glyph {
    match status {
        "passed" | "done" => path::CHECK,
        "failed" | "blocked" | "timed_out" => path::CLOSE,
        "waiting" | "awaiting_approval" => path::PAUSE,
        "running" => path::REFRESH,
        "skipped" => path::FORWARD,
        "cancelled" => path::MINUS,
        _ => path::DOT,
    }
}

/// A status as a round sign, `s` across.
pub(crate) fn status_sign(t: &Theme, status: &str, s: f32) -> Div {
    let c = color(t, status);
    let empty = matches!(status, "not_started" | "pending");
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(s))
        .rounded_full()
        .map(|d| {
            if empty {
                d.border(px(1.5)).border_color(hsla(t.c.line2))
            } else if status == "skipped" {
                d.border(px(1.5))
                    .border_dashed()
                    .border_color(wash(c, 0.6))
                    .child(Icon::new(sign(status), c).size(s * 0.6))
            } else {
                d.bg(wash(c, 0.18))
                    .child(Icon::new(sign(status), c).size(s * 0.65))
            }
        })
}

/// A status pill in this page's words.
pub(crate) fn status_pill(t: &Theme, status: &str) -> Div {
    let c = color(t, status);
    div()
        .flex()
        .flex_none()
        .items_center()
        .h(px(20.0))
        .px(px(8.0))
        .rounded(px(10.0))
        .bg(wash(c, 0.15))
        .text_color(hsla(c))
        .text_size(px(t.sizes.small))
        .font_weight(FontWeight::MEDIUM)
        .child(label(status))
}

/// What a click on a node does.
pub(crate) type Pick = Rc<dyn Fn(usize, &mut Window, &mut App)>;

/// A graph to draw.
pub(crate) struct Drawing<'a> {
    /// What it says.
    pub(crate) graph: &'a Graph,
    /// Where everything is.
    pub(crate) plan: &'a Plan,
    /// How large, 1 as planned.
    pub(crate) zoom: f32,
    /// The selected node.
    pub(crate) selected: Option<usize>,
    /// A face for a name, at a size.
    pub(crate) face: &'a dyn Fn(&str, f32) -> AnyElement,
    /// A workspace's colour by its short code.
    pub(crate) tint: &'a dyn Fn(&str) -> Rgba,
    /// A click on a node.
    pub(crate) pick: Pick,
    /// What the selected node draws over itself, to keep it in view.
    pub(crate) mark: Option<AnyElement>,
}

/// Draws `d` at its own size.
pub(crate) fn draw(t: &Arc<Theme>, d: Drawing<'_>) -> Div {
    let z = d.zoom;
    let place = |r: &Rect| {
        div()
            .absolute()
            .left(px(r.x * z))
            .top(px(r.y * z))
            .w(px(r.w * z))
            .h(px(r.h * z))
    };
    let lanes = d.plan.lanes.iter().zip(&d.graph.heads).map(|(r, h)| {
        place(r)
            .rounded(px(12.0 * z))
            .border_1()
            .border_color(hsla(t.c.line))
            .bg(hsla(t.c.win))
            .child(head(t, h, z, d.tint))
    });
    let frames = d.plan.frames.iter().map(|r| {
        place(r)
            .rounded(px(12.0 * z))
            .border_1()
            .border_dashed()
            .border_color(hsla(t.c.line2))
            .bg(hsla(t.c.hover))
    });
    let lines: Vec<(Wire, State)> = d
        .plan
        .wires
        .iter()
        .map(|w| (w.clone(), d.graph.state(w)))
        .collect();
    let labels = d.plan.wires.iter().filter_map(|w| {
        let l = w.label?;
        let text = d.graph.paths.get(w.lane)?.get(w.link)?.text();
        if text.is_empty() {
            return None;
        }
        let c = match d.graph.state(w) {
            State::Failed => t.c.red,
            State::Looped => t.c.orange,
            State::Live => t.c.blue,
            State::Taken => t.c.green,
            State::Next => t.c.fg3,
        };
        let row = place(&l.rect)
            .flex()
            .flex_row()
            .items_center()
            .map(|d| match l.side {
                Side::Left => d.justify_start(),
                Side::Right => d.justify_end(),
                Side::Middle | Side::Over => d.justify_center(),
            });
        let words = div()
            .flex_none()
            .text_size(px(11.0 * z))
            .line_height(px(14.0 * z))
            .font_weight(FontWeight::MEDIUM)
            .text_color(hsla(c))
            .whitespace_nowrap()
            .when(l.side == Side::Over, |d| {
                d.px(px(5.0 * z)).rounded(px(4.0)).bg(hsla(t.c.win))
            })
            .child(text);
        Some(row.child(words))
    });
    let mut mark = d.mark;
    let nodes: Vec<AnyElement> = d
        .graph
        .nodes
        .iter()
        .zip(&d.plan.nodes)
        .enumerate()
        .map(|(i, (n, r))| {
            let on = d.selected == Some(i);
            let pick = Rc::clone(&d.pick);
            node(t, n, on, z, d.face, place(r))
                .id(("stage", i))
                .cursor_pointer()
                .on_click(move |_, window, cx| pick(i, window, cx))
                .children(if on { mark.take() } else { None })
                .into_any_element()
        })
        .collect();
    let theme = Arc::clone(t);
    div()
        .relative()
        .flex_none()
        .w(px(d.plan.size.0 * z))
        .h(px(d.plan.size.1 * z))
        .children(lanes)
        .children(frames)
        .child(
            canvas(
                |_, _, _| {},
                move |b, (), window, _| {
                    // The paths not taken lie under the ones that were.
                    for next in [true, false] {
                        for (w, s) in lines.iter().filter(|(_, s)| (*s == State::Next) == next) {
                            wire(&theme, w, *s, z, b.origin, window);
                        }
                    }
                },
            )
            .absolute()
            .size_full(),
        )
        .children(labels)
        .children(nodes)
}

fn head(t: &Arc<Theme>, h: &Head, z: f32, tint: &dyn Fn(&str) -> Rgba) -> Div {
    let chip = h.code.as_ref().map(|code| {
        let c = t.readable(tint(code));
        div()
            .flex()
            .flex_none()
            .items_center()
            .h(px(18.0 * z))
            .px(px(6.0 * z))
            .rounded(px(4.0))
            .bg(wash(c, 0.15))
            .font(t.fonts.mono.clone())
            .text_size(px(11.0 * z))
            .font_weight(FontWeight::MEDIUM)
            .text_color(hsla(c))
            .child(code.clone())
    });
    let c = color(t, &h.status);
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.0 * z))
        .h(px(HEAD * z))
        .px(px(13.0 * z))
        .text_size(px(12.0 * z))
        .children(chip)
        .child(
            div()
                .flex_none()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(hsla(t.c.fg))
                .child(h.name.clone()),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_color(hsla(t.c.fg3))
                .child(h.note.clone()),
        )
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .h(px(20.0 * z))
                .px(px(8.0 * z))
                .rounded(px(10.0 * z))
                .bg(wash(c, 0.15))
                .text_color(hsla(c))
                .text_size(px(t.sizes.small * z))
                .font_weight(FontWeight::MEDIUM)
                .child(label(&h.status)),
        )
}

fn node(
    t: &Arc<Theme>,
    n: &Node,
    selected: bool,
    z: f32,
    face: &dyn Fn(&str, f32) -> AnyElement,
    at: Div,
) -> Div {
    let c = color(t, &n.status);
    let live = matches!(
        n.status.as_str(),
        "running" | "waiting" | "failed" | "timed_out"
    );
    let off = matches!(n.status.as_str(), "not_started" | "skipped" | "pending");
    at.flex()
        .flex_row()
        .items_center()
        .gap(px(10.0 * z))
        .px(px(11.0 * z))
        .rounded(px(10.0 * z))
        .border_1()
        .border_color(hsla(if live { c } else { t.c.line2 }))
        .when(off, gpui::Styled::border_dashed)
        .bg(hsla(t.c.raised))
        .hover(|s| s.border_color(hsla(c)))
        .when(live, |d| {
            d.child(
                div()
                    .absolute()
                    .inset_0()
                    .rounded(px(9.0 * z))
                    .bg(wash(c, 0.13)),
            )
        })
        // Drawn over its edge, so selecting moves nothing.
        .when(selected, |d| {
            d.child(
                div()
                    .absolute()
                    .inset(px(-4.0))
                    .rounded(px(10.0 * z + 4.0))
                    .border(px(3.0))
                    .border_color(hsla(t.c.accent_ring)),
            )
            .child(
                div()
                    .absolute()
                    .inset(px(-1.0))
                    .rounded(px(10.0 * z))
                    .border(px(1.5))
                    .border_color(hsla(t.c.accent_fg)),
            )
        })
        .child(status_sign(t, &n.status, 20.0 * z))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(
                    div()
                        .truncate()
                        .text_size(px(12.5 * z))
                        .line_height(px(17.0 * z))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(hsla(if off { t.c.fg2 } else { t.c.fg }))
                        .child(n.name.clone()),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(5.0 * z))
                        .text_size(px(11.0 * z))
                        .line_height(px(15.0 * z))
                        .text_color(hsla(t.c.fg2))
                        .children(n.face.as_deref().map(|who| face(who, 14.0 * z)))
                        .child(div().min_w_0().truncate().child(n.sub.clone())),
                ),
        )
}

/// Paints one path with its arrow.
fn wire(t: &Theme, w: &Wire, s: State, z: f32, at: Point<Pixels>, window: &mut Window) {
    let c = match s {
        State::Next => hsla(t.c.line2),
        State::Taken => wash(t.c.green, 0.6),
        State::Live => hsla(t.c.blue),
        State::Failed => hsla(t.c.red),
        State::Looped => hsla(t.c.orange),
    };
    let p = |(x, y): (f32, f32)| point(at.x + px(x * z), at.y + px(y * z));
    let mut line = PathBuilder::stroke(px(1.6));
    line = match s {
        State::Next => line.dash_array(&[px(4.0), px(4.0)]),
        State::Live => line.dash_array(&[px(6.0), px(4.0)]),
        _ => line,
    };
    line.move_to(p(w.start));
    for g in &w.segs {
        match *g {
            Seg::Line(b) => line.line_to(p(b)),
            Seg::Curve(b, c1, c2) => line.cubic_bezier_to(p(b), p(c1), p(c2)),
        }
    }
    if let Ok(path) = line.build() {
        window.paint_path(path, c);
    }
    let (x, y) = w.end();
    let (dx, dy) = w.head;
    let mut tip = PathBuilder::stroke(px(1.6));
    tip.move_to(p((x - dx * 5.0 - dy * 4.0, y - dy * 5.0 - dx * 4.0)));
    tip.line_to(p((x, y)));
    tip.line_to(p((x - dx * 5.0 + dy * 4.0, y - dy * 5.0 + dx * 4.0)));
    if let Ok(path) = tip.build() {
        window.paint_path(path, c);
    }
}

/// The canvas's dots, which stay put while the graph scrolls.
pub(crate) fn dots(t: &Theme) -> impl IntoElement + use<> {
    let c = hsla(t.c.line);
    canvas(
        |_, _, _| {},
        move |b: Bounds<Pixels>, (), window, _| {
            let (w, h) = (f32::from(b.size.width), f32::from(b.size.height));
            let mut y = DOTS / 2.0;
            while y < h {
                let mut x = DOTS / 2.0;
                while x < w {
                    let at = point(b.origin.x + px(x), b.origin.y + px(y));
                    window.paint_quad(fill(Bounds::new(at, size(px(1.0), px(1.0))), c));
                    x += DOTS;
                }
                y += DOTS;
            }
        },
    )
    .absolute()
    .size_full()
}
