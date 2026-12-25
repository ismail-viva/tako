//! Draws the selected request in Needs you: what it is about by its kind, the note, what each
//! answer does and the buttons, and the other agents a stuck task can go to.

use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, Div, FontWeight, InteractiveElement as _, IntoElement, SharedString,
    StatefulInteractiveElement as _, Styled as _, div, px,
};
use tako_proto::setup::SummaryTask;

use super::model::{self, Act};
use super::page::{self, Item, Layout};
use super::view::{caption, color, column, kind_word, pane, row};
use crate::app::TakoApp;
use crate::components::badge::{Kbd, UrgentTag, status_label};
use crate::components::button::{Button, ButtonKind};
use crate::components::icon::{Icon, path};
use crate::components::{hsla, wash};
use crate::detail::model::Checklist;
use crate::prose::{mono, prose};
use crate::refs::Ref;
use crate::selection::SelectText as _;
use crate::tasks::card::{progress_bar, ws_chip};
use crate::tasks::model::stage_words;
use crate::theme::Theme;

/// The files of a merge the details list before "and N more".
const FILES: usize = 6;

/// A box in the details with its heading, for lines to be added to.
fn boxed(t: &Theme, head: impl IntoElement) -> Div {
    column()
        // It clips its corners, so it would give way in a short window.
        .flex_none()
        .bg(hsla(t.c.raised))
        .border_1()
        .border_color(hsla(t.c.line))
        .rounded(px(12.0))
        .overflow_hidden()
        .child(
            row()
                .gap(px(8.0))
                .min_h(px(38.0))
                .px(px(14.0))
                .py(px(6.0))
                .text_size(px(12.5))
                .font_weight(FontWeight::SEMIBOLD)
                .child(head),
        )
}

/// A line of such a box.
fn boxed_line(t: &Theme) -> Div {
    row()
        .gap(px(11.0))
        .px(px(14.0))
        .py(px(9.0))
        .border_t_1()
        .border_color(hsla(t.c.line))
}

/// Lines added in green and removed in red.
fn lines_changed(t: &Theme, added: Option<u32>, removed: Option<u32>) -> Div {
    let some = |n: Option<u32>| n.filter(|n| *n > 0);
    row()
        .flex_none()
        .gap(px(7.0))
        .text_size(px(12.0))
        .children(some(added).map(|n| div().text_color(hsla(t.c.green)).child(format!("+{n}"))))
        .children(some(removed).map(|n| div().text_color(hsla(t.c.red)).child(format!("−{n}"))))
}

impl TakoApp {
    /// The selected one in full, over its note and buttons.
    pub(super) fn needs_details(
        &self,
        t: &Arc<Theme>,
        l: Layout,
        item: &Item,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let kind = item.kind();
        let task = item
            .task
            .as_deref()
            .and_then(|k| self.store.board.as_ref()?.tasks.iter().find(|t| t.key == k));
        let head = row()
            .flex_wrap()
            .gap(px(8.0))
            .text_size(px(12.0))
            .child(kind_word(t, item))
            .children(item.task.clone().map(|k| {
                self.link("need-detail-task", Ref::Task(k.clone()))
                    .flex_none()
                    .font(t.fonts.mono.clone())
                    .text_color(hsla(t.c.fg2))
                    .child(k)
            }))
            .children(item.urgent.then(|| UrgentTag::new(t)))
            .child(div().flex_1())
            .children(item.task.is_some().then(|| {
                Button::new(t, "needs-task", "Open task")
                    .kind(ButtonKind::Plain)
                    .height(l.control())
                    .when_some(self.key_hint("task.open@approval"), Button::shortcut)
                    .on_click(cx.listener(|app, _, _, cx| {
                        app.needs.detail = true;
                        app.needs_open_task(cx);
                    }))
            }));
        let sub = match kind {
            "problem" | "plan" | "task" | "work" if !item.task_title.is_empty() => {
                Some(item.task_title.clone()).filter(|s| !item.title.contains(s.as_str()))
            }
            "merge" => Some(page::tried(&item.row)),
            _ => None,
        };
        let title = column()
            .gap(px(4.0))
            .child(head)
            .child(
                div()
                    .text_size(px(18.0))
                    .line_height(px(24.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(item.title.clone()),
            )
            .children(sub.map(|s| div().text_color(hsla(t.c.fg2)).child(s)));
        let body = pane("needs-detail", !l.short)
            .when(!l.short, |d| d.track_scroll(&self.parts.scroll))
            .flex()
            .flex_col()
            .gap(px(14.0))
            .px(px(l.gutter.min(20.0)))
            .py(px(18.0))
            .child(title)
            .children(self.needs_from(t, l, item, cx))
            .map(|d| match kind {
                "merge" => d
                    .children(self.needs_merges(t, item))
                    .child(self.needs_files(t, item, cx)),
                "task" => d.child(self.review_body(t, item)),
                _ => d
                    .children(self.needs_text(t, item))
                    .children(
                        (!item.row.options.is_empty()).then(|| self.needs_options(t, item, cx)),
                    )
                    .children(task.and_then(|task| self.needs_stands(t, task))),
            });
        column()
            .w_full()
            .when(!l.short, |d| d.flex_1().min_h_0())
            .child(body)
            .child(match self.needs.agents {
                Some(at) if kind == "problem" => {
                    self.needs_agent_list(t, l, item, at, cx).into_any_element()
                }
                _ => self.needs_foot(t, l, item, cx).into_any_element(),
            })
    }

    /// The agent that asks and its session; none when Tako asks.
    fn needs_from(
        &self,
        t: &Arc<Theme>,
        l: Layout,
        item: &Item,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let who = item.who.as_deref()?;
        let session = item.row.session.as_deref();
        let words = match session {
            Some(s) => format!("{who} asks from {s}"),
            None => format!("{who} asks"),
        };
        let words = match session {
            Some(_) => self
                .link(
                    "need-detail-session",
                    Ref::Agent {
                        who: who.to_owned(),
                        task: None,
                    },
                )
                .child(words),
            None => div().id("need-detail-session").child(words),
        };
        let from = row()
            .gap(px(8.0))
            .text_size(px(12.5))
            .text_color(hsla(t.c.fg2))
            .child(self.agent_avatar(who, 24.0))
            .child(div().flex_1().min_w_0().child(words.min_w_0()))
            .children(session.map(|_| {
                Button::new(t, "needs-session", "Open session")
                    .kind(ButtonKind::Secondary)
                    .shortcut(self.keys_of("approval.session@approval"))
                    .height(l.control())
                    .on_click(cx.listener(|app, _, _, cx| app.needs_open_session(cx)))
            }));
        Some(from)
    }

    /// What you approve with a merge, per workspace when there are several.
    fn needs_merges(&self, t: &Arc<Theme>, item: &Item) -> Vec<Div> {
        let row_of = |f: page::Fact| {
            let col = color(t, f.tone);
            boxed_line(t)
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .justify_center()
                        .size(px(20.0))
                        .rounded_full()
                        .bg(wash(col, 0.15))
                        .child(Icon::new(f.icon, col).size(13.0)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .font_weight(FontWeight::MEDIUM)
                        .child(f.what),
                )
                .child(match f.lines {
                    Some((added, removed)) => lines_changed(t, Some(added), Some(removed)),
                    None => div()
                        .flex_none()
                        .text_size(px(12.0))
                        .text_color(hsla(t.c.fg2))
                        .child(f.more),
                })
        };
        let list = Checklist::parse(item.row.criteria.as_deref());
        let list = match self.needs_task(item) {
            Some(d) => list.checked(d),
            None => list,
        };
        let criteria = page::criteria(&list);
        let merges = &item.row.merges;
        if let [one] = &merges[..] {
            let mut facts = page::approving(one);
            facts.splice(2..2, criteria);
            let lines = facts.into_iter().map(row_of);
            return vec![boxed(t, "What you’re approving").children(lines)];
        }
        let mut boxes: Vec<Div> = merges
            .iter()
            .map(|m| {
                boxed(t, m.workspace.clone()).children(page::approving(m).into_iter().map(row_of))
            })
            .collect();
        if let Some(f) = criteria {
            boxes.push(boxed(t, "The task").child(row_of(f)));
        }
        if !boxes.is_empty() {
            boxes.insert(0, caption(t, "What you’re approving"));
        }
        boxes
    }

    /// The files a merge changes, and the way to their lines.
    fn needs_files(&self, t: &Arc<Theme>, item: &Item, cx: &mut Context<Self>) -> Div {
        let files = self.needs_task(item).map(page::files).unwrap_or_default();
        let head = row().flex_1().child(div().flex_1().child("Files")).child(
            Button::new(t, "needs-diff", "Open diff")
                .kind(ButtonKind::Plain)
                .shortcut(self.keys_of("approval.diff@approval"))
                .on_click(cx.listener(|app, _, _, cx| app.needs_diff(cx))),
        );
        let more = files.len().saturating_sub(FILES);
        let lines = files.iter().take(FILES).map(|f| {
            let (letter, col) = match f.kind.as_str() {
                "added" => ("A", t.c.green),
                "deleted" => ("D", t.c.red),
                _ => ("M", t.c.blue),
            };
            row()
                .gap(px(9.0))
                .px(px(14.0))
                .py(px(5.0))
                .text_size(px(12.0))
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .justify_center()
                        .size(px(16.0))
                        .rounded(px(4.0))
                        .bg(wash(col, 0.15))
                        .font(t.fonts.mono.clone())
                        .text_size(px(10.5))
                        .font_weight(FontWeight::BOLD)
                        .text_color(hsla(col))
                        .child(letter),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .font(t.fonts.mono.clone())
                        .child(f.path.clone()),
                )
                .child(lines_changed(t, f.added, f.removed))
        });
        boxed(t, head).when(!files.is_empty(), |d| {
            d.child(
                column()
                    .py(px(4.0))
                    .border_t_1()
                    .border_color(hsla(t.c.line))
                    .children(lines)
                    .children((more > 0).then(|| {
                        div()
                            .px(px(14.0))
                            .py(px(5.0))
                            .text_size(px(12.0))
                            .text_color(hsla(t.c.fg3))
                            .child(format!("and {more} more"))
                    })),
            )
        })
    }

    /// What was written with the request.
    #[allow(clippy::unused_self)]
    fn needs_text(&self, t: &Arc<Theme>, item: &Item) -> Option<AnyElement> {
        let text = item.row.body.as_deref().filter(|b| !b.trim().is_empty())?;
        let inside = |d: Div| {
            d.px(px(14.0))
                .py(px(12.0))
                .rounded(px(12.0))
                .border_1()
                .border_color(hsla(t.c.line))
        };
        let head = match item.kind() {
            "permission" => Some("What the terminal shows"),
            "plan" => Some("The plan"),
            "problem" => Some("What happened"),
            _ => None,
        };
        let text = if item.kind() == "permission" {
            inside(mono(t, text))
        } else {
            inside(prose(t, text, t.sizes.ui)).bg(hsla(t.c.raised))
        };
        let out = column().gap(px(6.0)).children(head.map(|h| caption(t, h)));
        Some(out.child(text).into_any_element())
    }

    /// A question's suggested answers: a click sends one, as its key does.
    fn needs_options(&self, t: &Arc<Theme>, item: &Item, cx: &mut Context<Self>) -> Div {
        let options = item.row.options.iter().enumerate().map(|(i, o)| {
            let n = i + 1;
            div()
                .id(SharedString::from(format!("need-option-{n}")))
                .role(gpui::Role::Button)
                .aria_label(o.clone())
                .flex()
                .flex_row()
                .items_center()
                .gap(px(10.0))
                .min_h(px(40.0))
                .px(px(12.0))
                .py(px(8.0))
                .rounded(px(9.0))
                .bg(hsla(t.c.raised))
                .border_1()
                .border_color(hsla(t.c.line2))
                .hover(|s| s.bg(hsla(t.c.hover)))
                .cursor_pointer()
                .font_weight(FontWeight::MEDIUM)
                .child(div().flex_1().min_w_0().child(o.clone()))
                .children(
                    self.key_hint(&format!("approval.pick_option:{n}@approval"))
                        .map(|k| Kbd::new(t, k)),
                )
                .on_click(cx.listener(move |app, _, _, cx| app.needs_pick(n, cx)))
        });
        column()
            .gap(px(8.0))
            .child(caption(t, "Suggested answers"))
            .children(options)
    }

    /// How far the task is in each workspace; none before it runs.
    fn needs_stands(&self, t: &Arc<Theme>, task: &SummaryTask) -> Option<Div> {
        if task.tracks.is_empty() {
            return None;
        }
        let c = &t.c;
        let lines = task.tracks.iter().map(|k| {
            let stage = match k.stage.as_str() {
                "" => status_label(&k.status),
                stage => stage_words(stage),
            };
            let percent = k.progress.min(100);
            let bar = match k.status.as_str() {
                "waiting" => c.yellow,
                "succeeded" => c.green,
                other => t.status_color(other),
            };
            let ws = self.ws_color_of(&k.workspace).unwrap_or(c.violet);
            boxed_line(t)
                .text_size(px(12.5))
                .child(div().flex_none().child(ws_chip(t, &k.workspace, ws)))
                .child(div().w(px(104.0)).flex_none().truncate().child(stage))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(progress_bar(t, percent, bar).h(px(5.0))),
                )
                .child(
                    row()
                        .w(px(36.0))
                        .flex_none()
                        .justify_end()
                        .text_color(hsla(c.fg2))
                        .child(format!("{percent}%")),
                )
        });
        Some(boxed(t, "Where it stands").children(lines))
    }

    /// The foot under the details, for a note and buttons or a list to be added to.
    #[allow(clippy::unused_self)]
    fn needs_under(&self, t: &Theme, l: Layout) -> Div {
        column()
            .flex_none()
            .gap(px(9.0))
            .px(px(l.gutter.min(20.0)))
            .py(px(14.0))
            .border_t_1()
            .border_color(hsla(t.c.line))
    }

    /// The other agents a stuck task can go to.
    fn needs_agent_list(
        &self,
        t: &Arc<Theme>,
        l: Layout,
        item: &Item,
        at: usize,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let agents = self
            .needs_others()
            .into_iter()
            .enumerate()
            .map(|(i, (code, name, role))| {
                let on = i == at;
                div()
                    .id(SharedString::from(format!("needs-agent-{code}")))
                    .debug_selector(move || format!("needs-agent-{i}"))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(9.0))
                    .h(px(l.control().unwrap_or(34.0)))
                    .px(px(8.0))
                    .rounded(px(7.0))
                    .cursor_pointer()
                    .when(on, |d| d.bg(hsla(t.c.accent_soft)))
                    .when(!on, |d| d.hover(|s| s.bg(hsla(t.c.hover))))
                    .child(self.agent_avatar(&code, 22.0))
                    .child(div().font_weight(FontWeight::MEDIUM).child(name))
                    .child(
                        div()
                            .text_size(px(12.0))
                            .text_color(hsla(t.c.fg2))
                            .child(crate::agents::model::role_label(&role)),
                    )
                    .on_click(cx.listener(move |app, _, _, cx| app.needs_hand_over(i, cx)))
            });
        let task = item.task.as_deref().unwrap_or("the task");
        self.needs_under(t, l)
            .child(
                row()
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex_1()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(format!("Who takes over {task}?")),
                    )
                    .child(
                        Button::new(t, "needs-agent-cancel", "Close")
                            .shortcut("esc")
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.needs.agents = None;
                                cx.notify();
                            })),
                    ),
            )
            .child(
                div()
                    .id("needs-agents")
                    .max_h(px(230.0))
                    .overflow_y_scroll()
                    .children(agents),
            )
            .child(
                div()
                    .text_size(px(12.0))
                    .line_height(px(18.0))
                    .text_color(hsla(t.c.fg2))
                    .child("The work goes on where it stopped, or from Build when it was the merge that failed."),
            )
    }

    /// The note, why the last decision wasn't sent, what the decision does, and the buttons.
    fn needs_foot(
        &self,
        t: &Arc<Theme>,
        l: Layout,
        item: &Item,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let height = Some(l.control().unwrap_or(28.0));
        let button = |id: &'static str, label: &'static str, kind, key: &str| {
            Button::new(t, id, label)
                .kind(kind)
                .height(height)
                .grow(l.phone)
                .shortcut(self.keys_of(key))
        };
        let kind = item.kind();
        let b = model::buttons(kind);
        let next = page::next(&item.row, item.who.as_deref().unwrap_or("the agent"));
        let note = self
            .needs_note_box(t, item, b.note_hint, cx)
            .into_any_element();
        let of = |id, label, look, act: Act| {
            button(id, label, look, page::command(act))
                .on_click(cx.listener(move |app, _, _, cx| app.needs_decide(act, cx)))
        };
        let own = |id, label, verb: &'static str| {
            button(
                id,
                label,
                ButtonKind::Secondary,
                &format!("approval.{verb}@approval"),
            )
            .on_click(cx.listener(move |app, _, _, cx| {
                app.needs_run(verb, "", cx);
            }))
        };
        let no = if matches!(kind, "permission" | "task") {
            ButtonKind::Secondary
        } else {
            ButtonKind::Danger
        };
        let more: Vec<Button> = match kind {
            "problem" => vec![own("needs-other", "Other agent", "other_agent")],
            "task" => vec![
                own("needs-duplicate", "Duplicate", "duplicate"),
                own("needs-backlog", "Backlog", "backlog"),
                own("needs-rewrite", "Rewrite", "rewrite"),
                own("needs-edit", "Edit", "edit"),
            ],
            _ => Vec::new(),
        };
        self.needs_under(t, l)
            .child(note)
            .children(self.needs_warn(&item.id).map(|w| {
                row()
                    .gap(px(6.0))
                    .text_size(px(12.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(hsla(t.c.red))
                    .child(Icon::new(path::ALERT, t.c.red).size(14.0))
                    .child(div().flex_1().min_w_0().child(w.to_owned()))
            }))
            .when(!next.is_empty(), |d| {
                d.child(div().text_color(hsla(t.c.fg2)).child(prose(t, &next, 12.0)))
            })
            .child(
                row()
                    .flex_wrap()
                    .justify_end()
                    .gap(px(8.0))
                    .children(
                        b.reject
                            .map(|label| of("needs-reject", label, no, Act::Reject)),
                    )
                    .children(more)
                    .children(b.secondary.map(|label| {
                        of("needs-changes", label, ButtonKind::Secondary, Act::Changes)
                    }))
                    .child(of(
                        "needs-approve",
                        b.primary,
                        ButtonKind::Primary,
                        Act::Approve,
                    )),
            )
    }

    /// The note: a click types in it.
    fn needs_note_box(
        &self,
        t: &Arc<Theme>,
        item: &Item,
        hint: &'static str,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let typing = self.needs.typing && self.needs.selected.as_ref() == Some(&item.id);
        let note = self.needs_note(&item.id);
        let inside = if typing && !note.is_empty() {
            let edit = crate::new_task::Editing::of(
                self.needs.caret,
                Some(cx.entity().downgrade()),
                |app, at, extend| {
                    let needs = &mut app.needs;
                    needs.caret.place(&needs.note, at, extend);
                },
            );
            crate::new_task::edited_text(t, note, edit)
        } else if note.is_empty() {
            let caret = div().w(px(1.5)).h(px(15.0)).bg(hsla(t.c.accent_fg));
            row()
                .when(typing, |d| d.child(caret))
                .child(hint.into_any_element())
                .into_any_element()
        } else {
            SharedString::from(note.to_owned()).into_any_element()
        };
        div()
            .id("needs-note")
            .debug_selector(|| "needs-note".into())
            .w_full()
            .min_h(px(44.0))
            .max_h(px(160.0))
            .overflow_y_scroll()
            .px(px(10.0))
            .py(px(8.0))
            .rounded(px(7.0))
            .bg(hsla(t.c.content))
            .border_1()
            .border_color(hsla(if self.needs_warn(&item.id).is_some() {
                t.c.red
            } else if typing {
                t.c.accent
            } else {
                t.c.line2
            }))
            .text_color(hsla(if note.is_empty() { t.c.fg3 } else { t.c.fg }))
            .child(inside)
            .on_click(cx.listener(|app, _, _, cx| {
                // A click in the note being typed places the caret; it doesn't move it back.
                if !app.needs.typing {
                    app.needs_start_note(cx);
                }
            }))
    }
}
