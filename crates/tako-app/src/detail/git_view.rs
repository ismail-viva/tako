//! Draws the Git tab: a card per workspace with its commits on a rail, and the selected commit's
//! message, files and changed lines beside them.

use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, Div, FontWeight, InteractiveElement as _, IntoElement, Rgba, SharedString,
    StatefulInteractiveElement as _, Styled as _, div, px,
};

use super::git::{Branch, GitTab, Is, Row, Side, count, short};
use super::view::{PAD, dim, pill, wchip};
use super::work::{chip, group};
use crate::app::TakoApp;
use crate::components::badge::Kbd;
use crate::components::button::{Button, ButtonKind};
use crate::components::icon::{Icon, path};
use crate::components::{hsla, wash};
use crate::flow::view::color;
use crate::prose::{box_head, boxed, diff, mono, prose};
use crate::selection::SelectText as _;
use crate::theme::Theme;

/// A row's height.
const ROW: f32 = 50.0;
/// The rail's width, and where its line is.
const RAIL: f32 = 40.0;
const LINE: f32 = 23.0;
/// Narrower than this, a row leaves its hash out.
const TIGHT: f32 = 620.0;
/// The most files a commit lists.
const FILES: usize = 200;

/// `+31 −6`, a part left out when it is nothing.
fn counts(t: &Theme, (added, removed): (u32, u32)) -> Div {
    let part = |sign: &str, n: u32, c: Rgba| {
        (n > 0).then(|| div().text_color(hsla(c)).child(format!("{sign}{n}")))
    };
    div()
        .flex()
        .flex_none()
        .flex_row()
        .gap(px(6.0))
        .font(t.fonts.mono.clone())
        .text_size(px(t.sizes.small - 0.5))
        .font_weight(FontWeight::MEDIUM)
        .children(part("+", added, t.c.green))
        .children(part("−", removed, t.c.red))
}

/// A branch's name; the work branch stands out.
fn branch(t: &Theme, name: &str, on: bool) -> Div {
    let c = if on { t.c.accent_fg } else { t.c.fg2 };
    div()
        .flex()
        .flex_row()
        .items_center()
        .min_w_0()
        .gap(px(5.0))
        .px(px(8.0))
        .py(px(1.0))
        .rounded(px(6.0))
        .bg(if on {
            wash(t.c.accent_fg, 0.14)
        } else {
            hsla(t.c.raised2)
        })
        .font(t.fonts.mono.clone())
        .text_size(px(11.5))
        .line_height(px(18.0))
        .text_color(hsla(c))
        .when(!on, |d| {
            d.child(Icon::new(path::BRANCH, t.c.fg2).size(13.0))
        })
        .child(div().min_w_0().truncate().child(name.to_owned()))
}

impl TakoApp {
    /// The branches, and which of them to show.
    pub(super) fn git_view(&self, g: &GitTab, cx: &mut Context<Self>) -> AnyElement {
        let t = Arc::clone(&self.theme);
        let total: usize = g.all.iter().map(|b| b.ahead).sum();
        let one = |i: Option<usize>, name: String, n: usize| {
            chip(&t, ("git-only", i.map_or(0, |i| i + 1)), g.only == i)
                .child(name)
                .child(div().text_color(hsla(t.c.fg3)).child(n.to_string()))
        };
        let mut chips = vec![
            one(None, "All".into(), total)
                .on_click(cx.listener(|app, _, _, cx| app.git_only(None, cx))),
        ];
        for (i, b) in g.all.iter().enumerate() {
            chips.push(
                one(Some(i), b.name.clone(), b.ahead)
                    .on_click(cx.listener(move |app, _, _, cx| app.git_only(Some(i), cx))),
            );
        }
        let bar = div()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(px(8.0))
            .child(group(&t).flex_wrap().children(chips))
            .child(Kbd::new(&t, "h"))
            .child(Kbd::new(&t, "l"))
            .child(div().flex_1())
            .child(dim(
                &t,
                format!(
                    "{} in {}",
                    count(total, "commit"),
                    count(g.all.len(), "workspace")
                ),
            ));
        let cards: Vec<AnyElement> = g
            .shown()
            .map(|b| self.branch_card(b, &g.at, cx).into_any_element())
            .collect();
        div()
            .flex()
            .flex_col()
            .gap(px(16.0))
            .px(px(PAD))
            .pt(px(14.0))
            .pb(px(32.0))
            .child(bar)
            .children(cards)
            .into_any_element()
    }

    fn branch_card(&self, b: &Branch, at: &str, cx: &mut Context<Self>) -> Div {
        let t = &self.theme;
        let head = div()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap_x(px(9.0))
            .gap_y(px(6.0))
            .px(px(14.0))
            .py(px(9.0))
            .border_b_1()
            .border_color(hsla(t.c.line))
            .text_size(px(12.5))
            .child(wchip(self, &b.code))
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(b.name.clone()),
            )
            .child(branch(t, &b.base, false))
            .child(div().text_color(hsla(t.c.fg3)).child("→"))
            .child(branch(t, &b.branch, true))
            .child(div().flex_1())
            .when(b.moved > 0, |d| {
                d.child(pill(
                    t,
                    format!("{} moved on by {}", b.base, b.moved),
                    t.c.yellow,
                ))
            })
            .child(if b.merged {
                pill(t, "Merged", t.c.green)
            } else {
                pill(t, format!("{} ahead", b.ahead), t.c.gray)
            })
            .child(counts(t, b.lines));
        let last = b.rows.len().saturating_sub(1);
        let rows: Vec<AnyElement> = b
            .rows
            .iter()
            .enumerate()
            .map(|(i, r)| {
                self.git_row(b, r, (i == 0, i == last), r.key == at, cx)
                    .into_any_element()
            })
            .collect();
        div()
            .rounded(px(12.0))
            .border_1()
            .border_color(hsla(t.c.line))
            .bg(hsla(t.c.raised))
            .overflow_hidden()
            .child(head)
            .children(rows)
    }

    fn git_row(
        &self,
        b: &Branch,
        r: &Row,
        (top, end): (bool, bool),
        on: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let t = &self.theme;
        let tint = self.ws_color_of(&b.code).map_or(t.c.fg2, |c| t.readable(c));
        let gone = r.is == Is::Gone;
        let who = div()
            .flex()
            .flex_row()
            .items_center()
            .min_w_0()
            .gap(px(6.0))
            .text_size(px(11.5))
            .line_height(px(17.0))
            .text_color(hsla(t.c.fg2))
            .when(r.made.as_ref().is_some_and(|m| m.agent.is_some()), |d| {
                d.child(self.agent_avatar(&r.who, 15.0))
            })
            .child(div().flex_none().child(r.who.clone()))
            .children(r.made.as_ref().map(|m| {
                let c = if gone { t.c.gray } else { color(t, &m.status) };
                pill(t, m.name.clone(), c).h(px(17.0)).text_size(px(10.5))
            }))
            .when(!r.note.is_empty(), |d| {
                d.child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_color(hsla(t.c.fg3))
                        .child(r.note.clone()),
                )
            });
        let title = div()
            .truncate()
            .text_size(px(13.0))
            .line_height(px(19.0))
            .font_weight(FontWeight::MEDIUM)
            .text_color(hsla(match r.is {
                Is::Working => color(t, "running"),
                Is::Gone => t.c.fg3,
                _ => t.c.fg,
            }))
            .when(gone, |d| d.line_through())
            .child(r.title.clone());
        let tight = self
            .detail
            .as_ref()
            .is_some_and(|d| (1.0..TIGHT).contains(&d.git.width.get().0));
        let key = r.key.clone();
        div()
            .id(SharedString::from(format!("git-{}", r.key)))
            .relative()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(12.0))
            .h(px(ROW))
            .pr(px(14.0))
            .cursor_pointer()
            .map(|d| {
                if on {
                    d.bg(hsla(t.c.sel))
                } else {
                    d.hover(|s| s.bg(hsla(t.c.hover)))
                }
            })
            .on_click(cx.listener(move |app, _, _, cx| app.git_show(key.clone(), cx)))
            .when(on, |d| {
                d.child(
                    div()
                        .absolute()
                        .left_0()
                        .top_0()
                        .h_full()
                        .w(px(3.0))
                        .bg(hsla(t.c.accent_fg)),
                )
            })
            .child(rail(t, r.is, tint, top, end))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(1.0))
                    .child(title)
                    .child(who),
            )
            .child(counts(t, r.lines))
            .when(!tight, |d| {
                d.child(
                    div()
                        .w(px(66.0))
                        .flex_none()
                        .font(t.fonts.mono.clone())
                        .text_size(px(11.5))
                        .text_color(hsla(t.c.accent_fg))
                        .child(r.sha.as_deref().map(short).unwrap_or_default().to_owned()),
                )
            })
            .child(
                div()
                    .w(px(34.0))
                    .flex()
                    .flex_none()
                    .justify_end()
                    .child(dim(t, r.when.clone())),
            )
            .children(
                self.detail
                    .as_ref()
                    .and_then(|d| d.reveal.mark(on))
                    .map(IntoElement::into_any_element),
            )
    }

    /// The selected row's details.
    pub(super) fn git_side(&self, g: &GitTab, cx: &mut Context<Self>) -> Div {
        let t = Arc::clone(&self.theme);
        let Some(s) = &g.side else {
            return div();
        };
        let (word, c) = match s.is {
            Is::Merge => ("Merged", t.c.green),
            Is::Working => ("Working", color(&t, "running")),
            Is::Commit => ("Commit", t.c.gray),
            Is::Gone => ("Replaced", t.c.gray),
            Is::Base => ("Base", t.c.accent_fg),
        };
        let head = div()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .px(px(16.0))
            .pt(px(14.0))
            .pb(px(12.0))
            .border_b_1()
            .border_color(hsla(t.c.line))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_start()
                    .gap(px(11.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .text_size(px(15.0))
                                    .line_height(px(21.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(hsla(t.c.fg))
                                    .child(s.title.clone()),
                            )
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .line_height(px(18.0))
                                    .text_color(hsla(t.c.fg2))
                                    .child(s.place.clone()),
                            ),
                    )
                    .child(pill(&t, word, c)),
            )
            .child(self.git_buttons(s, cx));
        div().flex().flex_col().child(head).child(
            div()
                .flex()
                .flex_col()
                .gap(px(14.0))
                .px(px(16.0))
                .pt(px(14.0))
                .pb(px(24.0))
                .child(self.facts_view(&s.facts))
                .when(!s.body.is_empty(), |d| {
                    d.child(prose(&t, &s.body, 13.0).text_color(hsla(t.c.fg)))
                })
                .when(!s.files.is_empty(), |d| d.child(self.git_files(g, s, cx))),
        )
    }

    fn git_buttons(&self, s: &Side, cx: &mut Context<Self>) -> Div {
        let t = &self.theme;
        let act = |id: &'static str, label: &'static str, command: &str| {
            Button::new(t, id, label)
                .kind(ButtonKind::Secondary)
                .shortcut(self.keys_of(command))
        };
        let mut row = Vec::new();
        if s.sha.is_some() {
            row.push(
                act("git-hash", "Copy hash", "task.copy@task")
                    .on_click(cx.listener(|app, _, _, cx| app.git_copy(false, cx))),
            );
        }
        if s.is == Is::Base {
            row.push(
                act("git-branch", "Copy branch", "task.copy_branch@task")
                    .on_click(cx.listener(|app, _, _, cx| app.git_copy(true, cx))),
            );
        }
        if s.made.is_some() {
            row.push(
                act("git-stage", "Show its stage", "task.stage@task")
                    .on_click(cx.listener(|app, _, _, cx| app.git_stage(cx))),
            );
        }
        row.push(
            act("git-worktree", "Open worktree", "worktree.reveal@task")
                .on_click(cx.listener(|app, _, _, cx| app.detail_reveal(cx))),
        );
        div()
            .flex()
            .flex_row()
            .flex_wrap()
            .gap(px(6.0))
            .children(row)
    }

    /// What a commit changed; the selected file unfolds to its lines.
    fn git_files(&self, g: &GitTab, s: &Side, cx: &mut Context<Self>) -> Div {
        let t = Arc::clone(&self.theme);
        let state = self.detail.as_ref().map(|d| &d.git);
        let open = state.is_none_or(|g| g.open);
        let total = s.files.iter().fold((0, 0), |a, f| {
            (a.0 + f.added.unwrap_or(0), a.1 + f.removed.unwrap_or(0))
        });
        let mut list = boxed(&t).child(
            box_head(&t)
                .child(div().flex_1().child(count(s.files.len(), "file")))
                .child(counts(&t, total)),
        );
        for (i, f) in s.files.iter().take(FILES).enumerate() {
            let on = i == g.file;
            let row = div()
                .id(("git-file", i))
                .relative()
                .flex()
                .flex_row()
                .items_start()
                .gap(px(9.0))
                .px(px(12.0))
                .py(px(5.0))
                .cursor_pointer()
                .when(i > 0, |d| d.border_t_1().border_color(hsla(t.c.line)))
                .when(on, |d| d.bg(hsla(t.c.hover)))
                .hover(|s| s.bg(hsla(t.c.hover)))
                .on_click(cx.listener(move |app, _, _, cx| {
                    app.git_pick(
                        |g| {
                            g.open = !(on && g.open);
                            g.file = i;
                        },
                        cx,
                    );
                }))
                .child(super::blocks::letter(&t, &f.kind))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .font(t.fonts.mono.clone())
                        .text_size(px(t.sizes.small))
                        .line_height(px(18.0))
                        .text_color(hsla(t.c.fg))
                        .child(f.path.clone()),
                )
                .child(match (f.added, f.removed) {
                    (None, None) => dim(&t, "binary"),
                    (a, r) => counts(&t, (a.unwrap_or(0), r.unwrap_or(0))),
                })
                .children(self.parts.panel.mark(on).map(IntoElement::into_any_element));
            list = list.child(row);
            if on && open {
                let wants = g.wants();
                let got = state
                    .and_then(|g| g.diff.as_ref())
                    .filter(|(p, _)| Some(p) == wants.as_ref())
                    .and_then(|(_, got)| got.as_ref());
                let note = |text: String, c: Rgba| {
                    mono(&t, &text).px(px(12.0)).py(px(8.0)).text_color(hsla(c))
                };
                let under = div().border_t_1().border_color(hsla(t.c.line));
                list = list.child(match got {
                    None => under.child(note("Reading its lines…".into(), t.c.fg3)),
                    Some(Err(e)) => under.child(note(e.clone(), t.c.red)),
                    Some(Ok(l)) => under
                        .when(!l.lines.is_empty(), |d| d.child(diff(&t, &l.lines)))
                        .children(l.note.map(|n| note(n.into(), t.c.fg3))),
                });
            }
        }
        list.when(s.files.len() > FILES, |d| {
            d.child(
                dim(&t, format!("{} more", s.files.len() - FILES))
                    .px(px(12.0))
                    .py(px(8.0)),
            )
        })
    }
}

/// The line a branch's commits are on, with this one's dot.
fn rail(t: &Theme, is: Is, tint: Rgba, top: bool, end: bool) -> Div {
    let half = ROW / 2.0;
    let dot = |size: f32, at: f32| {
        div()
            .absolute()
            .left(px(at - size / 2.0 + 1.0))
            .top(px(half - size / 2.0))
            .size(px(size))
    };
    let mark = match is {
        Is::Commit => dot(12.0, LINE).rounded_full().bg(hsla(tint)),
        Is::Merge => dot(12.0, LINE).rounded_full().bg(hsla(t.c.green)),
        Is::Working => dot(12.0, LINE)
            .rounded_full()
            .bg(hsla(t.c.raised))
            .border_2()
            .border_dashed()
            .border_color(hsla(color(t, "running"))),
        Is::Base => dot(12.0, LINE)
            .rounded(px(3.0))
            .bg(hsla(t.c.raised))
            .border_2()
            .border_color(hsla(t.c.accent_fg)),
        Is::Gone => dot(8.0, LINE + 9.0)
            .rounded_full()
            .bg(hsla(t.c.raised))
            .border_1()
            .border_color(hsla(t.c.gray)),
    };
    div()
        .relative()
        .flex_none()
        .w(px(RAIL))
        .h_full()
        .child(
            div()
                .absolute()
                .left(px(LINE))
                .w(px(2.0))
                .top(px(if top { half } else { 0.0 }))
                .h(px(if top == end {
                    if top { 0.0 } else { ROW }
                } else {
                    half
                }))
                .bg(wash(tint, 0.55)),
        )
        .child(mark)
}
