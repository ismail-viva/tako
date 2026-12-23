//! Watch mode's page: the transcript as one continuous column, each kind of entry in its own
//! style. The prompt is a tinted card, the agent's words are plain text, a summary is a card
//! of its own, commands are small terminals with their output, edits are diffs, and other tools
//! take one quiet line. A line across starts each turn.
//!
//! The list draws only what is in view, so a long transcript scrolls as fast as a short one.

use std::sync::Arc;

use gpui::StyledImage as _;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, Div, FontStyle, FontWeight, HighlightStyle, InteractiveElement as _,
    IntoElement, Rgba, SharedString, StatefulInteractiveElement as _, Styled as _, StyledText, div,
    px,
};

use super::model::{self, Look, Row};
use super::syntax::{self, Token};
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
    let quiet = |l: Look| {
        matches!(
            l,
            Look::Tool | Look::Output | Look::Edit | Look::Command | Look::Chip | Look::Error
        )
    };
    match above {
        None => 8.0,
        Some(_) if r.joined => 0.0,
        Some(_) if r.look == Look::Prompt => 32.0,
        Some(_) if r.look == Look::Strip || above == Some(Look::Strip) => 10.0,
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
    /// The call right above is shown open, so its output shows too.
    pub(super) above_open: bool,
    /// The pane's session when the page is a pane of the Sessions screen: narrower, and a
    /// click goes to that pane.
    pub(super) pane: Option<SharedString>,
}

impl Place {
    /// Space at the page's sides: less in a pane.
    fn gutter(&self) -> f32 {
        if self.pane.is_some() { 12.0 } else { GUTTER }
    }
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
        Look::Reply => div()
            .child(blocks(t, &c.blocks, 14.0))
            // The reply being written ends in a caret.
            .when(p.last && p.working, |d| {
                d.child(
                    div()
                        .mt(px(4.0))
                        .w(px(7.0))
                        .h(px(15.0))
                        .rounded(px(1.0))
                        .bg(hsla(t.c.accent)),
                )
            })
            .children(more),
        Look::Summary => card(t, t.c.line2, wash(t.c.green, 0.06))
            .child(label(t, path::CHECK, t.c.green, "Summary", &r.time))
            .child(blocks(t, &c.blocks, 14.0))
            .children(more),
        Look::Message => card(t, t.c.line2, wash(t.c.blue, 0.08))
            .child(label(t, path::MESSAGE, t.c.blue, r.kind, &r.time))
            .child(blocks(t, &c.blocks, 14.0))
            .children(more),
        Look::Permission => card(t, t.c.orange, wash(t.c.orange, 0.1))
            .border_color(wash(t.c.orange, 0.5))
            .child(label(
                t,
                path::QUESTION,
                t.c.orange,
                "Question for you",
                &r.time,
            ))
            .child(blocks(t, &c.blocks, 14.0))
            .children(more)
            .children(answer_button(t, p, app.page_hint("watch.answer", "a"), cx)),
        Look::Thinking => thinking(t, c).children(more),
        Look::Tool => tool(t, r, c)
            // A picture the agent read or made shows under its call.
            .children(
                r.file
                    .as_deref()
                    .filter(|f| is_picture(f))
                    .map(|f| {
                        div()
                            .mt(px(6.0))
                            .ml(px(22.0))
                            .min_w_0()
                            .overflow_hidden()
                            .child(picture(t, f, ""))
                    }),
            )
            .children(more.filter(|_| p.open)),
        Look::Chip => chip(t, r, c).children(more.filter(|_| p.open)),
        Look::Strip => strip(t, r, p),
        Look::Edit if p.open => edit(t, r, c, p).children(inset(more)),
        Look::Command if p.open => command(t, r, c, p).children(inset(more)),
        Look::Edit | Look::Command => call_line(t, r, c),
        // A call's answer shows with the call: when it failed, or once the call is opened.
        Look::Output if r.joined && !p.above_open => div(),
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
    let hidden = r.look == Look::Output && r.joined && !p.above_open;
    let gap = if hidden { 0.0 } else { space(p.above, r) };
    let turn = r.look == Look::Prompt && p.above.is_some();
    let pane = p.pane.clone();
    let entry = div()
        .id(("watch-entry", ix))
        .group("watch-entry")
        .relative()
        .w_full()
        .max_w(px(COLUMN))
        .px(px(p.gutter()))
        .on_click(cx.listener(move |app, _, _, cx| {
            app.watch_select_in(pane.as_ref(), ix, cx);
        }))
        .children(named)
        .child(body)
        .when(p.selected, |d| {
            d.child(
                div()
                    .absolute()
                    .left(px(if p.pane.is_some() { 3.0 } else { 6.0 }))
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
                        .px(px(p.gutter()))
                        .py(px(gap - 12.0))
                        .flex()
                        .items_center()
                        .gap(px(10.0))
                        .child(div().h(px(1.0)).flex_1().bg(hsla(t.c.line)))
                        .child(
                            div()
                                .flex_none()
                                .text_size(px(t.sizes.small - 0.5))
                                .text_color(hsla(t.c.fg3))
                                .child(format!("Turn {} · {}", r.turn, r.time)),
                        )
                        .child(div().h(px(1.0)).flex_1().bg(hsla(t.c.line))),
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
    let pane = p.pane.clone();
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
                app.watch_select_in(pane.as_ref(), ix, cx);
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
        .child(hover_time(t, &r.time))
        .children(took(t, r))
        .children(status(t, r));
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
        Block::Fence(lang, code) => fence(t, lang, code),
        Block::Image(src, shows) => picture(t, src, shows),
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

/// How long a call took, once it answered.
fn took(t: &Arc<Theme>, r: &Row) -> Option<Div> {
    (!r.took.is_empty()).then(|| {
        div()
            .flex_none()
            .font(t.fonts.mono.clone())
            .text_size(px(t.sizes.small - 0.5))
            .text_color(hsla(t.c.fg3))
            .child(r.took.clone())
    })
}

/// How a call's answer went: a tick, or `failed` in red. Told apart by more than colour.
fn status(t: &Arc<Theme>, r: &Row) -> Option<Div> {
    Some(match r.ok? {
        true => div()
            .flex_none()
            .child(Icon::new(path::CHECK, t.c.green).size(13.0)),
        false => div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(3.0))
            .text_size(px(t.sizes.small))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(hsla(t.c.red))
            .child(Icon::new(path::CLOSE, t.c.red).size(13.0))
            .child("failed"),
    })
}

/// A command or an edit as one line: what ran or which file changed, how long it took and how
/// it went. Enter opens it.
fn call_line(t: &Arc<Theme>, r: &Row, c: &Content) -> Div {
    let edit = r.look == Look::Edit;
    let (icon, color) = if edit {
        (path::EDIT, t.c.orange)
    } else {
        (path::SESSIONS, t.c.green)
    };
    let words = match c.blocks.first() {
        Some(Block::Code(s)) if !edit => s.lines().next().unwrap_or_default().to_owned(),
        _ => r.detail().to_owned(),
    };
    let (added, removed) = c.changed;
    let count = |sign: &str, n: usize, color: Rgba| {
        (edit && n > 0).then(|| {
            div()
                .flex_none()
                .font(t.fonts.mono.clone())
                .text_size(px(t.sizes.small))
                .text_color(hsla(color))
                .child(format!("{sign}{n}"))
        })
    };
    div()
        .flex()
        .items_center()
        .gap(px(8.0))
        .min_h(px(26.0))
        .when(r.ok == Some(false), |d| {
            d.px(px(6.0))
                .rounded(px(t.radii.control))
                .bg(wash(t.c.red, 0.1))
        })
        .child(Icon::new(icon, color).size(14.0))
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
                .text_color(hsla(t.c.fg))
                .child(words),
        )
        .children(count("+", added, t.c.green))
        .children(count("−", removed, t.c.red))
        .child(hover_time(t, &r.time))
        .children(took(t, r))
        .children(status(t, r))
}

/// The work between two messages, in one line: how much of each kind, and what failed.
fn strip(t: &Arc<Theme>, r: &Row, p: &Place) -> Div {
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap_x(px(10.0))
        .min_h(px(28.0))
        .px(px(10.0))
        .rounded(px(t.radii.control))
        .border_1()
        .border_dashed()
        .border_color(hsla(t.c.line2))
        .text_size(px(t.sizes.small))
        .text_color(hsla(t.c.fg2))
        .hover(|d| d.bg(hsla(t.c.hover)))
        .cursor_pointer()
        .child(Icon::new(if p.open { path::DOWN } else { path::FORWARD }, t.c.fg3).size(12.0))
        .child(r.summary.clone())
        .when(r.fails > 0, |d| {
            d.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(3.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(hsla(t.c.red))
                    .child(Icon::new(path::CLOSE, t.c.red).size(12.0))
                    .child(format!("{} failed", r.fails)),
            )
        })
        .child(div().flex_1())
        .child(time(t, &r.time))
}

/// A skill, a slash command or a connected server's tool, as a small chip.
fn chip(t: &Arc<Theme>, r: &Row, c: &Content) -> Div {
    let (kind, name, icon, color) = match model::chip(&r.tool) {
        Some((kind @ "Skill", _)) => (kind, r.detail().to_owned(), path::SPARKLES, t.c.violet),
        Some((kind, name)) => (kind, name, path::PUZZLE, t.c.blue),
        None => ("Slash", r.summary.trim().to_owned(), path::COMMAND, t.c.fg2),
    };
    let pill = div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(6.0))
        .h(px(24.0))
        .max_w_full()
        .px(px(9.0))
        .rounded_full()
        .border_1()
        .border_color(hsla(t.c.line2))
        .text_size(px(t.sizes.small))
        .text_color(hsla(t.c.fg2))
        .child(Icon::new(icon, color).size(12.0))
        .child(kind)
        .child(
            div()
                .min_w_0()
                .truncate()
                .font(t.fonts.mono.clone())
                .text_color(hsla(t.c.fg))
                .child(name),
        );
    div()
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(pill)
                .child(div().flex_1())
                .children(took(t, r))
                .children(status(t, r)),
        )
        .when(!c.blocks.is_empty(), |d| {
            d.child(div().mt(px(6.0)).child(blocks(t, &c.blocks, 14.0)))
        })
}

/// "Answer" under a question, in a pane: it opens the pane's answer box.
fn answer_button(
    t: &Arc<Theme>,
    p: &Place,
    key: String,
    cx: &mut Context<TakoApp>,
) -> Option<gpui::Stateful<Div>> {
    let pane = p.pane.clone()?;
    let ix = p.ix;
    Some(
        div()
            .id(("watch-answer", ix))
            .mt(px(8.0))
            .flex()
            .items_center()
            .gap(px(6.0))
            .h(px(28.0))
            .px(px(10.0))
            .w(px(96.0))
            .rounded(px(t.radii.control))
            .bg(hsla(t.c.accent))
            .text_size(px(t.sizes.small))
            .font_weight(FontWeight::MEDIUM)
            .text_color(gpui::white())
            .cursor_pointer()
            .on_click(cx.listener(move |app, _, _, cx| {
                cx.stop_propagation();
                app.watch_select_in(Some(&pane), ix, cx);
                app.pane_answer(cx);
            }))
            .child("Answer")
            .child(
                div()
                    .px(px(4.0))
                    .rounded(px(3.0))
                    .bg(gpui::black().opacity(0.28))
                    .font(t.fonts.mono.clone())
                    .text_size(px(10.5))
                    .child(key),
            ),
    )
}

/// A fenced block of code: its language and a Copy button above it, coloured when the
/// language is one the scanner knows.
fn fence(t: &Arc<Theme>, lang: &str, code: &str) -> Div {
    let ansi = &t.terminal.ansi;
    let marks = syntax::tokens(lang, code)
        .into_iter()
        .map(|(range, token)| {
            let color = match token {
                Token::Keyword => ansi[5],
                Token::Text => ansi[2],
                Token::Number => ansi[3],
                Token::Call => ansi[4],
                Token::Comment => t.c.fg3,
            };
            (
                range,
                HighlightStyle {
                    color: Some(hsla(color)),
                    font_style: (token == Token::Comment).then_some(FontStyle::Italic),
                    ..HighlightStyle::default()
                },
            )
        });
    let copied = code.to_owned();
    // The id tells one block's button from another's on the same page.
    let id = code.bytes().fold(code.len(), |h, b| {
        h.wrapping_mul(31).wrapping_add(usize::from(b))
    });
    div()
        .overflow_hidden()
        .rounded(px(t.radii.control))
        .border_1()
        .border_color(hsla(t.c.line))
        .bg(hsla(t.c.term))
        .child(
            div()
                .flex()
                .items_center()
                .h(px(26.0))
                .pl(px(12.0))
                .pr(px(4.0))
                .border_b_1()
                .border_color(hsla(t.c.line))
                .text_size(px(t.sizes.small - 0.5))
                .text_color(hsla(t.c.fg3))
                .child(lang.to_owned())
                .child(div().flex_1())
                .child(
                    div()
                        .id(("watch-copy-code", id))
                        .px(px(8.0))
                        .py(px(2.0))
                        .rounded(px(4.0))
                        .cursor_pointer()
                        .hover(|d| d.bg(hsla(t.c.hover)).text_color(hsla(t.c.fg)))
                        .on_click(move |_, _, cx| {
                            cx.stop_propagation();
                            cx.write_to_clipboard(gpui::ClipboardItem::new_string(copied.clone()));
                        })
                        .child("Copy"),
                ),
        )
        .child(
            div()
                .px(px(12.0))
                .py(px(9.0))
                .font(t.fonts.mono.clone())
                .text_size(px(t.sizes.mono))
                .line_height(px(CODE_LINE))
                .child(StyledText::new(code.to_owned()).with_highlights(marks)),
        )
}

/// The picture types the page draws.
const PICTURES: [&str; 5] = ["png", "jpg", "jpeg", "gif", "webp"];

/// Whether `file` names a picture that is on this computer.
pub(super) fn is_picture(file: &str) -> bool {
    let path = std::path::Path::new(file);
    let known = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| PICTURES.contains(&e.to_ascii_lowercase().as_str()));
    known && path.is_absolute() && on_this_disk(path) && path.is_file() && holds_picture(path)
}

/// Whether the file starts as one of [`PICTURES`] does. GPUI draws any other file as an SVG
/// whatever its name says, and an SVG can name more files to read, on another host too.
fn holds_picture(path: &std::path::Path) -> bool {
    use std::io::Read as _;
    let mut head = Vec::new();
    let read = std::fs::File::open(path).and_then(|f| f.take(12).read_to_end(&mut head));
    read.is_ok()
        && (head.starts_with(b"\x89PNG\r\n\x1a\n")
            || head.starts_with(b"\xff\xd8\xff")
            || head.starts_with(b"GIF87a")
            || head.starts_with(b"GIF89a")
            || (head.starts_with(b"RIFF") && head.ends_with(b"WEBP")))
}

/// Whether `path` is on a disk of this computer by its shape alone. A transcript is the
/// agent's words: a path on another host (`\\\\host\\share`, `//host/share`) must not be
/// looked at, since on Windows asking whether it exists already signs in to that host.
fn on_this_disk(path: &std::path::Path) -> bool {
    use std::path::{Component, Prefix};
    let text = path.to_string_lossy();
    if text.starts_with("//") || text.starts_with("\\\\") {
        return false;
    }
    match path.components().next() {
        Some(Component::Prefix(p)) => matches!(p.kind(), Prefix::Disk(_)),
        Some(_) => true,
        None => false,
    }
}

/// A picture the agent read, made or put in its words: drawn small when the file is on this
/// computer, else named.
fn picture(t: &Arc<Theme>, src: &str, shows: &str) -> Div {
    let name = src.rsplit(['/', '\\']).next().unwrap_or(src).to_owned();
    let words = if shows.trim().is_empty() {
        name
    } else {
        format!("{} · {name}", shows.trim())
    };
    let thumb = if is_picture(src) {
        gpui::img(std::path::PathBuf::from(src))
            .w_full()
            .max_w(px(320.0))
            .max_h(px(180.0))
            .object_fit(gpui::ObjectFit::Contain)
            .rounded(px(6.0))
            .into_any_element()
    } else {
        div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .w(px(64.0))
            .h(px(44.0))
            .rounded(px(6.0))
            .bg(hsla(t.c.raised2))
            .child(Icon::new(path::MONITOR, t.c.fg3).size(18.0))
            .into_any_element()
    };
    div()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .p(px(8.0))
        .rounded(px(t.radii.control))
        .border_1()
        .border_color(hsla(t.c.line))
        .bg(hsla(t.c.raised))
        .w_full()
        .min_w_0()
        .max_w(px(338.0))
        .overflow_hidden()
        .child(thumb)
        .child(
            div()
                .text_size(px(t.sizes.small))
                .text_color(hsla(t.c.fg2))
                .child(format!("Image · {words}")),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Only a picture file on this computer is drawn: a transcript can name any path, and one
    /// on another host must not even be looked for.
    #[test]
    fn only_local_picture_files_are_drawn() {
        let dir = tempfile::tempdir().unwrap();
        let png = dir.path().join("shot.PNG");
        let svg = dir.path().join("shot.svg");
        let vector = b"<svg xmlns='http://www.w3.org/2000/svg'/>";
        std::fs::write(&png, b"\x89PNG\r\n\x1a\nrest").unwrap();
        std::fs::write(&svg, vector).unwrap();
        assert!(is_picture(png.to_str().unwrap()));
        let posing = dir.path().join("posing.png");
        std::fs::write(&posing, vector).unwrap();
        assert!(!is_picture(posing.to_str().unwrap()), "an SVG by content");
        assert!(
            !is_picture(svg.to_str().unwrap()),
            "not a type the page draws"
        );
        assert!(!is_picture(dir.path().join("gone.png").to_str().unwrap()));
        assert!(!is_picture("shot.png"), "relative");
        for remote in [
            "//host/share/a.png",
            "\\\\host\\share\\a.png",
            "https://example.com/a.png",
            "file:///tmp/a.png",
        ] {
            assert!(!is_picture(remote), "{remote}");
        }
        // Refused by its shape, before anything looks for the file.
        for host in ["//host/share/a.png", "\\\\host\\share\\a.png"] {
            assert!(!on_this_disk(std::path::Path::new(host)), "{host}");
        }
    }
}
