//! Watch mode's page: the transcript as one continuous column, each kind of entry in its own
//! style. The prompt is a tinted card, the agent's words are plain text, a summary is a card
//! of its own, commands are small terminals with their output, edits are diffs, and other tools
//! take one quiet line. A line across starts each turn.
//!
//! The list draws only what is in view, so a long transcript scrolls as fast as a short one.

use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, Div, FontStyle, FontWeight, HighlightStyle, InteractiveElement as _,
    IntoElement, Rgba, SharedString, StatefulInteractiveElement as _, Styled as _, StyledText, div,
    px,
};

use super::model::{Look, Row};
use super::text::{self, Block, Content, Rich};
use crate::app::TakoApp;
use crate::components::icon::{Glyph, Icon, path};
use crate::components::{hsla, wash};
use crate::selection::SelectText as _;
use crate::theme::Theme;

/// The column's widest: about 100 characters, the most that reads well.
const COLUMN: f32 = 840.0;
/// Between the column's edge and the entries; the selection's mark sits in it.
const GUTTER: f32 = 20.0;
/// How far a card's words are from its edge.
const PAD: f32 = 14.0;
/// Line height of words. j and k scroll by three.
pub(super) const LINE: f32 = 23.0;
/// Line height of code.
const CODE_LINE: f32 = 19.0;

/// Space above a row, by what is above it: calls sit close together, a new turn stands apart.
fn space(above: Option<Look>, r: &Row) -> f32 {
    let quiet = |l: Look| matches!(l, Look::Tool | Look::Output);
    match above {
        None => 8.0,
        Some(_) if r.joined => 0.0,
        Some(_) if r.look == Look::Prompt => 32.0,
        Some(_) if r.lead => 24.0,
        Some(a) if quiet(a) && quiet(r.look) => 2.0,
        Some(a) if quiet(a) || quiet(r.look) => 12.0,
        Some(_) => 18.0,
    }
}

/// The icon of a tool that is neither an edit nor a command.
fn tool_icon(tool: &str) -> Glyph {
    let t = tool.to_ascii_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| t.contains(w));
    if has(&["web", "fetch", "browser"]) {
        path::LINK
    } else if has(&["grep", "glob", "search", "find"]) {
        path::SEARCH
    } else if has(&["todo", "plan"]) {
        path::ITEMS
    } else if has(&["task", "agent"]) {
        path::ROBOT
    } else if has(&["read", "view", "cat", "list", "ls"]) {
        path::DOC
    } else {
        path::TOOLS
    }
}

/// What the list knows about the row it draws.
pub(super) struct Place {
    /// Its number.
    pub(super) ix: usize,
    /// The row above's look.
    pub(super) above: Option<Look>,
    /// Whether its output is right below, as one piece with it.
    pub(super) joined_below: bool,
    /// The last row.
    pub(super) last: bool,
    /// The selected one.
    pub(super) selected: bool,
    /// Shown whole.
    pub(super) open: bool,
    /// The agent works on, so the last reply isn't a summary yet.
    pub(super) working: bool,
}

/// One row of the page.
pub(super) fn row(
    app: &TakoApp,
    r: &Row,
    c: &Content,
    p: &Place,
    handle: &str,
    cx: &mut Context<TakoApp>,
) -> AnyElement {
    let t = &app.theme;
    let look = if r.last_word && !(p.last && p.working) {
        Look::Summary
    } else {
        r.look
    };
    let more = more(t, c, p, cx);
    let body = match look {
        Look::Prompt => card(t, t.c.accent_ring, hsla(t.c.accent_soft))
            .child(label(t, path::PERSON, t.c.accent_fg, "Prompt", &r.time))
            .child(blocks(t, &c.blocks, 14.0))
            .children(more),
        Look::Reply => div().child(blocks(t, &c.blocks, 14.0)).children(more),
        Look::Summary => card(t, t.c.line2, wash(t.c.green, 0.06))
            .child(label(t, path::CHECK, t.c.green, "Summary", &r.time))
            .child(blocks(t, &c.blocks, 14.0))
            .children(more),
        Look::Message => card(t, t.c.line2, wash(t.c.blue, 0.08))
            .child(label(t, path::MESSAGE, t.c.blue, r.kind, &r.time))
            .child(blocks(t, &c.blocks, 14.0))
            .children(more),
        Look::Permission => card(t, t.c.line2, wash(t.c.orange, 0.09))
            .child(label(t, path::SHIELD, t.c.orange, "Permission", &r.time))
            .child(blocks(t, &c.blocks, 14.0))
            .children(more),
        Look::Thinking => thinking(t, c).children(more),
        Look::Tool => tool(t, r, c).children(more.filter(|_| p.open)),
        Look::Edit => edit(t, r, c, p).children(inset(more)),
        Look::Command => command(t, r, c, p).children(inset(more)),
        Look::Output | Look::Error => output(t, r, c, p, look, more),
        Look::System => system(t, c).children(more.filter(|_| p.open)),
    };
    let named = r.lead.then(|| {
        div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .mb(px(10.0))
            .child(app.agent_avatar(handle, 22.0))
            .child(
                div()
                    .text_size(px(t.sizes.ui))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(handle.split('@').next().unwrap_or(handle).to_owned()),
            )
            .child(time(t, &r.time))
    });
    let ix = p.ix;
    // A turn's line is half way between it and the turn before.
    let gap = space(p.above, r);
    let turn = r.look == Look::Prompt && p.above.is_some();
    let entry = div()
        .id(("watch-entry", ix))
        .group("watch-entry")
        .relative()
        .w_full()
        .max_w(px(COLUMN))
        .px(px(GUTTER))
        .on_click(cx.listener(move |app, _, _, cx| app.watch_select(ix, cx)))
        .children(named)
        .child(body)
        .when(p.selected, |d| {
            d.child(
                div()
                    .absolute()
                    .left(px(6.0))
                    .top(px(2.0))
                    .bottom(px(2.0))
                    .w(px(3.0))
                    .rounded_full()
                    .bg(hsla(t.c.accent)),
            )
        });
    div()
        .w_full()
        .flex()
        .flex_col()
        .items_center()
        .pb(px(if p.last { 32.0 } else { 0.0 }))
        .map(|d| {
            if turn {
                d.child(
                    div()
                        .w_full()
                        .max_w(px(COLUMN))
                        .px(px(GUTTER))
                        .py(px(gap - 4.0))
                        .child(div().h(px(1.0)).w_full().bg(hsla(t.c.line))),
                )
            } else {
                d.pt(px(gap))
            }
        })
        .child(entry)
        .into_any_element()
}

/// A rounded card for words, washed in its colour.
fn card(t: &Arc<Theme>, line: Rgba, bg: gpui::Hsla) -> Div {
    div()
        .px(px(PAD))
        .py(px(12.0))
        .rounded(px(t.radii.panel))
        .border_1()
        .border_color(hsla(line))
        .bg(bg)
}

/// A card's name with its icon, and the time on the right.
fn label(t: &Arc<Theme>, icon: Glyph, color: Rgba, name: &'static str, at: &str) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(6.0))
        .mb(px(6.0))
        .child(Icon::new(icon, color).size(14.0))
        .child(
            div()
                .text_size(px(t.sizes.small))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(hsla(color))
                .child(name),
        )
        .child(div().flex_1())
        .child(time(t, at))
}

fn time(t: &Arc<Theme>, at: &str) -> Div {
    div()
        .flex_none()
        .font(t.fonts.mono.clone())
        .text_size(px(t.sizes.small - 0.5))
        .text_color(hsla(t.c.fg3))
        .child(at.to_owned())
}

/// The time of a quiet row, while the mouse is over it.
fn hover_time(t: &Arc<Theme>, at: &str) -> Div {
    time(t, at)
        .invisible()
        .group_hover("watch-entry", gpui::Styled::visible)
}

/// Shows or hides the rest of an entry.
fn more(
    t: &Arc<Theme>,
    c: &Content,
    p: &Place,
    cx: &mut Context<TakoApp>,
) -> Option<gpui::Stateful<Div>> {
    // A read's or a search's line says how much came back, quietly: there are many of them.
    let quiet = c.blocks.is_empty();
    let text = match (c.hidden, p.open) {
        (0, false) => return None,
        (n, false) if quiet => format!("{} lines", n + 1),
        (0, true) => "Show less".to_owned(),
        // Even open, an entry stops at what is worth drawing.
        (n, true) => format!("Show less · {n} more lines, y copies them all"),
        (1, false) => "Show more".to_owned(),
        (n, false) => format!("Show {n} more lines"),
    };
    let ix = p.ix;
    let color = if quiet { t.c.fg3 } else { t.c.accent_fg };
    Some(
        div()
            .id(("watch-more", ix))
            .flex()
            .items_center()
            .gap(px(4.0))
            .mt(px(6.0))
            .cursor_pointer()
            .text_size(px(t.sizes.small))
            .font_weight(FontWeight::MEDIUM)
            .text_color(hsla(color))
            .hover(|d| d.text_color(hsla(t.c.fg)))
            .on_click(cx.listener(move |app, _, _, cx| {
                cx.stop_propagation();
                app.watch_select(ix, cx);
                app.watch_fold(cx);
            }))
            .child(Icon::new(if p.open { path::UP } else { path::DOWN }, color).size(13.0))
            .child(text),
    )
}

/// `more` inside a card that goes to its own edges.
fn inset(more: Option<gpui::Stateful<Div>>) -> Option<Div> {
    more.map(|m| div().px(px(PAD)).pb(px(9.0)).child(m))
}

fn thinking(t: &Arc<Theme>, c: &Content) -> Div {
    let words = match c.blocks.first() {
        Some(Block::Text(r)) => r.text.clone(),
        _ => String::new(),
    };
    div()
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .mb(px(2.0))
                .child(Icon::new(path::BULB, t.c.fg3).size(13.0))
                .child(
                    div()
                        .text_size(px(t.sizes.small))
                        .text_color(hsla(t.c.fg3))
                        .child("Thinking"),
                ),
        )
        .child(
            div()
                .pl(px(19.0))
                .italic()
                .text_size(px(t.sizes.ui))
                .line_height(px(21.0))
                .text_color(hsla(t.c.fg2))
                .child(words),
        )
}

/// A tool's one line: what it is, what it works on.
fn tool(t: &Arc<Theme>, r: &Row, c: &Content) -> Div {
    let line = div()
        .flex()
        .items_center()
        .gap(px(8.0))
        .min_h(px(26.0))
        .child(Icon::new(tool_icon(&r.tool), t.c.violet).size(14.0))
        .child(
            div()
                .flex_none()
                .text_size(px(t.sizes.ui))
                .font_weight(FontWeight::MEDIUM)
                .text_color(hsla(t.c.fg2))
                .child(if r.tool.is_empty() {
                    r.kind.to_owned()
                } else {
                    r.tool.clone()
                }),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .font(t.fonts.mono.clone())
                .text_size(px(t.sizes.mono))
                .text_color(hsla(t.c.fg2))
                .child(r.detail().to_owned()),
        )
        .child(hover_time(t, &r.time));
    div().child(line).when(!c.blocks.is_empty(), |d| {
        d.child(div().ml(px(22.0)).child(blocks(t, &c.blocks, 14.0)))
    })
}

/// The box a command or an edit starts, and its output ends.
fn panel(t: &Arc<Theme>, joined_below: bool) -> Div {
    let r = px(t.radii.panel);
    div()
        .overflow_hidden()
        .border_1()
        .border_color(hsla(t.c.line2))
        .rounded_t(r)
        .when(!joined_below, |d| d.rounded_b(r))
        .bg(hsla(t.c.term))
}

fn command(t: &Arc<Theme>, r: &Row, c: &Content, p: &Place) -> Div {
    let words = match c.blocks.first() {
        Some(Block::Code(s)) => s.clone(),
        _ => r.detail().to_owned(),
    };
    panel(t, p.joined_below)
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .px(px(PAD))
                .pt(px(9.0))
                .child(Icon::new(path::SESSIONS, t.c.green).size(14.0))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(px(t.sizes.small))
                        .text_color(hsla(t.c.fg3))
                        .child(text::purpose(r).unwrap_or_else(|| "Command".to_owned())),
                )
                .child(hover_time(t, &r.time)),
        )
        .child(
            div()
                .flex()
                .gap(px(8.0))
                .px(px(PAD))
                .pt(px(4.0))
                .pb(px(10.0))
                .font(t.fonts.mono.clone())
                .text_size(px(t.sizes.mono))
                .line_height(px(CODE_LINE))
                .child(div().flex_none().text_color(hsla(t.c.green)).child("$"))
                .child(div().flex_1().min_w_0().child(words)),
        )
}

fn edit(t: &Arc<Theme>, r: &Row, c: &Content, p: &Place) -> Div {
    let (added, removed) = c.changed;
    let count = |sign: &str, n: usize, color: Rgba| {
        (n > 0).then(|| {
            div()
                .flex_none()
                .font(t.fonts.mono.clone())
                .text_size(px(t.sizes.small))
                .text_color(hsla(color))
                .child(format!("{sign}{n}"))
        })
    };
    panel(t, p.joined_below)
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .px(px(PAD))
                .py(px(8.0))
                .bg(hsla(t.c.raised))
                .border_b_1()
                .border_color(hsla(t.c.line))
                .child(Icon::new(path::EDIT, t.c.orange).size(14.0))
                .child(
                    div()
                        .flex_none()
                        .text_size(px(t.sizes.ui))
                        .font_weight(FontWeight::MEDIUM)
                        .child(r.tool.clone()),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .font(t.fonts.mono.clone())
                        .text_size(px(t.sizes.mono))
                        .text_color(hsla(t.c.fg2))
                        .child(r.detail().to_owned()),
                )
                .child(hover_time(t, &r.time))
                .children(count("+", added, t.c.green))
                .children(count("−", removed, t.c.red)),
        )
        .children(c.blocks.iter().map(|b| match b {
            Block::Diff(lines) => diff(t, lines),
            Block::Code(s) => mono(t, s).px(px(PAD)).py(px(8.0)),
            _ => div(),
        }))
}

fn diff(t: &Arc<Theme>, lines: &[(char, String)]) -> Div {
    div()
        .py(px(6.0))
        .font(t.fonts.mono.clone())
        .text_size(px(t.sizes.mono))
        .line_height(px(CODE_LINE))
        .children(lines.iter().map(|(sign, line)| {
            let color = match sign {
                '+' => Some(t.c.green),
                '-' => Some(t.c.red),
                _ => None,
            };
            if *sign == '@' {
                return div()
                    .px(px(PAD))
                    .py(px(2.0))
                    .min_h(px(10.0))
                    .text_color(hsla(t.c.fg3))
                    .child(line.clone());
            }
            div()
                .flex()
                .px(px(PAD))
                .when_some(color, |d, c| d.bg(wash(c, 0.11)))
                .child(
                    div()
                        .w(px(16.0))
                        .flex_none()
                        .text_color(hsla(color.unwrap_or(t.c.fg3)))
                        .child(match sign {
                            '-' => "−".to_owned(),
                            s => s.to_string(),
                        }),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_color(hsla(if color.is_some() { t.c.fg } else { t.c.fg2 }))
                        .child(line.clone()),
                )
        }))
}

/// What a tool gave back. A command's or an edit's ends its box; a read's or a search's is one
/// line until it is opened; a failure is red wherever it is.
fn output(
    t: &Arc<Theme>,
    r: &Row,
    c: &Content,
    p: &Place,
    look: Look,
    more: Option<gpui::Stateful<Div>>,
) -> Div {
    let failed = look == Look::Error;
    let boxed = r.joined && matches!(p.above, Some(Look::Command | Look::Edit));
    let color = if failed { t.c.red } else { t.c.fg3 };
    let radius = px(t.radii.panel);
    if c.blocks.is_empty() && !boxed {
        // One line: what came back, and how much.
        return div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .min_h(px(22.0))
            .pl(px(22.0))
            .text_size(px(t.sizes.small))
            .text_color(hsla(t.c.fg3))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font(t.fonts.mono.clone())
                    .child(r.summary.clone()),
            )
            .children(more.map(|m| m.mt(px(0.0))));
    }
    let words = div()
        .children(failed.then(|| label(t, path::RISK, t.c.red, "Error", &r.time)))
        .children(c.blocks.iter().map(|b| match b {
            Block::Code(s) => mono(t, s).text_color(hsla(if failed { t.c.fg } else { t.c.fg2 })),
            _ => div(),
        }))
        .when(c.blocks.is_empty(), |d| {
            d.child(mono(t, &r.summary).text_color(hsla(t.c.fg2)))
        })
        .children(more);
    let d = div()
        .px(px(PAD))
        .py(px(9.0))
        .border_1()
        .border_color(if failed {
            wash(color, 0.35)
        } else {
            hsla(t.c.line2)
        })
        .bg(if failed {
            wash(color, 0.08)
        } else {
            hsla(t.c.term)
        })
        .rounded_b(radius);
    if boxed {
        d.border_t_0().child(words)
    } else {
        d.rounded_t(radius).child(words)
    }
}

/// The CLI's own line, small and in the middle.
fn system(t: &Arc<Theme>, c: &Content) -> Div {
    let words = match c.blocks.first() {
        Some(Block::Text(r)) => r.text.clone(),
        _ => String::new(),
    };
    let line = || div().flex_1().min_w(px(24.0)).h(px(1.0)).bg(hsla(t.c.line));
    div().child(
        div()
            .flex()
            .items_center()
            .gap(px(12.0))
            .child(line())
            .child(
                div()
                    .min_w_0()
                    .max_w(px(COLUMN * 0.75))
                    .text_size(px(t.sizes.small))
                    .line_height(px(18.0))
                    .text_color(hsla(t.c.fg3))
                    .child(words),
            )
            .child(line()),
    )
}

fn mono(t: &Arc<Theme>, text: &str) -> Div {
    div()
        .font(t.fonts.mono.clone())
        .text_size(px(t.sizes.mono))
        .line_height(px(CODE_LINE))
        .child(text.to_owned())
}

/// Words, headings, lists and code, one below the other.
fn blocks(t: &Arc<Theme>, blocks: &[Block], size: f32) -> Div {
    div()
        .text_size(px(size))
        .line_height(px(LINE))
        .children(blocks.iter().enumerate().map(|(i, b)| {
            let after_item = i > 0 && matches!(blocks[i - 1], Block::Item(..));
            let gap = match b {
                _ if i == 0 => 0.0,
                Block::Item(..) if after_item => 3.0,
                Block::Heading(..) => 16.0,
                _ => 10.0,
            };
            block(t, b, size).mt(px(gap))
        }))
}

fn block(t: &Arc<Theme>, b: &Block, size: f32) -> Div {
    match b {
        Block::Text(r) => div().child(rich(t, r)),
        Block::Heading(level, r) => div()
            .text_size(px(match level {
                1 => size + 4.0,
                2 => size + 2.0,
                _ => size,
            }))
            .font_weight(FontWeight::SEMIBOLD)
            .child(rich(t, r)),
        Block::Item(depth, bullet, r) => {
            #[allow(clippy::cast_precision_loss)] // A list's depth is a handful.
            let indent = 20.0 * (*depth as f32);
            div()
                .flex()
                .pl(px(indent))
                .child(
                    div()
                        .flex_none()
                        .min_w(px(20.0))
                        .pr(px(6.0))
                        .text_color(hsla(t.c.fg3))
                        .child(bullet.clone()),
                )
                .child(div().flex_1().min_w_0().child(rich(t, r)))
        }
        Block::Quote(r) => div()
            .pl(px(12.0))
            .border_l_2()
            .border_color(hsla(t.c.line2))
            .text_color(hsla(t.c.fg2))
            .child(rich(t, r)),
        Block::Code(s) => mono(t, s)
            .px(px(12.0))
            .py(px(9.0))
            .rounded(px(t.radii.control))
            .border_1()
            .border_color(hsla(t.c.line))
            .bg(hsla(t.c.term)),
        Block::Rule => div().h(px(1.0)).w_full().bg(hsla(t.c.line)),
        Block::Diff(lines) => diff(t, lines),
    }
}

fn rich(t: &Arc<Theme>, r: &Rich) -> StyledText {
    let mono: SharedString = t.fonts.mono.family.clone();
    StyledText::new(r.text.clone())
        .with_highlights(r.marks.iter().map(|(range, m)| {
            (
                range.clone(),
                HighlightStyle {
                    font_weight: m.bold.then_some(FontWeight::SEMIBOLD),
                    font_style: m.italic.then_some(FontStyle::Italic),
                    color: m.link.then(|| hsla(t.c.accent_fg)),
                    background_color: m.code.then(|| hsla(t.c.hover)),
                    ..HighlightStyle::default()
                },
            )
        }))
        .with_font_family_overrides(
            r.marks
                .iter()
                .filter(|(_, m)| m.code)
                .map(|(range, _)| (range.clone(), mono.clone())),
        )
}
