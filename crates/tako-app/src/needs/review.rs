//! The Inbox (step 11.2): new workflow tasks waiting for review, oldest first, on the left; the
//! selected one's intake proposal on the right as a review card (type, priority, criteria,
//! questions, and per workspace its reason, resolved workflow and stage agents), each value with
//! the Inherited / AI / Override chip. It reads takod's `task.board` (the list) and
//! `task.intake` (the card, re-read after every change), and moves tasks with `task.move`.
//!
//! Keys (the `inbox` rows of Settings, Keybindings, but for moving and Enter): j/k or ↓/↑ move, a approves to Ready, b sends to Backlog,
//! x rejects and d archives as a duplicate (both ask first), e edits its setup, ⇧W has it
//! rewritten, Enter opens the task.

pub(crate) mod edit;
pub(crate) mod model;

use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement, Keystroke, SharedString,
    StatefulInteractiveElement as _, Styled as _, div, px,
};
#[cfg(test)]
use tako_proto::setup::TaskConfigureParams;
use tako_proto::setup::{IntakeView, TaskMoveParams};

use self::model::{Item, Review, Status};
use crate::agents::parts::ctitle;
use crate::app::TakoApp;
use crate::components::button::{Button, ButtonKind};
use crate::components::feedback::StateView;
use crate::components::icon::{Icon, path, type_glyph};
use crate::components::origin::OriginChip;
use crate::components::reveal::Reveal;
use crate::components::{hsla, wash};
use crate::confirm::{Confirm, ConfirmAction};
use crate::connection::Request;
use crate::parts::Part;
use crate::selection::SelectText as _;
use crate::shell::nav::Destination;
use crate::tasks::card::hex_color;
use crate::theme::Theme;

/// The Inbox screen's state.
#[derive(Debug, Clone, Default)]
pub(crate) struct InboxState {
    /// The selected task, by id; the first row when it is gone.
    pub(crate) selected: Option<String>,
    /// Keeps that row in view.
    reveal: Reveal,
    /// Keeps the edit sheet's focused row in view.
    edit_reveal: Reveal,
    /// The last intake read: the id asked for and takod's answer.
    pub(crate) intake: Option<(String, Result<Box<IntakeView>, String>)>,
}

impl TakoApp {
    /// Whether the Inbox is what shows.
    pub(crate) fn on_inbox(&self) -> bool {
        self.shell.destination == Destination::Inbox && !self.on_detail()
    }

    /// The rows of the project on show.
    pub(crate) fn inbox_items(&self) -> Vec<Item> {
        let project = self.current_project().map(|p| p.id.as_str());
        self.store
            .board
            .as_ref()
            .map_or_else(Vec::new, |b| model::items(b, project))
    }

    /// The selected row and its place.
    pub(crate) fn inbox_selected(&self) -> Option<(usize, Item)> {
        let rows = self.inbox_items();
        let at = self
            .inbox
            .selected
            .as_ref()
            .and_then(|id| rows.iter().position(|r| &r.id == id))
            .unwrap_or(0);
        rows.into_iter().nth(at).map(|r| (at, r))
    }

    /// Asks takod for the selected task's intake (on show, after a change, on a new board).
    pub(crate) fn inbox_refresh(&mut self, _cx: &mut Context<Self>) {
        if !self.on_inbox() {
            return;
        }
        if let Some((_, item)) = self.inbox_selected()
            && let Some(control) = self.control.as_ref()
        {
            let _sent = control.send(Request::Intake(item.id));
        }
    }

    /// takod's answer to an intake read.
    pub(crate) fn inbox_result(
        &mut self,
        id: &str,
        result: Result<Box<IntakeView>, String>,
        cx: &mut Context<Self>,
    ) {
        self.inbox.intake = Some((id.to_owned(), result));
        cx.notify();
    }

    fn inbox_select(&mut self, id: Option<String>, cx: &mut Context<Self>) {
        let changed = self.inbox.selected != id;
        self.inbox.selected = id;
        if changed {
            self.inbox_refresh(cx);
        }
        cx.notify();
    }

    /// Moves the selection by `by` rows.
    pub(crate) fn inbox_move(&mut self, by: isize, cx: &mut Context<Self>) {
        let rows = self.inbox_items();
        if rows.is_empty() {
            return;
        }
        let at = self.inbox_selected().map_or(0, |(i, _)| i);
        let to = crate::keys::wrap(at, by, rows.len());
        self.inbox_select(rows.get(to).map(|r| r.id.clone()), cx);
        self.inbox.reveal.follow(by);
    }

    /// Sends a move for the selected task.
    fn inbox_send(
        &mut self,
        id: String,
        action: &str,
        reason: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        let request = Request::MoveTask(TaskMoveParams {
            id,
            action: action.to_owned(),
            reason: reason.map(ToOwned::to_owned),
        });
        if !self.control.as_ref().is_some_and(|c| c.send(request)) {
            self.toast_error("Can't reach takod".into(), cx);
        }
    }

    /// a (approve to Ready) or b (send to Backlog) on the selected task.
    pub(crate) fn inbox_decide(&mut self, action: &str, cx: &mut Context<Self>) {
        if let Some((_, item)) = self.inbox_selected() {
            self.inbox_send(item.id, action, None, cx);
        }
    }

    /// x (rejected) or d (duplicate): asks first.
    pub(crate) fn inbox_archive(&mut self, duplicate: bool, cx: &mut Context<Self>) {
        let Some((_, item)) = self.inbox_selected() else {
            return;
        };
        let (title, label, reason) = if duplicate {
            (
                format!("Archive {} as a duplicate?", item.key),
                "Archive as duplicate",
                "duplicate",
            )
        } else {
            (format!("Reject {}?", item.key), "Reject task", "rejected")
        };
        self.ask(
            Confirm {
                title: title.into(),
                body: format!(
                    "\u{201c}{}\u{201d} moves to Archived and no agent works on it. You can \
                     un-archive it on Tasks.",
                    item.title
                )
                .into(),
                label: label.into(),
                danger: true,
                action: ConfirmAction::RejectTask {
                    id: item.id,
                    reason: reason.to_owned(),
                },
            },
            cx,
        );
    }

    /// Runs a confirmed reject.
    pub(crate) fn inbox_reject(&mut self, id: String, reason: &str, cx: &mut Context<Self>) {
        self.inbox_send(id, "reject", Some(reason), cx);
    }

    /// One of the Inbox's fixed keys; true when it was used.
    pub(crate) fn inbox_key(&mut self, ks: &Keystroke, cx: &mut Context<Self>) -> bool {
        if ks.modifiers.platform || ks.modifiers.control || ks.modifiers.alt {
            return false;
        }
        if let Some(by) = crate::keys::list_step(ks) {
            self.inbox_move(by, cx);
            return true;
        }
        if ks.key != "enter" {
            return false;
        }
        if let Some((_, item)) = self.inbox_selected() {
            self.open_detail(item.key, cx);
        }
        true
    }

    /// Runs an `inbox.` command; false for one it doesn't have.
    pub(crate) fn inbox_run(&mut self, verb: &str, cx: &mut Context<Self>) -> bool {
        match verb {
            "approve" | "backlog" => self.inbox_decide(verb, cx),
            "reject" => self.inbox_archive(false, cx),
            "duplicate" => self.inbox_archive(true, cx),
            "edit" => self.edit_open(cx),
            "rewrite" => self.rewrite_open(cx),
            _ => return false,
        }
        true
    }

    /// The screen.
    pub(crate) fn inbox_view(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = Arc::clone(&self.theme);
        if self.store.board.is_none() {
            return StateView::loading(&t, "Loading the Inbox…").into_any_element();
        }
        let rows = self.inbox_items();
        if rows.is_empty() {
            return StateView::empty(
                &t,
                "Inbox zero",
                "New tasks from your sources and quick capture land here for review.",
            )
            .into_any_element();
        }
        let at = self.inbox_selected().map_or(0, |(i, _)| i);
        let mut list = div()
            .id("inbox-list")
            .w(px(330.0))
            .flex_none()
            .h_full()
            .overflow_y_scroll()
            .track_scroll(self.inbox.reveal.handle())
            .flex()
            .flex_col()
            .gap(px(4.0))
            .p(px(10.0))
            .border_r_1()
            .border_color(hsla(t.c.line))
            .bg(t.glass.pane(t.c.win));
        for (i, item) in rows.iter().enumerate() {
            let row = list_row(&t, item, i == at, cx);
            list = list.child(row.children(self.inbox.reveal.mark(i == at)));
        }
        let card = match (&self.inbox.intake, rows.get(at)) {
            (Some((id, Ok(v))), Some(item)) if *id == item.id => {
                let mut r = model::review(v);
                // Intake names the type by code; the board has its name.
                if let (Some(ty), Some(name)) = (r.task_type.as_mut(), &item.type_name) {
                    ty.value.clone_from(name);
                }
                self.review_card(&t, &r, cx)
            }
            (Some((id, Err(e))), Some(item)) if *id == item.id => {
                StateView::error(&t, "Can't read this task", e.clone()).into_any_element()
            }
            _ => StateView::loading(&t, "Reading the task…").into_any_element(),
        };
        div()
            .size_full()
            .flex()
            .flex_row()
            .child(self.part(Part::List, div().flex_none().h_full().child(list)))
            .child(
                self.part(
                    Part::Detail,
                    div()
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .flex()
                        .flex_col()
                        .child(card),
                ),
            )
            .into_any_element()
    }

    fn review_card(&self, t: &Arc<Theme>, r: &Review, cx: &mut Context<Self>) -> AnyElement {
        let c = &t.c;
        let chip_row = |label: &'static str, value: String, chip: AnyElement| {
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(10.0))
                .h(px(26.0))
                .child(
                    div()
                        .w(px(90.0))
                        .text_size(px(12.0))
                        .text_color(hsla(c.fg3))
                        .child(label),
                )
                .child(
                    div()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(hsla(c.fg))
                        .child(value),
                )
                .child(chip)
        };
        let mut facts = div().flex().flex_col().gap(px(2.0));
        if let Some(ty) = &r.task_type {
            facts = facts.child(chip_row(
                "Type",
                ty.value.clone(),
                OriginChip::new(t, "rv-type", ty.origin.clone()).into_any_element(),
            ));
        }
        if let Some(p) = &r.priority {
            facts = facts.child(chip_row(
                "Priority",
                p.value.clone(),
                OriginChip::new(t, "rv-prio", p.origin.clone()).into_any_element(),
            ));
        }
        if let Some(conf) = r.confidence {
            facts = facts.child(chip_row(
                "Confidence",
                format!("{conf}%"),
                div().into_any_element(),
            ));
        }
        let bullets = |items: &[String], color| {
            div()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .children(items.iter().map(move |s| {
                    div()
                        .flex()
                        .flex_row()
                        .gap(px(8.0))
                        .child(
                            div()
                                .mt(px(7.0))
                                .size(px(5.0))
                                .rounded_full()
                                .bg(hsla(color)),
                        )
                        .child(div().flex_1().text_color(hsla(c.fg)).child(s.clone()))
                }))
        };
        let workspaces = r.workspaces.iter().enumerate().map(|(i, w)| {
            let color = self.ws_color_of(&w.code).unwrap_or(c.fg2);
            div()
                .id(("rv-ws", i))
                .flex()
                .flex_col()
                .gap(px(8.0))
                .p(px(12.0))
                .rounded(px(10.0))
                .bg(hsla(c.raised))
                .border_1()
                .border_color(hsla(c.line2))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(8.0))
                        .child(crate::tasks::card::ws_chip(t, &w.code, color))
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(hsla(c.fg))
                                .child(w.name.clone()),
                        )
                        .child(OriginChip::new(t, ("rv-ws-origin", i), w.origin.clone()))
                        .child(div().flex_1())
                        .children(w.depends_on.as_ref().map(|d| {
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(4.0))
                                .text_size(px(11.5))
                                .text_color(hsla(c.fg2))
                                .child(Icon::new(path::LOCK, c.fg3).size(11.0))
                                .child(format!("waits for {d}"))
                        })),
                )
                .children(w.reason.as_ref().map(|why| {
                    div()
                        .text_size(px(12.5))
                        .text_color(hsla(c.fg2))
                        .child(why.clone())
                }))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(8.0))
                        .child(Icon::new(path::BRANCH, c.fg3).size(12.0))
                        .child(
                            div()
                                .text_size(px(12.5))
                                .text_color(hsla(c.fg))
                                .child(w.workflow.value.clone()),
                        )
                        .child(OriginChip::new(t, ("rv-wf", i), w.workflow.origin.clone())),
                )
                .when(!w.agents.is_empty(), |d| {
                    d.child(div().flex().flex_row().flex_wrap().gap(px(6.0)).children(
                        w.agents.iter().map(|(role, agent)| {
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(5.0))
                                .h(px(22.0))
                                .px(px(7.0))
                                .rounded(px(11.0))
                                .bg(hsla(c.raised2))
                                .text_size(px(11.5))
                                .child(self.agent_avatar(agent, 14.0))
                                .child(div().text_color(hsla(c.fg)).child(agent.clone()))
                                .child(div().text_color(hsla(c.fg3)).child(role.clone()))
                        }),
                    ))
                })
        });
        let written = r.task_type.is_some() || !r.workspaces.is_empty();
        let head = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .text_size(px(12.0))
            .text_color(hsla(c.fg3))
            .child(div().font(t.fonts.mono.clone()).child(r.key.clone()))
            .children(r.source.as_ref().map(|s| format!("· from {s}")));
        let body = div()
            .id("inbox-review")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.parts.scroll)
            .px(px(28.0))
            .py(px(22.0))
            .flex()
            .flex_col()
            .gap(px(10.0))
            .child(head)
            .child(
                div()
                    .text_size(px(20.0))
                    .font_weight(FontWeight(650.0))
                    .text_color(hsla(c.fg))
                    .child(r.title.clone()),
            )
            .children(r.moved_by_rule.as_ref().map(|why| {
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(6.0))
                    .text_size(px(12.0))
                    .text_color(hsla(c.violet))
                    .child(Icon::new(path::SPARKLES, c.violet).size(12.0))
                    .child(format!("Moved by rule: {why}"))
            }))
            .children(r.description.as_ref().map(|text| {
                div()
                    .mt(px(4.0))
                    .px(px(14.0))
                    .py(px(12.0))
                    .rounded(px(10.0))
                    .bg(hsla(c.raised))
                    .border_1()
                    .border_color(hsla(c.line))
                    .text_color(hsla(c.fg2))
                    .whitespace_normal()
                    .child(text.clone())
            }))
            .when(!r.questions.is_empty(), |d| {
                d.child(ctitle(t, path::QUESTION, "Open questions", "", ""))
                    .child(
                        div()
                            .p(px(12.0))
                            .rounded(px(10.0))
                            .bg(wash(c.orange, 0.10))
                            .border_1()
                            .border_color(wash(c.orange, 0.30))
                            .child(bullets(&r.questions, c.orange)),
                    )
            })
            .when(!written, |d| {
                d.child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(8.0))
                        .mt(px(6.0))
                        .text_color(hsla(c.fg2))
                        .child(Icon::new(path::SPARKLES, c.violet).size(13.0))
                        .child("Being written. Its setup shows here when it's ready to review."),
                )
            })
            .when(written, |d| {
                d.child(ctitle(t, path::SPARKLES, "Setup", "", ""))
                    .child(facts)
            })
            .when(!r.criteria.is_empty(), |d| {
                d.child(ctitle(t, path::CRITERIA, "Acceptance criteria", "", ""))
                    .child(bullets(&r.criteria, c.accent))
            })
            .when(!r.workspaces.is_empty(), |d| {
                d.child(ctitle(t, path::PROJECTS, "Workspaces", "", ""))
                    .child(div().flex().flex_col().gap(px(8.0)).children(workspaces))
            })
            .when(!r.depends_on.is_empty(), |d| {
                d.child(ctitle(t, path::LINK, "Waits for", "", ""))
                    .child(bullets(&r.depends_on, c.fg3))
            });
        let footer = div()
            .flex_none()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .px(px(28.0))
            .py(px(12.0))
            .border_t_1()
            .border_color(hsla(c.line))
            .bg(t.glass.pane(c.win))
            .child(
                Button::new(t, "inbox-approve", "Approve")
                    .kind(ButtonKind::Primary)
                    .icon(path::CHECK)
                    .shortcut(self.keys_of("inbox.approve@inbox"))
                    .on_click(cx.listener(|app, _, _, cx| app.inbox_decide("approve", cx))),
            )
            .child(
                Button::new(t, "inbox-backlog", "Backlog")
                    .kind(ButtonKind::Secondary)
                    .shortcut(self.keys_of("inbox.backlog@inbox"))
                    .on_click(cx.listener(|app, _, _, cx| app.inbox_decide("backlog", cx))),
            )
            .child(
                Button::new(t, "inbox-edit", "Edit")
                    .kind(ButtonKind::Plain)
                    .icon(path::PENCIL)
                    .shortcut(self.keys_of("inbox.edit@inbox"))
                    .on_click(cx.listener(|app, _, _, cx| app.edit_open(cx))),
            )
            .child(
                Button::new(t, "inbox-rewrite", "Rewrite")
                    .kind(ButtonKind::Plain)
                    .icon(path::SPARKLES)
                    .shortcut(self.keys_of("inbox.rewrite@inbox"))
                    .on_click(cx.listener(|app, _, _, cx| app.rewrite_open(cx))),
            )
            .child(div().flex_1())
            .child(
                Button::new(t, "inbox-dup", "Duplicate")
                    .kind(ButtonKind::Plain)
                    .shortcut(self.keys_of("inbox.duplicate@inbox"))
                    .on_click(cx.listener(|app, _, _, cx| app.inbox_archive(true, cx))),
            )
            .child(
                Button::new(t, "inbox-reject", "Reject")
                    .kind(ButtonKind::Danger)
                    .shortcut(self.keys_of("inbox.reject@inbox"))
                    .on_click(cx.listener(|app, _, _, cx| app.inbox_archive(false, cx))),
            );
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(body)
            .child(footer)
            .into_any_element()
    }
}

/// One Inbox row: type icon, key, title, source and intake status.
fn list_row(
    t: &Arc<Theme>,
    item: &Item,
    picked: bool,
    cx: &mut Context<TakoApp>,
) -> gpui::Stateful<gpui::Div> {
    let c = &t.c;
    let tone = match item.status {
        Status::Analysing => c.fg3,
        Status::Review => c.violet,
        Status::NeedsInfo => c.orange,
    };
    let color = item.color.as_deref().and_then(hex_color).unwrap_or(c.fg2);
    let (id, key) = (item.id.clone(), item.key.clone());
    div()
        .id(SharedString::from(format!("inbox-row-{}", item.id)))
        .flex()
        .flex_col()
        .gap(px(5.0))
        .px(px(12.0))
        .py(px(10.0))
        .rounded(px(9.0))
        .cursor_pointer()
        .when(picked, |d| {
            d.bg(hsla(c.sel))
                .border_1()
                .border_color(hsla(c.accent_ring))
        })
        .when(!picked, |d| d.hover(|s| s.bg(hsla(c.hover))))
        .on_click(cx.listener(move |app, e: &gpui::ClickEvent, _, cx| {
            app.inbox_select(Some(id.clone()), cx);
            if e.click_count() > 1 {
                app.open_detail(key.clone(), cx);
            }
        }))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(7.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_center()
                        .size(px(18.0))
                        .rounded(px(5.0))
                        .bg(wash(color, 0.16))
                        .child(
                            Icon::new(item.icon.as_deref().map_or(path::INTAKE, type_glyph), color)
                                .size(12.0),
                        ),
                )
                .child(
                    div()
                        .font(t.fonts.mono.clone())
                        .text_size(px(11.5))
                        .text_color(hsla(c.fg3))
                        .child(item.key.clone()),
                )
                .child(div().flex_1())
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(4.0))
                        .px(px(6.0))
                        .h(px(18.0))
                        .rounded(px(9.0))
                        .bg(wash(tone, 0.14))
                        .text_size(px(10.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(hsla(tone))
                        .when(item.status == Status::Review, |d| {
                            d.child(Icon::new(path::SPARKLES, tone).size(10.0))
                        })
                        .child(item.status.label()),
                ),
        )
        .child(
            div()
                .text_size(px(13.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(hsla(c.fg))
                .line_clamp(2)
                .child(item.title.clone()),
        )
        .children(item.source.as_ref().map(|s| {
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(5.0))
                .text_size(px(11.5))
                .text_color(hsla(c.fg3))
                .child(Icon::new(path::PULL, c.fg3).size(11.0))
                .child(s.clone())
        }))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use futures::channel::mpsc::unbounded;
    use gpui::TestAppContext;
    use tako_proto::setup::{Board, SummaryTask};

    use super::*;
    use crate::connection::Control;
    use crate::store::{ProjectInfo, Update};

    /// The auth sample approved by keyboard alone: open the Inbox, move to it, press a.
    #[gpui::test]
    fn the_auth_sample_is_approved_by_keyboard(cx: &mut TestAppContext) {
        let (tx, rx) = unbounded();
        let (view, cx) = cx.add_window_view(move |window, cx| TakoApp::new(rx, None, window, cx));
        let (control, mut asked) = Control::for_test();
        view.update(cx, |app, _| app.control = Some(control));
        let send = |u: Update| tx.unbounded_send(u).unwrap();
        send(Update::Connected {
            daemon_version: "0.1.0".into(),
            counts: tako_proto::setup::Counts {
                projects: 1,
                seq: 1,
                ..Default::default()
            },
        });
        send(Update::Projects(vec![ProjectInfo {
            id: "P1".into(),
            name: "Shop".into(),
            key: "SHOP".into(),
            workspaces: 2,
            ..ProjectInfo::default()
        }]));
        let task = |key: &str, title: &str, created: i64| SummaryTask {
            id: format!("id-{key}"),
            project_id: "P1".into(),
            key: key.into(),
            title: title.into(),
            lifecycle: "inbox".into(),
            ai: true,
            created_at: created,
            ..SummaryTask::default()
        };
        send(Update::Board(Board {
            seq: 1,
            now: 0,
            tasks: vec![
                task("SHOP-1", "Fix the footer", 1),
                task("SHOP-2", "Add login with email and password", 2),
            ],
        }));
        cx.run_until_parked();
        view.update(cx, |app, cx| app.go(Destination::Inbox, cx));
        cx.run_until_parked();
        // Going there (or a new board) reads the selected task's intake.
        let mut reads = Vec::new();
        while let Ok(r) = asked.try_recv() {
            reads.push(r);
        }
        assert!(reads.contains(&Request::Intake("id-SHOP-1".into())));
        cx.simulate_keystrokes("j");
        assert_eq!(
            asked.try_recv().unwrap(),
            Request::Intake("id-SHOP-2".into())
        );
        let mut v = model::tests::auth();
        v.id = "id-SHOP-2".into();
        send(Update::Intake {
            id: "id-SHOP-2".into(),
            result: Ok(Box::new(v)),
        });
        cx.run_until_parked();
        view.read_with(cx, |app, _| {
            assert!(matches!(&app.inbox.intake, Some((id, Ok(_))) if id == "id-SHOP-2"));
        });
        cx.simulate_keystrokes("a");
        assert_eq!(
            asked.try_recv().unwrap(),
            Request::MoveTask(TaskMoveParams {
                id: "id-SHOP-2".into(),
                action: "approve".into(),
                reason: None,
            })
        );
        // x asks first; Esc keeps the task, Enter rejects it.
        cx.simulate_keystrokes("x");
        assert!(asked.try_recv().is_err());
        cx.simulate_keystrokes("escape b");
        assert_eq!(
            asked.try_recv().unwrap(),
            Request::MoveTask(TaskMoveParams {
                id: "id-SHOP-2".into(),
                action: "backlog".into(),
                reason: None,
            })
        );
        cx.simulate_keystrokes("d enter");
        assert_eq!(
            asked.try_recv().unwrap(),
            Request::MoveTask(TaskMoveParams {
                id: "id-SHOP-2".into(),
                action: "reject".into(),
                reason: Some("duplicate".into()),
            })
        );
    }

    /// An override shows the Override chip and Backspace resets it (step 11.3's check).
    #[gpui::test]
    fn an_override_shows_and_backspace_resets_it(cx: &mut TestAppContext) {
        let (tx, rx) = unbounded();
        let (view, cx) = cx.add_window_view(move |window, cx| TakoApp::new(rx, None, window, cx));
        let (control, mut asked) = Control::for_test();
        view.update(cx, |app, _| app.control = Some(control));
        let send = |u: Update| tx.unbounded_send(u).unwrap();
        send(Update::Connected {
            daemon_version: "0.1.0".into(),
            counts: tako_proto::setup::Counts {
                projects: 1,
                seq: 1,
                ..Default::default()
            },
        });
        send(Update::Projects(vec![ProjectInfo {
            id: "P1".into(),
            name: "Shop".into(),
            key: "SHOP".into(),
            workspaces: 2,
            ..ProjectInfo::default()
        }]));
        send(Update::Setup(Box::new(crate::store::Setup {
            workflows: vec![
                serde_json::json!({"name": "Standard Development", "scope": "global", "current_version_id": "V1"}),
                serde_json::json!({"name": "TDD", "scope": "global", "current_version_id": "V2"}),
            ],
            ..crate::store::Setup::default()
        })));
        send(Update::Board(Board {
            seq: 1,
            now: 0,
            tasks: vec![SummaryTask {
                id: "T1".into(),
                project_id: "P1".into(),
                key: "SHOP-1".into(),
                title: "Add login".into(),
                lifecycle: "inbox".into(),
                ai: true,
                ..SummaryTask::default()
            }],
        }));
        cx.run_until_parked();
        view.update(cx, |app, cx| app.go(Destination::Inbox, cx));
        cx.run_until_parked();
        while asked.try_recv().is_ok() {}
        let intake = |v: IntakeView| Update::Intake {
            id: "T1".into(),
            result: Ok(Box::new(v)),
        };
        let mut v = model::tests::auth();
        v.id = "T1".into();
        send(intake(v.clone()));
        cx.simulate_keystrokes("e");
        cx.run_until_parked();
        while asked.try_recv().is_ok() {}
        // w jumps to Backend's workflow; → picks the next workflow and saves it.
        cx.simulate_keystrokes("w right");
        assert_eq!(
            asked.try_recv().unwrap(),
            Request::Configure(TaskConfigureParams {
                id: "T1".into(),
                field: "workflow".into(),
                workspace: Some("BE".into()),
                value: serde_json::json!("TDD"),
            })
        );
        // takod's next read has your pick: the row shows Override.
        v.decisions.push(tako_proto::setup::IntakeDecisionView {
            field: "workflow".into(),
            workspace: Some("BE".into()),
            value: serde_json::json!("TDD"),
            decided_by: "human".into(),
            ..Default::default()
        });
        v.workspaces[0].workflow = Some("TDD v1".into());
        v.workspaces[0].level = Some("task".into());
        send(intake(v.clone()));
        cx.run_until_parked();
        view.read_with(cx, |app, _| {
            let rows = app.edit_rows().unwrap();
            let focus = app.inbox_edit.as_ref().unwrap().focus;
            assert_eq!(rows[focus].value, "TDD v1");
            assert_eq!(
                rows[focus].origin,
                Some(crate::components::origin::Origin::Override)
            );
        });
        cx.simulate_keystrokes("backspace");
        assert_eq!(
            asked.try_recv().unwrap(),
            Request::Configure(TaskConfigureParams {
                id: "T1".into(),
                field: "workflow".into(),
                workspace: Some("BE".into()),
                value: serde_json::Value::Null,
            })
        );
        // Escape closes the sheet.
        cx.simulate_keystrokes("escape");
        view.read_with(cx, |app, _| assert!(app.inbox_edit.is_none()));
    }
}
