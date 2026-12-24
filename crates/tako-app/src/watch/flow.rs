//! Watch mode's page: what the agent did as one continuous column, each kind of entry in its own
//! style, told apart by a pill with its icon and colour. What was said stands out (a prompt and
//! a summary are cards, the agent's words are plain text); the work between is quiet: a call is
//! one line that says what it touched, how long it took and how it went, and what a tool gave
//! back hangs under its call on a rail.
//!
//! The list draws only what is in view, so a long page scrolls as fast as a short one.

use std::sync::Arc;

use gpui::StyledImage as _;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, Div, FontStyle, FontWeight, HighlightStyle, InteractiveElement as _,
    IntoElement, Rgba, SharedString, StatefulInteractiveElement as _, Styled as _, StyledText, div,
    px,
};

use super::filter::look_of;
use super::model::{self, Kind, Look, Row};
use super::syntax::{self, Token};
use super::text::{self, Block, Content};
use crate::app::TakoApp;
use crate::components::icon::{Glyph, Icon, path};
use crate::components::{hsla, wash};
use crate::prose::{self, Ink, Words};
use crate::selection::SelectText as _;
use crate::theme::{Theme, ink_on, over};

/// The column's widest: about 100 characters, the most that reads well.
const COLUMN: f32 = 840.0;
/// Between the column's edge and the entries; the selection's mark sits in it.
const GUTTER: f32 = 14.0;
/// How far a card's words are from its edge.
const PAD: f32 = 14.0;
/// Line height of words. j and k scroll by three.
pub(super) const LINE: f32 = 23.0;
/// Line height of code.
const CODE_LINE: f32 = 19.0;

/// Whether a row is part of the work, between what was said.
fn work(l: Look) -> bool {
    matches!(
        l,
        Look::Tool | Look::Output | Look::Edit | Look::Command | Look::Chip | Look::Error
    )
}

/// Space above a row, by what is above it: calls sit close together, a new turn stands apart.
fn space(above: Option<Look>, r: &Row) -> f32 {
    match above {
        None => 10.0,
        Some(_) if r.joined => 0.0,
        Some(_) if matches!(r.look, Look::Prompt | Look::Slash) => 30.0,
        Some(_) if r.lead => 22.0,
        Some(_) if r.look == Look::Strip || above == Some(Look::Strip) => 12.0,
        Some(a) if work(a) && work(r.look) => 3.0,
        Some(a) if work(a) || work(r.look) => 12.0,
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
    /// The last row.
    pub(super) last: bool,
    /// The selected one.
    pub(super) selected: bool,
    /// Shown whole.
    pub(super) open: bool,
    /// The agent works on, so the last reply isn't a summary yet.
    pub(super) working: bool,
    /// The answer to the call right above shows.
    pub(super) answered: bool,
    /// The pane it is in, by its session: a click goes there.
    pub(super) pane: SharedString,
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
    let hidden = r.joined && !p.answered;
    let more = more(t, c, p, cx).filter(|_| !hidden);
    let body = match look {
        _ if hidden => div(),
        Look::Prompt => {
            let turn = format!("Turn {}", r.turn);
            card(t, t.c.accent, hsla(t.c.accent_soft))
                .child(
                    head(solid(t, path::PERSON, t.c.accent, "Prompt"))
                        .child(meta(t, turn))
                        .child(div().flex_1())
                        .child(time(t, &r.time)),
                )
                .child(blocks(t, &c.blocks))
                .children(more)
        }
        Look::Reply => div()
            .child(blocks(t, &c.blocks))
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
        Look::Summary => said(t, r, c, Kind::Summary, "Summary").children(more),
        Look::Message => said(t, r, c, Kind::Message, r.kind).children(more),
        Look::Permission => card(t, t.c.orange, wash(t.c.orange, 0.09))
            .child(
                head(tag(t, path::QUESTION, t.c.orange, "Question for you"))
                    .child(div().flex_1())
                    .child(time(t, &r.time)),
            )
            .child(blocks(t, &c.blocks))
            .children(more)
            .child(answer_button(t, p, app.page_hint("watch.answer", "a"), cx)),
        Look::Thinking => thinking(t, r, c).children(more.map(|m| div().pl(px(14.0)).child(m))),
        Look::Tool | Look::Chip => call(t, r, c)
            .when(p.open && !c.blocks.is_empty(), |d| {
                d.child(rail(t, t.c.line2).mt(px(4.0)).child(blocks(t, &c.blocks)))
            })
            // A picture the agent read or made shows under its call.
            .children(r.file.as_deref().filter(|f| is_picture(f)).map(|f| {
                div()
                    .mt(px(6.0))
                    .ml(px(10.0))
                    .min_w_0()
                    .overflow_hidden()
                    .child(picture(t, f, ""))
            }))
            .children(more.filter(|_| p.open)),
        Look::Slash => head(tag(t, path::COMMAND, t.c.accent_fg, "Slash command"))
            .child(name(t, r.summary.trim()))
            .child(div().flex_1())
            .child(time(t, &r.time)),
        Look::Strip => strip(t, r, p),
        Look::Edit if p.open => edit(t, r, c).children(inset(more)),
        Look::Command if p.open => command(t, r, c).children(inset(more)),
        Look::Edit | Look::Command => call(t, r, c),
        Look::Output | Look::Error => output(t, r, c, look, more),
        Look::System => system(t, c).children(more.filter(|_| p.open)),
    };
    let named = (r.lead && !hidden).then(|| {
        div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .mb(px(8.0))
            .child(app.agent_avatar(handle, 22.0))
            .child(
                div()
                    .text_size(px(t.sizes.ui + 0.5))
                    .font_weight(FontWeight::BOLD)
                    .child(handle.split('@').next().unwrap_or(handle).to_owned()),
            )
            .child(time(t, &r.time))
    });
    let ix = p.ix;
    let pane = p.pane.clone();
    let entry = div()
        .id(("watch-entry", ix))
        .group("watch-entry")
        .relative()
        .w_full()
        .max_w(px(COLUMN))
        .px(px(GUTTER))
        .on_click(cx.listener(move |app, _, _, cx| {
            app.watch_select_in(&pane, ix, cx);
        }))
        .when(p.selected && !hidden, |d| {
            d.child(
                div()
                    .absolute()
                    .left(px(4.0))
                    .top(px(2.0))
                    .bottom(px(2.0))
                    .w(px(3.0))
                    .rounded_full()
                    .bg(hsla(t.c.accent)),
            )
        })
        .children(named)
        .child(body);
    div()
        .w_full()
        .flex()
        .flex_col()
        .items_center()
        .pt(px(if hidden { 0.0 } else { space(p.above, r) }))
        .pb(px(if p.last { 36.0 } else { 0.0 }))
        .child(entry)
        .into_any_element()
}

/// The size of words: a little larger than the app's own text.
fn body_size(t: &Theme) -> f32 {
    t.sizes.ui + 1.0
}

/// The colour of words: a step back from the text colour, which is kept for what is bold.
fn body_color(t: &Theme) -> Rgba {
    over(t.c.fg, t.c.content, 0.9)
}

/// A card for what was said: washed in its colour, with a thick edge on the left.
fn card(t: &Arc<Theme>, color: Rgba, bg: gpui::Hsla) -> Div {
    div()
        .px(px(PAD))
        .py(px(11.0))
        .rounded(px(t.radii.control))
        .border_l_3()
        .border_color(hsla(color))
        .bg(bg)
}

/// A card of `kind`, called `name`, with its words.
fn said(t: &Arc<Theme>, r: &Row, c: &Content, kind: Kind, name: &'static str) -> Div {
    let (icon, color) = look_of(t, kind);
    card(t, color, wash(color, 0.07))
        .child(
            head(tag(t, icon, color, name))
                .child(div().flex_1())
                .child(time(t, &r.time)),
        )
        .child(blocks(t, &c.blocks))
}

/// A row that starts with a pill.
fn head(pill: Div) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(8.0))
        .mb(px(7.0))
        .child(pill)
}

/// A pill: an icon and a name on a wash of their colour.
fn tag(t: &Arc<Theme>, icon: Glyph, color: Rgba, name: impl Into<SharedString>) -> Div {
    let ink = t.readable(color);
    pill(t, icon, ink, name).bg(wash(color, 0.15))
}

/// A pill filled with its colour, for what starts a turn.
fn solid(t: &Arc<Theme>, icon: Glyph, color: Rgba, name: impl Into<SharedString>) -> Div {
    pill(t, icon, ink_on(color), name).bg(hsla(color))
}

fn pill(t: &Arc<Theme>, icon: Glyph, ink: Rgba, name: impl Into<SharedString>) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(5.0))
        .h(px(20.0))
        .px(px(7.0))
        .rounded(px(6.0))
        .text_size(px(t.sizes.small - 0.5))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(hsla(ink))
        .child(Icon::new(icon, ink).size(12.0))
        .child(name.into())
}

/// A small quiet word beside a pill.
fn meta(t: &Arc<Theme>, words: String) -> Div {
    div()
        .flex_none()
        .text_size(px(t.sizes.small))
        .text_color(hsla(t.c.fg2))
        .child(words)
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
            .flex_none()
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
                app.watch_select_in(&pane, ix, cx);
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

/// What hangs under the entry it belongs to.
fn rail(t: &Arc<Theme>, line: Rgba) -> Div {
    div()
        .ml(px(10.0))
        .pl(px(12.0))
        .py(px(2.0))
        .min_w_0()
        .border_l_2()
        .border_color(hsla(line))
        .text_size(px(t.sizes.small))
}

fn thinking(t: &Arc<Theme>, r: &Row, c: &Content) -> Div {
    let (icon, color) = look_of(t, Kind::Thinking);
    let words = match c.blocks.first() {
        Some(Block::Text(r)) => r.text.clone(),
        _ => String::new(),
    };
    div()
        .child(
            head(tag(t, icon, color, "Thinking"))
                .mb(px(4.0))
                .child(div().flex_1())
                .child(hover_time(t, &r.time)),
        )
        .child(
            rail(t, wash_of(t, color))
                .italic()
                .text_size(px(t.sizes.ui))
                .line_height(px(20.0))
                .text_color(hsla(t.c.fg2))
                .child(words),
        )
}

/// A line's colour: `color` faded into the page.
fn wash_of(t: &Theme, color: Rgba) -> Rgba {
    over(color, t.c.content, 0.4)
}

/// The name of what an entry is about, in the text colour.
fn name(t: &Arc<Theme>, words: &str) -> Div {
    div()
        .min_w_0()
        .truncate()
        .font(t.fonts.mono.clone())
        .text_size(px(t.sizes.mono))
        .text_color(hsla(t.c.fg))
        .child(words.to_owned())
}

/// A file: its name first, which must never be cut, then where it is, quietly.
fn file(t: &Arc<Theme>, path: &str) -> Div {
    let (dir, file) = match path.rfind(['/', '\\']) {
        Some(i) if i + 1 < path.len() => (&path[..i], &path[i + 1..]),
        _ => ("", path),
    };
    beside(t, file, &near(dir))
}

/// The end of a long path, which tells files apart: the folders of the worktree are the same
/// on every line.
fn near(path: &str) -> String {
    let sep = if path.contains('/') { '/' } else { '\\' };
    let parts: Vec<&str> = path.split(sep).filter(|p| !p.is_empty()).collect();
    match parts.len().checked_sub(3) {
        Some(cut) if cut > 0 => format!("…{sep}{}", parts[cut..].join(&sep.to_string())),
        _ => path.to_owned(),
    }
}

/// A name that is never cut, and what places it beside it.
fn beside(t: &Arc<Theme>, words: &str, place: &str) -> Div {
    div()
        .flex()
        .flex_1()
        .items_baseline()
        .gap(px(8.0))
        .min_w_0()
        .overflow_hidden()
        .child(
            name(t, words)
                .font_weight(FontWeight::MEDIUM)
                .flex_shrink_0()
                .max_w(gpui::relative(0.85)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .font(t.fonts.mono.clone())
                .text_size(px(t.sizes.small - 0.5))
                .text_color(hsla(t.c.fg3))
                .child(place.to_owned()),
        )
}

/// A call's pill: its tool, in the colour of its kind.
fn tool_tag(t: &Arc<Theme>, r: &Row) -> Div {
    let kind = Kind::of(r.look).unwrap_or(Kind::Tool);
    let (icon, color) = look_of(t, kind);
    match (r.look, model::chip(&r.tool)) {
        (Look::Chip, Some((kind @ "Skill", _))) => tag(t, path::SPARKLES, t.c.violet, kind),
        (Look::Chip, Some((kind, _))) => tag(t, path::PUZZLE, t.c.blue, kind),
        (Look::Tool, _) if !r.tool.is_empty() => tag(t, tool_icon(&r.tool), color, r.tool.clone()),
        _ if r.tool.is_empty() => tag(t, icon, color, r.kind),
        _ => tag(t, icon, color, r.tool.clone()),
    }
}

/// A call as one line: its tool, what it works on, how long it took and how it went. Enter
/// opens it.
fn call(t: &Arc<Theme>, r: &Row, c: &Content) -> Div {
    let about = match (r.look, model::chip(&r.tool), &r.file) {
        (Look::Command, ..) => {
            let first = match c.blocks.first() {
                Some(Block::Code(s)) => s.lines().next().unwrap_or_default().to_owned(),
                _ => r.detail().to_owned(),
            };
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .font(t.fonts.mono.clone())
                .text_size(px(t.sizes.mono))
                .text_color(hsla(t.c.fg))
                .child(code_text(t, "sh", &first))
        }
        (Look::Chip, Some((_, name_of)), _) if !name_of.is_empty() => {
            div().flex_1().min_w_0().child(name(t, &name_of))
        }
        (Look::Tool, ..) if let Some(words) = text::sought(r) => match &r.file {
            Some(f) => beside(t, &words, &format!("in {}", near(f))),
            None => beside(t, &words, ""),
        },
        (Look::Tool | Look::Edit, _, Some(f)) => file(t, f),
        _ => div().flex_1().min_w_0().child(name(t, r.detail())),
    };
    let line = div()
        .flex()
        .items_center()
        .gap(px(8.0))
        .min_h(px(26.0))
        .when(r.ok == Some(false), |d| {
            d.mx(px(-6.0))
                .px(px(6.0))
                .rounded(px(t.radii.control))
                .bg(wash(t.c.red, 0.09))
        })
        .child(tool_tag(t, r))
        .child(about)
        .children(changed(t, c))
        .child(hover_time(t, &r.time))
        .children(took(t, r))
        .children(status(t, r));
    div().child(line)
}

/// The lines an edit adds and removes, as two small pills.
fn changed(t: &Arc<Theme>, c: &Content) -> Option<Div> {
    let (added, removed) = c.changed;
    let count = |sign: &str, n: usize, color: Rgba| {
        (n > 0).then(|| {
            div()
                .px(px(5.0))
                .rounded(px(4.0))
                .bg(wash(color, 0.14))
                .text_color(hsla(t.readable(color)))
                .child(format!("{sign}{n}"))
        })
    };
    (added + removed > 0).then(|| {
        div()
            .flex()
            .flex_none()
            .gap(px(4.0))
            .font(t.fonts.mono.clone())
            .text_size(px(t.sizes.small - 0.5))
            .font_weight(FontWeight::MEDIUM)
            .children(count("+", added, t.c.green))
            .children(count("−", removed, t.c.red))
    })
}

/// The box an open command or edit is drawn in.
fn panel(t: &Arc<Theme>) -> Div {
    div()
        .overflow_hidden()
        .border_1()
        .border_color(hsla(t.c.line2))
        .rounded(px(t.radii.panel))
        .bg(hsla(t.c.term))
}

/// The line over an open command or edit.
fn panel_head(t: &Arc<Theme>, r: &Row) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(8.0))
        .px(px(9.0))
        .py(px(6.0))
        .bg(hsla(t.c.raised))
        .border_b_1()
        .border_color(hsla(t.c.line))
        .child(tool_tag(t, r))
}

fn command(t: &Arc<Theme>, r: &Row, c: &Content) -> Div {
    let words = match c.blocks.first() {
        Some(Block::Code(s)) => s.clone(),
        _ => r.detail().to_owned(),
    };
    panel(t)
        .child(
            panel_head(t, r)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(px(t.sizes.small))
                        .text_color(hsla(t.c.fg2))
                        .child(text::purpose(r).unwrap_or_default()),
                )
                .child(hover_time(t, &r.time))
                .children(took(t, r))
                .children(status(t, r)),
        )
        .child(
            div()
                .flex()
                .gap(px(8.0))
                .px(px(PAD))
                .py(px(9.0))
                .font(t.fonts.mono.clone())
                .text_size(px(t.sizes.mono))
                .line_height(px(CODE_LINE))
                .child(
                    div()
                        .flex_none()
                        .font_weight(FontWeight::BOLD)
                        .text_color(hsla(t.c.green))
                        .child("$"),
                )
                .child(div().flex_1().min_w_0().child(code_text(t, "sh", &words))),
        )
}

fn edit(t: &Arc<Theme>, r: &Row, c: &Content) -> Div {
    let named = r.file.as_deref().unwrap_or_else(|| r.detail());
    let lang = named.rsplit('.').next().unwrap_or_default();
    panel(t)
        .child(
            panel_head(t, r)
                .child(file(t, named))
                .children(changed(t, c))
                .child(hover_time(t, &r.time))
                .children(status(t, r)),
        )
        .children(c.blocks.iter().map(|b| match b {
            Block::Diff(lines) => diff(t, lang, lines),
            Block::Code(s) => mono(t, s).px(px(PAD)).py(px(8.0)),
            _ => div(),
        }))
}

fn diff(t: &Arc<Theme>, lang: &str, lines: &[(char, String)]) -> Div {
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
                .when_some(color, |d, c| d.bg(wash(c, 0.13)))
                .child(
                    div()
                        .w(px(16.0))
                        .flex_none()
                        .font_weight(FontWeight::BOLD)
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
                        .child(code_text(t, lang, line)),
                )
        }))
}

/// What a tool gave back, on a rail under its call; on its own when the call isn't shown. A
/// read's or a search's is one line until it is opened, and a failure is red wherever it is.
fn output(
    t: &Arc<Theme>,
    r: &Row,
    c: &Content,
    look: Look,
    more: Option<gpui::Stateful<Div>>,
) -> Div {
    let failed = look == Look::Error;
    let alone = (!r.joined || failed).then(|| {
        let kind = Kind::of(look).unwrap_or(Kind::Result);
        let (icon, color) = look_of(t, kind);
        let name = match (failed, r.tool.is_empty()) {
            (true, _) if r.joined => "Why it failed".to_owned(),
            (true, true) => "Error".to_owned(),
            (true, false) => format!("{} failed", r.tool),
            (false, true) => r.kind.to_owned(),
            (false, false) => format!("{} output", r.tool),
        };
        head(tag(t, icon, color, name))
            .mb(px(4.0))
            .child(div().flex_1())
            .child(hover_time(t, &r.time))
    });
    if c.blocks.is_empty() {
        // One line: what came back, and how much.
        return div().children(alone).child(
            rail(t, t.c.line2)
                .flex()
                .items_center()
                .gap(px(8.0))
                .text_color(hsla(t.c.fg3))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .font(t.fonts.mono.clone())
                        .child(r.summary.clone()),
                )
                .children(more.map(|m| m.mt(px(0.0)))),
        );
    }
    let ink = if failed { t.c.fg } else { t.c.fg2 };
    let words = div()
        .children(c.blocks.iter().map(|b| match b {
            Block::Code(s) => mono(t, s).text_color(hsla(ink)),
            _ => div(),
        }))
        .children(more);
    if failed {
        return div()
            .mt(px(4.0))
            .px(px(PAD))
            .py(px(9.0))
            .rounded(px(t.radii.control))
            .border_l_3()
            .border_color(hsla(t.c.red))
            .bg(wash(t.c.red, 0.08))
            .children(alone)
            .child(words);
    }
    div()
        .children(alone)
        .child(rail(t, t.c.line2).mt(px(2.0)).mb(px(4.0)).child(words))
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
fn blocks(t: &Arc<Theme>, blocks: &[Block]) -> Div {
    let size = body_size(t);
    div()
        .text_size(px(size))
        .line_height(px(LINE.max(size * 1.6)))
        .text_color(hsla(body_color(t)))
        .children(blocks.iter().enumerate().map(|(i, b)| {
            let above = i.checked_sub(1).map(|i| &blocks[i]);
            let gap = match (above, b) {
                (None, _) => 0.0,
                (Some(Block::Item(..)), Block::Item(..)) => 4.0,
                (_, Block::Heading(..)) => 18.0,
                (Some(Block::Heading(..)), _) => 6.0,
                _ => 11.0,
            };
            block(t, b, size).mt(px(gap))
        }))
}

fn block(t: &Arc<Theme>, b: &Block, size: f32) -> Div {
    match b {
        Block::Text(r) => div().child(rich(t, r)),
        Block::Heading(level, r) => div()
            .text_size(px(match level {
                1 => size + 5.0,
                2 => size + 2.5,
                3 => size + 1.0,
                _ => size,
            }))
            .font_weight(FontWeight::BOLD)
            .text_color(hsla(t.c.fg))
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
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(hsla(t.c.accent_fg))
                        .child(bullet.clone()),
                )
                .child(div().flex_1().min_w_0().child(rich(t, r)))
        }
        Block::Quote(r) => div()
            .pl(px(12.0))
            .border_l_2()
            .border_color(hsla(t.c.accent_ring))
            .text_color(hsla(t.c.fg2))
            .child(rich(t, r)),
        Block::Code(s) => mono(t, s)
            .px(px(12.0))
            .py(px(9.0))
            .rounded(px(t.radii.control))
            .border_1()
            .border_color(hsla(t.c.line))
            .bg(hsla(t.c.term)),
        Block::Table(head, rows) => prose::table(t, head, rows),
        Block::Fence(lang, code) => fence(t, lang, code),
        Block::Image(src, shows) => picture(t, src, shows),
        Block::Rule => div().h(px(1.0)).w_full().bg(hsla(t.c.line)),
        Block::Diff(lines) => diff(t, "", lines),
    }
}

/// Words with what stands out in them: bold in the full text colour, code on a pill of its own,
/// and pills for a check's result, a priority, a task.
fn rich(t: &Arc<Theme>, w: &Words) -> Div {
    let cyan = t.terminal.ansi[6];
    let ink = Ink {
        bold: Some(t.c.fg),
        code: Some((t.readable(cyan), over(cyan, t.c.content, 0.13))),
    };
    prose::words_in(t, w, ink)
}

/// Code in the theme's terminal colours, when the scanner knows the language.
fn code_text(t: &Arc<Theme>, lang: &str, code: &str) -> StyledText {
    let ansi = &t.terminal.ansi;
    let marks: Vec<_> = syntax::tokens(lang, code)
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
        })
        .collect();
    StyledText::new(code.to_owned()).with_highlights(marks)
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
        false => tag(t, path::CLOSE, t.c.red, "failed"),
    })
}

/// What isn't picked between two entries, in one line: how much of each kind. Enter opens it.
fn strip(t: &Arc<Theme>, r: &Row, p: &Place) -> Div {
    let parts = r.folds.iter().map(|(kind, n)| {
        let words = model::counted(*kind, *n);
        let (icon, color) = look_of(t, *kind);
        if *kind == Kind::Error {
            return tag(t, icon, color, words);
        }
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(5.0))
            .child(Icon::new(icon, color).size(12.0))
            .child(words)
    });
    div()
        .flex()
        .items_center()
        .gap(px(8.0))
        .min_h(px(28.0))
        .px(px(9.0))
        .rounded(px(t.radii.control))
        .bg(hsla(t.c.raised))
        .text_size(px(t.sizes.small))
        .text_color(hsla(t.c.fg2))
        .hover(|d| d.bg(hsla(t.c.hover)))
        .cursor_pointer()
        .child(Icon::new(if p.open { path::DOWN } else { path::FORWARD }, t.c.fg3).size(12.0))
        .child(
            div()
                .flex()
                .flex_1()
                .flex_wrap()
                .items_center()
                .gap_x(px(14.0))
                .gap_y(px(3.0))
                .py(px(4.0))
                .children(parts),
        )
        .child(time(t, &r.time))
}

/// "Answer" under a question: it opens the pane's answer box.
fn answer_button(
    t: &Arc<Theme>,
    p: &Place,
    key: String,
    cx: &mut Context<TakoApp>,
) -> gpui::Stateful<Div> {
    let pane = p.pane.clone();
    let ix = p.ix;
    let ink = hsla(ink_on(t.c.accent));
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
        .text_color(ink)
        .cursor_pointer()
        .on_click(cx.listener(move |app, _, _, cx| {
            cx.stop_propagation();
            app.watch_select_in(&pane, ix, cx);
            app.pane_answer(cx);
        }))
        .child("Answer")
        .child(
            div()
                .px(px(4.0))
                .rounded(px(3.0))
                .bg(gpui::black().opacity(0.16))
                .font(t.fonts.mono.clone())
                .text_size(px(10.5))
                .child(key),
        )
}

/// A fenced block of code: its language and a Copy button above it, coloured when the
/// language is one the scanner knows.
fn fence(t: &Arc<Theme>, lang: &str, code: &str) -> Div {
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
                .child(code_text(t, lang, code)),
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
    fn a_long_path_keeps_its_end() {
        assert_eq!(near("/home/me/wt/shop/src/orders"), "…/shop/src/orders");
        assert_eq!(near("src/orders"), "src/orders");
        assert_eq!(near("C:\\wt\\shop\\src\\orders"), "…\\shop\\src\\orders");
        assert_eq!(near(""), "");
    }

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
