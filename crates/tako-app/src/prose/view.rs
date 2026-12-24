//! Draws Markdown pieces in the theme's colours. Badges are painted behind their words, so a
//! copied selection holds only what was written.

use std::ops::Range;
use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    Bounds, Div, FontStyle, FontWeight, HighlightStyle, Hsla, Rgba, SharedString,
    StrikethroughStyle, Styled as _, StyledText, TextLayout, UnderlineStyle, canvas, div, point,
    px, quad, size,
};

use super::{Alert, Badge, Bullet, Piece, Words};
use crate::components::icon::{Glyph, Icon, path};
use crate::components::{hsla, wash};
use crate::selection::SelectText as _;
use crate::theme::Theme;

/// Line height of code.
const CODE_LINE: f32 = 18.0;

/// `text` as Markdown, its words `size` tall.
pub(crate) fn prose(t: &Arc<Theme>, text: &str, size: f32) -> Div {
    pieces(t, &super::read(text), size)
}

/// `text` as one paragraph with its styles and badges.
pub(crate) fn line(t: &Arc<Theme>, text: &str) -> Div {
    words(t, &super::read_line(text))
}

fn pieces(t: &Arc<Theme>, list: &[Piece], size: f32) -> Div {
    div()
        .flex()
        .flex_col()
        .w_full()
        .min_w_0()
        .text_size(px(size))
        .line_height(px(size * 1.55))
        .children(list.iter().enumerate().map(|(i, p)| {
            let item = |p: &Piece| matches!(p, Piece::Item(..));
            let gap = match p {
                _ if i == 0 => 0.0,
                Piece::Item(..) if item(&list[i - 1]) => 5.0,
                Piece::Heading(..) => 16.0,
                _ if matches!(list[i - 1], Piece::Heading(..)) => 6.0,
                _ => 10.0,
            };
            piece(t, p, size).mt(px(gap))
        }))
}

fn piece(t: &Arc<Theme>, p: &Piece, size: f32) -> Div {
    match p {
        Piece::Text(w) => words(t, w),
        Piece::Heading(level, w) => {
            let (size, color) = match level {
                1 => (size + 4.0, t.c.fg),
                2 => (size + 1.5, t.c.fg),
                _ => (size, t.c.fg2),
            };
            words(t, w)
                .text_size(px(size))
                .line_height(px(size * 1.35))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(hsla(color))
        }
        Piece::Item(depth, bullet, w) => {
            #[allow(clippy::cast_precision_loss)] // A list's depth is a handful.
            let indent = 22.0 * (*depth as f32);
            div()
                .flex()
                .flex_row()
                .items_start()
                .gap(px(8.0))
                .pl(px(indent))
                .child(mark(t, bullet, size))
                .child(words(t, w).flex_1())
        }
        Piece::Quote(inside) => pieces(t, inside, size)
            .pl(px(12.0))
            .border_l_2()
            .border_color(hsla(t.c.line2))
            .text_color(hsla(t.c.fg2)),
        Piece::Alert(kind, inside) => alert(t, *kind, inside, size),
        Piece::Code(lang, code) => boxed(t)
            .when(!lang.is_empty(), |d| {
                d.child(box_head(t).child(lang.clone()))
            })
            .child(mono(t, code).px(px(12.0)).py(px(9.0))),
        Piece::Diff(lines) => boxed(t).child(diff(t, lines)),
        Piece::Table(head, rows) => table(t, head, rows),
        Piece::Rule => div().h(px(1.0)).w_full().bg(hsla(t.c.line)),
    }
}

/// A list item's mark, as wide as every other so the words line up.
fn mark(t: &Arc<Theme>, bullet: &Bullet, size: f32) -> Div {
    let slot = div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .w(px(16.0))
        .h(px(size * 1.55));
    match bullet {
        Bullet::Dot => slot.child(div().size(px(4.0)).rounded_full().bg(hsla(t.c.accent_fg))),
        Bullet::Number(n) => slot
            .text_size(px(size - 1.0))
            .font_weight(FontWeight::MEDIUM)
            .text_color(hsla(t.c.accent_fg))
            .child(n.to_string()),
        Bullet::Tick(done) => slot.child(tick(t, *done)),
        Bullet::More => slot,
    }
}

/// A box that is ticked or not.
pub(crate) fn tick(t: &Arc<Theme>, done: bool) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(16.0))
        .rounded(px(5.0))
        .border(px(1.5))
        .map(|d| {
            if done {
                d.bg(wash(t.c.green, 0.15))
                    .border_color(wash(t.c.green, 0.42))
                    .child(Icon::new(path::CHECK, t.c.green).size(11.0))
            } else {
                d.border_color(hsla(t.c.line2))
            }
        })
}

fn alert(t: &Arc<Theme>, kind: Alert, inside: &[Piece], size: f32) -> Div {
    let (name, icon, color): (&'static str, Glyph, Rgba) = match kind {
        Alert::Note => ("Note", path::INFO, t.c.blue),
        Alert::Tip => ("Tip", path::BULB, t.c.green),
        Alert::Important => ("Important", path::STAR, t.c.violet),
        Alert::Warning => ("Warning", path::ALERT, t.c.orange),
        Alert::Caution => ("Caution", path::RISK, t.c.red),
    };
    div()
        .flex()
        .flex_row()
        .gap(px(10.0))
        .px(px(12.0))
        .py(px(10.0))
        .rounded(px(t.radii.panel))
        .bg(wash(color, 0.13))
        .child(
            div()
                .h(px(size * 1.55))
                .flex()
                .items_center()
                .child(Icon::new(icon, color).size(15.0)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(hsla(color))
                        .child(name),
                )
                .child(pieces(t, inside, size)),
        )
}

/// The frame of code, tables and other blocks.
pub(crate) fn boxed(t: &Arc<Theme>) -> Div {
    div()
        .w_full()
        .min_w_0()
        .rounded(px(t.radii.panel))
        .border_1()
        .border_color(hsla(t.c.line))
        .bg(hsla(t.c.raised))
        .overflow_hidden()
}

/// A block's heading, over a line.
pub(crate) fn box_head(t: &Arc<Theme>) -> Div {
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .min_h(px(32.0))
        .px(px(12.0))
        .py(px(5.0))
        .border_b_1()
        .border_color(hsla(t.c.line))
        .text_size(px(12.0))
        .line_height(px(18.0))
        .font_weight(FontWeight::SEMIBOLD)
}

/// Code as it was written.
pub(crate) fn mono(t: &Arc<Theme>, text: &str) -> Div {
    div()
        .w_full()
        .min_w_0()
        .bg(hsla(t.c.term))
        .font(t.fonts.mono.clone())
        .text_size(px(t.sizes.small))
        .line_height(px(CODE_LINE))
        .text_color(hsla(t.c.fg2))
        .child(text.to_owned())
}

/// Changed lines, washed in their colours.
pub(crate) fn diff(t: &Arc<Theme>, lines: &[(char, String)]) -> Div {
    div()
        .py(px(6.0))
        .bg(hsla(t.c.term))
        .font(t.fonts.mono.clone())
        .text_size(px(t.sizes.small))
        .line_height(px(CODE_LINE))
        .children(lines.iter().map(|(sign, text)| {
            let color = match sign {
                '+' => Some(t.c.green),
                '-' => Some(t.c.red),
                _ => None,
            };
            let quiet = if *sign == '@' { t.c.fg3 } else { t.c.fg2 };
            div()
                .flex()
                .flex_row()
                .px(px(12.0))
                .when_some(color, |d, c| d.bg(wash(c, 0.13)))
                .text_color(hsla(color.unwrap_or(quiet)))
                .child(div().w(px(14.0)).flex_none().child(match sign {
                    '-' => "−",
                    '+' => "+",
                    _ => " ",
                }))
                .child(div().flex_1().min_w_0().child(text.clone()))
        }))
}

/// A table in its frame.
pub(crate) fn table(t: &Arc<Theme>, head: &[Words], rows: &[Vec<Words>]) -> Div {
    let columns = rows.iter().map(Vec::len).max().unwrap_or(0).max(head.len());
    // A column is as wide as its longest words, up to a point, and the rest is shared.
    let weight = |c: usize| {
        let longest = rows
            .iter()
            .chain(std::iter::once(&head.to_vec()))
            .filter_map(|r| r.get(c))
            .map(|w| w.text.chars().count())
            .max()
            .unwrap_or(0);
        #[allow(clippy::cast_precision_loss)] // At most 40.
        let weight = longest.clamp(6, 40) as f32;
        weight
    };
    let weights: Vec<f32> = (0..columns).map(weight).collect();
    let row = |cells: &[Words]| {
        div()
            .flex()
            .flex_row()
            .gap(px(12.0))
            .px(px(12.0))
            .py(px(7.0))
            .children(weights.iter().enumerate().map(|(i, w)| {
                let cell = div().flex_basis(px(0.0)).flex_grow(*w).min_w_0();
                match cells.get(i) {
                    Some(c) => cell.child(words(t, c)),
                    None => cell,
                }
            }))
    };
    boxed(t)
        .text_size(px(12.5))
        .line_height(px(18.0))
        .child(
            row(head)
                .bg(hsla(t.c.raised2))
                .text_size(px(t.sizes.small))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(hsla(t.c.fg2)),
        )
        .children(
            rows.iter()
                .map(|r| row(r).border_t_1().border_color(hsla(t.c.line))),
        )
}

/// How a badge looks: its words' colour, its fill and its line, and whether it is a pill (round)
/// or a tag.
struct Look {
    color: Rgba,
    fill: Option<Hsla>,
    line: Option<Hsla>,
    round: bool,
}

fn look(t: &Theme, b: Badge) -> Look {
    let pill = |color: Rgba| Look {
        color,
        fill: Some(wash(color, 0.15)),
        line: None,
        round: true,
    };
    let bare = |color: Rgba| Look {
        color,
        fill: None,
        line: None,
        round: false,
    };
    match b {
        Badge::Good => pill(t.c.green),
        Badge::Bad => pill(t.c.red),
        Badge::Warn => pill(t.c.orange),
        Badge::Todo => pill(t.c.violet),
        Badge::Quiet => pill(t.c.gray),
        Badge::Priority(n) => pill(t.priority_color(n)),
        Badge::Task => Look {
            color: t.c.accent_fg,
            fill: None,
            line: Some(hsla(t.c.accent_ring)),
            round: false,
        },
        Badge::Agent => bare(t.c.accent_fg),
        Badge::Added => bare(t.c.green),
        Badge::Removed => bare(t.c.red),
    }
}

/// How bold words and code stand out from the words around them.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Ink {
    /// Bold words: their colour, and drawn heavier. Without one they are only a little bolder.
    pub(crate) bold: Option<Rgba>,
    /// Code: its colour, and its (opaque) fill as a rounded pill. Without one it has the
    /// words' own colour on a plain fill.
    pub(crate) code: Option<(Rgba, Rgba)>,
}

fn words(t: &Arc<Theme>, w: &Words) -> Div {
    words_in(
        t,
        w,
        Ink {
            bold: None,
            code: None,
        },
    )
}

/// Words that wrap, with their styles and their badges behind them.
pub(crate) fn words_in(t: &Arc<Theme>, w: &Words, ink: Ink) -> Div {
    let mono: SharedString = t.fonts.mono.family.clone();
    let badge_words = |b: Badge| {
        let l = look(t, b);
        HighlightStyle {
            color: Some(hsla(l.color)),
            font_weight: Some(FontWeight::SEMIBOLD),
            ..HighlightStyle::default()
        }
    };
    let styled = w.styles.iter().map(|(r, s)| {
        (
            r.clone(),
            HighlightStyle {
                font_weight: s.bold.then_some(match ink.bold {
                    Some(_) => FontWeight::BOLD,
                    None => FontWeight::SEMIBOLD,
                }),
                font_style: s.italic.then_some(FontStyle::Italic),
                color: match (s.link, s.code, s.bold) {
                    (true, _, _) => Some(t.c.accent_fg),
                    (_, true, _) => ink.code.map(|(color, _)| color),
                    (_, _, true) => ink.bold,
                    _ => None,
                }
                .map(hsla),
                background_color: s
                    .code
                    .then(|| hsla(ink.code.map_or(t.c.raised2, |(_, fill)| fill))),
                underline: s.link.then(|| UnderlineStyle {
                    thickness: px(1.0),
                    color: Some(hsla(t.c.accent_ring)),
                    wavy: false,
                }),
                strikethrough: s.strike.then(|| StrikethroughStyle {
                    thickness: px(1.0),
                    color: Some(hsla(t.c.fg3)),
                }),
                ..HighlightStyle::default()
            },
        )
    });
    let badges = w.badges.iter().map(|(r, b)| (r.clone(), badge_words(*b)));
    let text = StyledText::new(w.text.clone())
        .with_highlights(gpui::combine_highlights(styled, badges).collect::<Vec<_>>())
        .with_font_family_overrides(
            w.styles
                .iter()
                .filter(|(_, s)| s.code)
                .map(|(r, _)| (r.clone(), mono.clone())),
        );
    let codes = w.styles.iter().filter(|(_, s)| s.code);
    let codes = codes.filter_map(|(r, _)| {
        let (color, fill) = ink.code?;
        let look = Look {
            color,
            fill: Some(hsla(fill)),
            line: None,
            round: false,
        };
        Some((r.clone(), look))
    });
    let behind: Vec<(Range<usize>, Look)> = w
        .badges
        .iter()
        .map(|(r, b)| (r.clone(), look(t, *b)))
        .chain(codes)
        .filter(|(_, l)| l.fill.is_some() || l.line.is_some())
        .collect();
    div()
        .relative()
        .min_w_0()
        .when(!behind.is_empty(), |d| {
            let layout = text.layout().clone();
            // It is painted before the words but after they are laid out.
            d.child(
                canvas(
                    |_, _, _| {},
                    move |_, (), window, _| {
                        for (range, look) in &behind {
                            pill(&layout, range, look, window);
                        }
                    },
                )
                .absolute()
                .size_full(),
            )
        })
        .child(text)
}

/// Paints a badge behind its words, a little wider than they are.
fn pill(layout: &TextLayout, range: &Range<usize>, look: &Look, window: &mut gpui::Window) {
    let (Some(a), Some(b)) = (
        layout.position_for_index(range.start),
        layout.position_for_index(range.end),
    ) else {
        return;
    };
    // Broken over two lines, its colour has to do.
    if a.y != b.y {
        return;
    }
    let line = layout.line_height();
    let (out, inset) = (px(if look.round { 4.0 } else { 3.0 }), px(1.0));
    let height = line - inset * 2.0;
    let bounds = Bounds::new(
        point(a.x - out, a.y + inset),
        size(b.x - a.x + out * 2.0, height),
    );
    let none = gpui::transparent_black();
    window.paint_quad(quad(
        bounds,
        if look.round { height / 2.0 } else { px(4.0) },
        look.fill.unwrap_or(none),
        px(if look.line.is_some() { 1.0 } else { 0.0 }),
        look.line.unwrap_or(none),
        gpui::BorderStyle::default(),
    ));
}
