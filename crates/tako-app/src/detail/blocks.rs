//! Draws a stage's content, each kind in its own style: a result in its status's colour, an
//! error and a command as a terminal, files and checks as lists, a handoff as a message, a
//! decision as a dashed note, a question as something to answer, and what the agent read as a
//! folded sheet.

use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, Div, FontWeight, InteractiveElement as _, IntoElement, Rgba, SharedString,
    StatefulInteractiveElement as _, Styled as _, div, px,
};

use super::stage::{Block, Check, File};
use crate::app::TakoApp;
use crate::components::icon::{Glyph, Icon, path};
use crate::components::{hsla, wash};
use crate::flow::view::{color, status_sign};
use crate::prose::{box_head, boxed, count, line, mono, prose, tick};
use crate::selection::SelectText as _;
use crate::theme::Theme;

/// Body text in the details.
pub(super) const TEXT: f32 = 13.0;

/// A block's heading: an icon, its name, and a dimmer note on the right.
fn heading(t: &Arc<Theme>, icon: Glyph, title: &str, meta: impl Into<SharedString>) -> Div {
    let meta: SharedString = meta.into();
    box_head(t)
        .child(Icon::new(icon, t.c.fg3).size(14.0))
        .child(div().flex_1().min_w_0().child(title.to_owned()))
        .when(!meta.is_empty(), |d| d.child(dim(t, meta)))
}

fn dim(t: &Theme, text: impl Into<SharedString>) -> Div {
    div()
        .flex_none()
        .text_size(px(t.sizes.small))
        .font_weight(FontWeight::NORMAL)
        .text_color(hsla(t.c.fg3))
        .child(text.into())
}

/// How something ended, filled with its status's colour.
pub(super) fn result(t: &Arc<Theme>, status: &str, title: &str, text: &str) -> Div {
    let c = color(t, status);
    div()
        .flex()
        .flex_row()
        .gap(px(11.0))
        .px(px(13.0))
        .py(px(12.0))
        .rounded(px(t.radii.panel + 1.0))
        .bg(wash(c, 0.14))
        .border_1()
        .border_color(wash(c, 0.42))
        .child(status_sign(t, status, 20.0))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(2.0))
                .child(
                    div()
                        .text_size(px(13.5))
                        .line_height(px(20.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(hsla(c))
                        .child(title.to_owned()),
                )
                .when(!text.trim().is_empty(), |d| d.child(prose(t, text, TEXT))),
        )
}

fn error(t: &Arc<Theme>, meta: &str, text: &str) -> Div {
    let c = t.c.red;
    boxed(t)
        .border_color(wash(c, 0.42))
        .child(
            box_head(t)
                .bg(wash(c, 0.14))
                .border_color(wash(c, 0.42))
                .text_color(hsla(c))
                .child(Icon::new(path::RISK, c).size(14.0))
                .child(div().flex_1().child("What went wrong"))
                .when(!meta.is_empty(), |d| d.child(dim(t, meta.to_owned()))),
        )
        .child(terminal(t, text))
}

/// Lines as a terminal shows them: prompts, failures and passes stand out.
fn terminal(t: &Arc<Theme>, text: &str) -> Div {
    mono(t, "")
        .px(px(12.0))
        .py(px(9.0))
        .children(text.lines().take(LINES).map(|l| {
            let low = l.to_ascii_lowercase();
            let hot = ["error", "failed", "panicked", "conflict"]
                .iter()
                .any(|w| low.contains(w));
            let ok = low.trim_end().ends_with(" ok") || low.contains("passed");
            let row = div().min_h(px(18.0));
            if let Some(cmd) = l.strip_prefix("$ ") {
                return row
                    .flex()
                    .flex_row()
                    .gap(px(8.0))
                    .child(div().flex_none().text_color(hsla(t.c.green)).child("$"))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_color(hsla(t.c.fg))
                            .child(cmd.to_owned()),
                    );
            }
            row.when(hot, |d| d.text_color(hsla(t.c.red)))
                .when(ok && !hot, |d| d.text_color(hsla(t.c.green)))
                .child(l.to_owned())
        }))
}

/// The most lines a terminal block draws.
const LINES: usize = 300;
/// The most files a list draws.
const FILES: usize = 60;

fn files(t: &Arc<Theme>, title: &str, list: &[File]) -> Div {
    let (added, removed) = list
        .iter()
        .filter_map(|f| f.lines)
        .fold((0, 0), |a, b| (a.0 + b.0, a.1 + b.1));
    let total = if list.len() == 1 {
        "1 file".to_owned()
    } else {
        format!("{} files", list.len())
    };
    let rows = list.iter().take(FILES).map(|f| {
        div()
            .flex()
            .flex_row()
            .items_start()
            .gap(px(9.0))
            .px(px(12.0))
            .py(px(4.0))
            .child(letter(t, &f.kind))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .font(t.fonts.mono.clone())
                            .text_size(px(t.sizes.small))
                            .line_height(px(18.0))
                            .text_color(hsla(t.c.fg))
                            .child(f.path.clone()),
                    )
                    .when(!f.note.is_empty(), |d| {
                        d.child(
                            line(t, &f.note)
                                .text_size(px(12.0))
                                .line_height(px(17.0))
                                .text_color(hsla(t.c.fg2)),
                        )
                    }),
            )
            .children(f.lines.map(|n| counts(t, n)))
    });
    boxed(t)
        .child(
            heading(t, path::DOC, title, total).when(added + removed > 0, |d| {
                d.child(counts(t, (added, removed)))
            }),
        )
        .child(div().py(px(5.0)).children(rows))
        .when(list.len() > FILES, |d| {
            d.child(
                dim(t, format!("{} more", list.len() - FILES))
                    .px(px(12.0))
                    .pb(px(8.0)),
            )
        })
}

/// What happened to a file, as one letter.
pub(super) fn letter(t: &Theme, kind: &str) -> Div {
    let (letter, c): (&'static str, Rgba) = match kind {
        "added" => ("A", t.c.green),
        "modified" => ("M", t.c.orange),
        "deleted" => ("D", t.c.red),
        _ => ("·", t.c.gray),
    };
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(16.0))
        .mt(px(1.0))
        .rounded(px(4.0))
        .bg(wash(c, 0.15))
        .font(t.fonts.mono.clone())
        .text_size(px(10.5))
        .font_weight(FontWeight::BOLD)
        .text_color(hsla(c))
        .child(letter)
}

/// `+31 −6`.
fn counts(t: &Arc<Theme>, (added, removed): (u32, u32)) -> Div {
    div()
        .flex()
        .flex_none()
        .flex_row()
        .gap(px(6.0))
        .font(t.fonts.mono.clone())
        .text_size(px(t.sizes.small - 0.5))
        .line_height(px(18.0))
        .font_weight(FontWeight::MEDIUM)
        .child(div().text_color(hsla(t.c.green)).child(format!("+{added}")))
        .child(div().text_color(hsla(t.c.red)).child(format!("−{removed}")))
}

/// What was checked, with a pill for the whole.
pub(super) fn checks(t: &Arc<Theme>, title: &str, list: &[Check]) -> Div {
    let failed = list.iter().filter(|c| c.status == "failed").count();
    let (status, words) = if failed > 0 {
        ("failed", format!("{failed} failed"))
    } else if list.iter().all(|c| c.status == "passed") {
        ("passed", "All passed".to_owned())
    } else {
        ("running", "Running".to_owned())
    };
    let c = color(t, status);
    let rows = list.iter().enumerate().map(|(i, k)| {
        div()
            .flex()
            .flex_row()
            .items_start()
            .gap(px(9.0))
            .px(px(12.0))
            .py(px(7.0))
            .when(i > 0, |d| d.border_t_1().border_color(hsla(t.c.line)))
            .child(status_sign(t, &k.status, 18.0))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(3.0))
                    .child(
                        div()
                            .line_height(px(18.0))
                            .font_weight(FontWeight::MEDIUM)
                            .child(k.name.clone()),
                    )
                    .when(!k.note.is_empty(), |d| {
                        d.child(
                            line(t, &k.note)
                                .line_height(px(18.0))
                                .text_color(hsla(t.c.fg2)),
                        )
                    })
                    .when(!k.more.is_empty(), |d| d.child(prose(t, &k.more, 12.0))),
            )
    });
    boxed(t)
        .border_color(wash(c, 0.42))
        .text_size(px(12.5))
        .child(
            heading(t, path::SHIELD, title, "").child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .h(px(20.0))
                    .px(px(8.0))
                    .rounded(px(10.0))
                    .bg(wash(c, 0.15))
                    .text_size(px(t.sizes.small))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(hsla(c))
                    .child(words),
            ),
        )
        .children(rows)
}

/// Lines with a box each, ticked when met.
pub(super) fn ticks(t: &Arc<Theme>, list: &[(bool, String)]) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .children(list.iter().map(|(met, text)| {
            div()
                .flex()
                .flex_row()
                .items_start()
                .gap(px(9.0))
                .child(div().pt(px(2.0)).child(tick(t, *met)))
                .child(
                    line(t, text)
                        .flex_1()
                        .text_size(px(TEXT))
                        .line_height(px(TEXT * 1.55)),
                )
        }))
}

/// A decision: a dashed note.
pub(super) fn decision(t: &Arc<Theme>, text: &str, meta: &str) -> Div {
    div()
        .flex()
        .flex_row()
        .gap(px(10.0))
        .px(px(12.0))
        .py(px(10.0))
        .rounded(px(t.radii.panel + 1.0))
        .border_1()
        .border_dashed()
        .border_color(wash(t.c.violet, 0.6))
        .child(
            div()
                .pt(px(2.0))
                .child(Icon::new(path::FLAG, t.c.violet).size(15.0)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(2.0))
                .child(prose(t, text, TEXT).font_weight(FontWeight::MEDIUM))
                .when(!meta.is_empty(), |d| {
                    d.child(
                        div()
                            .text_size(px(12.0))
                            .line_height(px(17.0))
                            .text_color(hsla(t.c.fg3))
                            .child(meta.to_owned()),
                    )
                }),
        )
}

fn ask(t: &Arc<Theme>, title: &str, text: &str, options: &[String]) -> Div {
    let c = t.c.orange;
    div()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .px(px(13.0))
        .py(px(12.0))
        .rounded(px(t.radii.panel + 1.0))
        .bg(wash(c, 0.14))
        .border_1()
        .border_color(wash(c, 0.42))
        .child(
            div()
                .flex()
                .flex_row()
                .items_start()
                .gap(px(8.0))
                .child(
                    div()
                        .pt(px(3.0))
                        .child(Icon::new(path::QUESTION, c).size(15.0)),
                )
                .child(
                    line(t, title)
                        .flex_1()
                        .text_size(px(13.5))
                        .line_height(px(20.0))
                        .font_weight(FontWeight::SEMIBOLD),
                ),
        )
        .when(!text.trim().is_empty(), |d| d.child(prose(t, text, TEXT)))
        .when(!options.is_empty(), |d| {
            d.child(
                div()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .gap(px(6.0))
                    .pt(px(2.0))
                    .children(options.iter().map(|o| {
                        div()
                            .px(px(10.0))
                            .py(px(3.0))
                            .rounded(px(13.0))
                            .border_1()
                            .border_color(wash(c, 0.42))
                            .text_size(px(12.0))
                            .line_height(px(18.0))
                            .child(o.clone())
                    })),
            )
        })
}

impl TakoApp {
    /// One agent's words to the next, beside its face.
    pub(super) fn message(&self, from: &str, note: &str, when: &str, text: &str) -> Div {
        let t = &self.theme;
        div()
            .flex()
            .flex_row()
            .gap(px(10.0))
            .child(self.agent_avatar(from, 26.0))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .px(px(12.0))
                    .py(px(9.0))
                    .rounded(px(11.0))
                    .rounded_tl(px(4.0))
                    .bg(hsla(t.c.raised2))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .flex_wrap()
                            .items_center()
                            .gap(px(6.0))
                            .mb(px(3.0))
                            .text_size(px(12.0))
                            .line_height(px(17.0))
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(from.to_owned()),
                            )
                            .child(div().text_color(hsla(t.c.fg2)).child(note.to_owned()))
                            .child(dim(t, when.to_owned())),
                    )
                    .child(prose(t, text, TEXT)),
            )
    }

    /// One block of the details.
    pub(super) fn block(&self, b: &Block, cx: &mut Context<Self>) -> AnyElement {
        let t = &self.theme;
        match b {
            Block::Result {
                status,
                title,
                text,
            } => result(t, status, title, text),
            Block::Error { meta, text } => error(t, meta, text),
            Block::Command { title, text } => boxed(t)
                .child(heading(t, path::SESSIONS, title, ""))
                .child(terminal(t, text)),
            Block::Files { title, files: list } => files(t, title, list),
            Block::Checks(list) => checks(t, "Checks", list),
            Block::Criteria(list) => {
                let met = list.iter().filter(|(m, _)| *m).count();
                boxed(t)
                    .child(heading(
                        t,
                        path::CRITERIA,
                        "Acceptance criteria",
                        format!("{met} of {} met", list.len()),
                    ))
                    .child(div().px(px(12.0)).py(px(10.0)).child(ticks(t, list)))
            }
            Block::Message {
                from,
                to,
                when,
                text,
            } => self.message(from, &format!("to {to}"), when, text),
            Block::Decision { text, meta } => decision(t, text, meta),
            Block::Ask {
                title,
                text,
                options,
            } => ask(t, title, text, options),
            Block::Brief(text) => return self.brief(text, cx),
            Block::Prose { title, text } => div()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .when(!title.is_empty(), |d| {
                    d.child(
                        div()
                            .text_size(px(12.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(hsla(t.c.fg2))
                            .child(title.clone()),
                    )
                })
                .child(prose(t, text, TEXT)),
        }
        .into_any_element()
    }

    /// What the agent read, folded until it is asked for.
    fn brief(&self, text: &str, cx: &mut Context<Self>) -> AnyElement {
        let t = &self.theme;
        let open = self.detail.as_ref().is_some_and(|d| d.brief);
        let words = count(text);
        boxed(t)
            .child(
                box_head(t)
                    .id("stage-brief")
                    .when(!open, |d| d.border_b_0())
                    .cursor_pointer()
                    .hover(|s| s.bg(hsla(t.c.hover)))
                    .on_click(cx.listener(|app, _, _, cx| app.detail_brief(cx)))
                    .child(
                        Icon::new(if open { path::DOWN } else { path::FORWARD }, t.c.fg3)
                            .size(14.0),
                    )
                    .child(div().flex_1().child("What it received"))
                    .child(dim(
                        t,
                        if words == 1 {
                            "1 word".to_owned()
                        } else {
                            format!("{words} words")
                        },
                    ))
                    .child(crate::components::badge::Kbd::new(
                        t,
                        self.keys_of("task.brief@task"),
                    )),
            )
            .when(open, |d| {
                d.child(
                    prose(t, text, 12.5)
                        .px(px(14.0))
                        .py(px(12.0))
                        .text_color(hsla(t.c.fg2)),
                )
            })
            .into_any_element()
    }
}
